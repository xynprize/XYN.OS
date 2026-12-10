use std::{
    net::Shutdown,
    os::unix::net::UnixStream,
    sync::{
        Arc, Mutex,
        mpsc::{self, Receiver, TryRecvError},
    },
    thread::{self, JoinHandle},
};

use serde_json::{Value, json};
use xyn_cli::{Result, SocketClient};
use xyn_protocol::{Event, EventKind, LoopRegion, Marker, TransportMode, TransportState};

use crate::Mixer;

#[derive(Debug, Default, PartialEq)]
pub struct TransportBar {
    revision: u64,
    pub state: Option<TransportState>,
    pub loop_region: Option<LoopRegion>,
    pub next_marker: Option<Marker>,
}

impl TransportBar {
    pub(crate) fn from_snapshot(model: &Value, revision: u64) -> Result<Self> {
        let state: Option<TransportState> = serde_json::from_value(model["transport"].clone())?;
        let tick = state.map_or(0, |state| state.position_ticks);
        let marker = model["markers"].as_array().and_then(|markers| {
            markers.iter().find(|marker| {
                marker["tick"]
                    .as_u64()
                    .is_some_and(|pos| pos > u64::from(tick))
            })
        });
        Ok(Self {
            revision,
            state,
            loop_region: serde_json::from_value(model["loop"].clone())?,
            next_marker: marker
                .map(|marker| serde_json::from_value(marker.clone()))
                .transpose()?,
        })
    }

    /// Update from an acknowledged transport event. Session launch plans share
    /// the transport category and do not carry a mode, timeline or position.
    pub fn observe(&mut self, event: &Event) -> Result<()> {
        let payload = &event.payload;
        if event.kind != EventKind::Transport
            || event.revision < self.revision
            || (payload.get("loop").is_none() && payload.get("mode").is_none())
        {
            return Ok(());
        }
        self.state = if payload.get("mode").is_some() {
            Some(serde_json::from_value(json!({
                "mode":payload["mode"],"positionTicks":payload["positionTicks"],"bpm":payload["bpm"]
            }))?)
        } else {
            None
        };
        self.loop_region = serde_json::from_value(payload["loop"].clone())?;
        self.next_marker = serde_json::from_value(payload["nextMarker"].clone())?;
        self.revision = event.revision;
        Ok(())
    }

    pub fn label(&self) -> String {
        let mut text = self.state.map_or_else(
            || "Transport waiting".into(),
            |state| {
                let mode = match state.mode {
                    TransportMode::Stopped => "Stopped",
                    TransportMode::Playing => "Playing",
                    TransportMode::Recording => "Recording",
                };
                format!(
                    "{mode} · {} ticks · {:.1} BPM",
                    state.position_ticks,
                    f64::from(state.bpm)
                )
            },
        );
        if let Some(region) = &self.loop_region {
            let status = if region.enabled { "on" } else { "off" };
            text.push_str(&format!(
                " · Loop {status} {}–{}",
                region.start_tick, region.end_tick
            ));
        } else {
            text.push_str(" · Loop off");
        }
        if let Some(marker) = &self.next_marker {
            text.push_str(&format!(" · Next {} @ {}", marker.name, marker.tick));
        }
        text
    }
}

#[derive(Debug)]
pub struct EventFeed {
    cancel: UnixStream,
    incoming: Option<Receiver<std::io::Result<Event>>>,
    reader: Option<JoinHandle<()>>,
    meters: Arc<Mutex<Option<Event>>>,
}

impl EventFeed {
    pub fn connect(client: &SocketClient) -> Result<Self> {
        let (_, mut stream) = client.subscribe_with(
            json!({
                "kinds":["model","transport","history","project","engine","meters",
                         "record.take","record.warning"],"metersHz":30
            }),
            None,
            None,
        )?;
        let meters = Arc::new(Mutex::new(None));
        let writer_meters = meters.clone();
        let cancel = stream.cancellation()?;
        let (output, incoming) = mpsc::sync_channel(64);
        let reader = thread::Builder::new()
            .name("xyn-tui-events".into())
            .spawn(move || {
                loop {
                    let item = match stream.read_event() {
                        Ok(Some(event)) if event.kind == EventKind::Meters => {
                            if let Ok(mut slot) = writer_meters.try_lock() {
                                *slot = Some(event);
                            }
                            continue;
                        }
                        Ok(Some(event)) => Ok(event),
                        Ok(None) => break,
                        Err(err) => Err(err),
                    };
                    let failed = item.is_err();
                    if output.send(item).is_err() || failed {
                        break;
                    }
                }
            })?;
        Ok(Self {
            cancel,
            incoming: Some(incoming),
            reader: Some(reader),
            meters,
        })
    }

    pub fn next_event(&self) -> Result<Option<Event>> {
        match self.incoming.as_ref().expect("active feed").try_recv() {
            Ok(event) => event.map(Some).map_err(Into::into),
            Err(TryRecvError::Empty) => Ok(None),
            Err(TryRecvError::Disconnected) => Err("control event stream disconnected".into()),
        }
    }

    /// Drain a bounded batch and reconcile once at the highest observed model revision.
    pub fn update(&mut self, mixer: &mut Mixer, bar: &mut TransportBar) -> Result<bool> {
        let mut redraw = false;
        let mut model_revision = mixer.revision;
        for _ in 0..64 {
            let Some(event) = self.next_event()? else {
                break;
            };
            match event.kind {
                EventKind::Resync => {
                    self.close();
                    *self = Self::connect(&mixer.client)?;
                    mixer.refresh()?;
                    mixer.meter_peaks.clear();
                    *bar = mixer.take_transport_snapshot();
                    return Ok(true);
                }
                EventKind::Transport => {
                    bar.observe(&event)?;
                    redraw = true;
                }
                EventKind::Engine => {
                    mixer.engine_status = Some(serde_json::from_value(event.payload)?);
                    redraw = true;
                }
                EventKind::History | EventKind::Model => {
                    model_revision = model_revision.max(event.revision)
                }
                EventKind::RecordTake => {
                    if let Some(samples) = event.payload["lengthSamples"].as_u64() {
                        let track = event.payload["trackId"]
                            .as_str()
                            .and_then(|id| mixer.tracks.get(id));
                        let name = track.map_or("track", |track| track.name.as_str());
                        mixer.recording_notice =
                            Some(format!("Take added to {name} ({samples} samples)"));
                        redraw = true;
                    }
                }
                EventKind::RecordWarning => {
                    if let Some(reason) = event.payload["reason"].as_str() {
                        mixer.recording_notice = Some(format!("Take import failed: {reason}"));
                        redraw = true;
                    }
                }
                _ => {}
            }
        }
        if model_revision > mixer.revision {
            mixer.refresh()?;
            redraw = true;
        }
        if let Ok(mut slot) = self.meters.try_lock()
            && let Some(event) = slot.take()
            && let Some(tracks) = event.payload["tracks"].as_object()
        {
            mixer.meter_peaks = tracks
                .iter()
                .filter_map(|(id, value)| {
                    let peak = value["channels"]
                        .as_array()?
                        .iter()
                        .filter_map(|channel| channel["samplePeak"].as_f64())
                        .reduce(f64::max)?;
                    Some((id.clone(), peak))
                })
                .collect();
            redraw = true;
        }
        Ok(redraw)
    }

    fn close(&mut self) {
        self.incoming.take();
        let _ = self.cancel.shutdown(Shutdown::Both);
        if let Some(reader) = self.reader.take() {
            let _ = reader.join();
        }
    }
}

impl Drop for EventFeed {
    fn drop(&mut self) {
        self.close();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recording_events_supply_status_notices() {
        let (cancel, _peer) = UnixStream::pair().unwrap();
        let (send, incoming) = mpsc::sync_channel(2);
        let mut feed = EventFeed {
            cancel,
            incoming: Some(incoming),
            reader: None,
            meters: Default::default(),
        };
        let mut mixer = Mixer {
            client: SocketClient::new("unused.sock".into()),
            tracks: Default::default(),
            patterns: Default::default(),
            transport_snapshot: Default::default(),
            engine_status: None,
            meter_peaks: Default::default(),
            selected: 0,
            recording_notice: None,
            revision: 5,
        };
        let mut bar = TransportBar::default();
        for (sequence, kind, payload, expected) in [
            (
                1,
                EventKind::RecordTake,
                json!({"trackId":"unknown","lengthSamples":1024}),
                "Take added to track (1024 samples)",
            ),
            (
                2,
                EventKind::RecordWarning,
                json!({"reason":"could not read take"}),
                "Take import failed: could not read take",
            ),
        ] {
            send.send(Ok(Event {
                sequence,
                revision: 5,
                kind,
                payload,
            }))
            .unwrap();
            assert!(feed.update(&mut mixer, &mut bar).unwrap());
            assert_eq!(mixer.take_recording_notice().as_deref(), Some(expected));
            assert!(mixer.take_recording_notice().is_none());
        }
    }
}
