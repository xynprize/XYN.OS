//! In-memory engine for unit tests: it keeps what a Maolan engine would hold, logs every call,
//! and can refuse or time out on a chosen call.

use std::{
    cell::RefCell,
    collections::{BTreeMap, BTreeSet},
    path::PathBuf,
    rc::Rc,
};

use crate::backend::{
    Backend, BackendError, BackendResult, ClipKind, ClipLoad, DeviceInfo, MASTER_OUTPUT,
    RecordedMidi, RecordedTake, RecordingStop,
};

#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct FakeTrack {
    pub(crate) level: f32,
    pub(crate) balance: f32,
    pub(crate) phase_inverted: bool,
    pub(crate) swapped: bool,
    pub(crate) separation: f32,
    pub(crate) muted: bool,
    pub(crate) armed: bool,
    pub(crate) monitoring: bool,
    pub(crate) clips: Vec<ClipLoad>,
    /// An instrument track (MIDI in, no audio in).
    pub(crate) instrument_track: bool,
    /// The loaded instrument's state, on an instrument track.
    pub(crate) instrument: Option<Vec<u8>>,
    /// MIDI input devices routed to the track.
    pub(crate) midi_from: BTreeSet<String>,
    /// Whether the instrument hears the live MIDI input.
    pub(crate) midi_monitoring: bool,
}

#[derive(Debug)]
pub(crate) struct Fake {
    pub(crate) tracks: BTreeMap<String, FakeTrack>,
    pub(crate) master: FakeTrack,
    pub(crate) routed: BTreeSet<String>,
    pub(crate) playing: bool,
    pub(crate) position: u64,
    pub(crate) tempo: f64,
    pub(crate) loop_range: Option<(u64, u64)>,
    pub(crate) restarts: usize,
    pub(crate) calls: Vec<String>,
    /// Fail the first call whose log line starts with the prefix, without effect.
    pub(crate) fail: Vec<(String, BackendError)>,
    pub(crate) rate: u32,
    /// Whether a real input is open (`DeviceInfo::capture`): only after a restart that wanted one.
    pub(crate) capture: bool,
    pub(crate) input_wanted: bool,
    /// Whether the device has an input that opens.
    pub(crate) input_available: bool,
    pub(crate) record_enabled: bool,
    /// Where takes are written, as Maolan's session directory.
    pub(crate) session_dir: Option<PathBuf>,
    /// Frames each armed track records before the next stop.
    pub(crate) take_frames: u32,
    /// Fail writing the next take on this engine track, as Maolan reports it.
    pub(crate) fail_take: Option<String>,
    takes: usize,
    /// Open MIDI input devices.
    pub(crate) midi_devices: Vec<String>,
    /// Notes the next recording hears on every routed MIDI input: (start, length) in samples
    /// from where recording started, pitch and velocity.
    pub(crate) played: Vec<(u64, u64, u8, u8)>,
}

impl Default for Fake {
    fn default() -> Self {
        Self {
            tracks: BTreeMap::new(),
            master: FakeTrack::default(),
            routed: BTreeSet::new(),
            playing: false,
            position: 0,
            tempo: 120.0,
            loop_range: None,
            restarts: 0,
            calls: Vec::new(),
            fail: Vec::new(),
            rate: 48_000,
            capture: false,
            input_wanted: false,
            input_available: true,
            record_enabled: false,
            session_dir: None,
            take_frames: 4_800,
            fail_take: None,
            takes: 0,
            midi_devices: Vec::new(),
            played: Vec::new(),
        }
    }
}

impl Fake {
    pub(crate) fn fail_on(&mut self, prefix: &str, err: BackendError) {
        self.fail.push((prefix.into(), err));
    }

    fn call(&mut self, line: String) -> BackendResult<()> {
        if let Some(at) = self
            .fail
            .iter()
            .position(|(prefix, _)| line.starts_with(prefix))
        {
            let (_, err) = self.fail.remove(at);
            self.calls.push(format!("{line} -> {err}"));
            return Err(err);
        }
        self.calls.push(line);
        Ok(())
    }

    fn track(&mut self, name: &str) -> BackendResult<&mut FakeTrack> {
        if name == MASTER_OUTPUT {
            return Ok(&mut self.master);
        }
        self.tracks
            .get_mut(name)
            .ok_or_else(|| BackendError::Rejected(format!("no track {name}")))
    }

    /// Calls since the last take, for checking exactly what an edit sent.
    pub(crate) fn take_calls(&mut self) -> Vec<String> {
        std::mem::take(&mut self.calls)
    }
}

/// Tests keep a handle to the fake while the session owns the adapter.
pub(crate) type Shared = Rc<RefCell<Fake>>;

impl Backend for Shared {
    fn identity(&self) -> String {
        self.borrow().identity()
    }
    fn device(&self) -> DeviceInfo {
        self.borrow().device()
    }
    fn add_track(&mut self, name: &str) -> BackendResult<()> {
        self.borrow_mut().add_track(name)
    }
    fn remove_track(&mut self, name: &str) -> BackendResult<()> {
        self.borrow_mut().remove_track(name)
    }
    fn route_to_output(&mut self, name: &str) -> BackendResult<()> {
        self.borrow_mut().route_to_output(name)
    }
    fn set_level(&mut self, name: &str, db: f32) -> BackendResult<()> {
        self.borrow_mut().set_level(name, db)
    }
    fn set_balance(&mut self, name: &str, balance: f32) -> BackendResult<()> {
        self.borrow_mut().set_balance(name, balance)
    }
    fn toggle_phase(&mut self, name: &str) -> BackendResult<()> {
        self.borrow_mut().toggle_phase(name)
    }
    fn set_swap(&mut self, name: &str, swap: bool) -> BackendResult<()> {
        self.borrow_mut().set_swap(name, swap)
    }
    fn set_stereo_width(&mut self, name: &str, width: f32) -> BackendResult<()> {
        self.borrow_mut().set_stereo_width(name, width)
    }
    fn toggle_mute(&mut self, name: &str) -> BackendResult<()> {
        self.borrow_mut().toggle_mute(name)
    }
    fn toggle_arm(&mut self, name: &str) -> BackendResult<()> {
        self.borrow_mut().toggle_arm(name)
    }
    fn toggle_input_monitor(&mut self, name: &str) -> BackendResult<()> {
        self.borrow_mut().toggle_input_monitor(name)
    }
    fn set_record_enabled(&mut self, on: bool) -> BackendResult<()> {
        self.borrow_mut().set_record_enabled(on)
    }
    fn stop_recording(&mut self) -> BackendResult<RecordingStop> {
        self.borrow_mut().stop_recording()
    }
    fn add_clip(&mut self, track: &str, clip: &ClipLoad) -> BackendResult<()> {
        self.borrow_mut().add_clip(track, clip)
    }
    fn add_instrument_track(&mut self, name: &str) -> BackendResult<()> {
        self.borrow_mut().add_instrument_track(name)
    }
    fn load_instrument(&mut self, track: &str, state: &[u8]) -> BackendResult<()> {
        self.borrow_mut().load_instrument(track, state)
    }
    fn unload_instrument(&mut self, track: &str) -> BackendResult<()> {
        self.borrow_mut().unload_instrument(track)
    }
    fn set_loop(&mut self, range: Option<(u64, u64)>) -> BackendResult<()> {
        self.borrow_mut().set_loop(range)
    }
    fn remove_clip(&mut self, track: &str, kind: ClipKind, index: usize) -> BackendResult<()> {
        self.borrow_mut().remove_clip(track, kind, index)
    }
    fn play(&mut self) -> BackendResult<()> {
        self.borrow_mut().play()
    }
    fn stop(&mut self) -> BackendResult<u64> {
        self.borrow_mut().stop()
    }
    fn seek(&mut self, sample: u64) -> BackendResult<()> {
        self.borrow_mut().seek(sample)
    }
    fn set_tempo(&mut self, bpm: f64) -> BackendResult<()> {
        self.borrow_mut().set_tempo(bpm)
    }
    fn track_names(&mut self) -> BackendResult<Vec<String>> {
        self.borrow_mut().track_names()
    }
    fn want_input(&mut self, on: bool) -> bool {
        self.borrow_mut().want_input(on)
    }
    fn midi_input_devices(&self) -> Vec<String> {
        self.borrow().midi_input_devices()
    }
    fn route_midi_input(&mut self, device: &str, track: &str, on: bool) -> BackendResult<()> {
        self.borrow_mut().route_midi_input(device, track, on)
    }
    fn toggle_midi_monitor(&mut self, track: &str) -> BackendResult<()> {
        self.borrow_mut().toggle_midi_monitor(track)
    }
    fn wants_input(&self) -> bool {
        self.borrow().wants_input()
    }
    fn restart(&mut self) -> BackendResult<()> {
        self.borrow_mut().restart()
    }
}

impl Backend for Fake {
    fn identity(&self) -> String {
        "fake".into()
    }

    fn device(&self) -> DeviceInfo {
        DeviceInfo {
            sample_rate_hz: self.rate,
            period_frames: 1024,
            input_channels: 2,
            output_channels: 2,
            capture: self.capture,
        }
    }

    fn add_track(&mut self, name: &str) -> BackendResult<()> {
        self.call(format!("add_track {name}"))?;
        if self.tracks.contains_key(name) {
            return Err(BackendError::Rejected("duplicate".into()));
        }
        self.tracks.insert(name.into(), FakeTrack::default());
        Ok(())
    }

    fn remove_track(&mut self, name: &str) -> BackendResult<()> {
        self.call(format!("remove_track {name}"))?;
        self.tracks.remove(name);
        self.routed.remove(name);
        Ok(())
    }

    fn route_to_output(&mut self, name: &str) -> BackendResult<()> {
        self.call(format!("route {name}"))?;
        self.track(name)?;
        self.routed.insert(name.into());
        Ok(())
    }

    fn set_level(&mut self, name: &str, db: f32) -> BackendResult<()> {
        self.call(format!("level {name} {db}"))?;
        self.track(name)?.level = db;
        Ok(())
    }

    fn set_balance(&mut self, name: &str, balance: f32) -> BackendResult<()> {
        self.call(format!("balance {name} {balance}"))?;
        self.track(name)?.balance = balance;
        Ok(())
    }
    fn toggle_phase(&mut self, name: &str) -> BackendResult<()> {
        self.call(format!("phase {name}"))?;
        let track = self.track(name)?;
        track.phase_inverted = !track.phase_inverted;
        Ok(())
    }
    fn set_swap(&mut self, name: &str, swap: bool) -> BackendResult<()> {
        self.call(format!("swap {name} {swap}"))?;
        self.track(name)?.swapped = swap;
        Ok(())
    }
    fn set_stereo_width(&mut self, name: &str, width: f32) -> BackendResult<()> {
        self.call(format!("width {name} {width}"))?;
        self.track(name)?.separation = 1.0 - width;
        Ok(())
    }
    fn toggle_mute(&mut self, name: &str) -> BackendResult<()> {
        self.call(format!("mute {name}"))?;
        let track = self.track(name)?;
        track.muted = !track.muted;
        Ok(())
    }

    fn toggle_arm(&mut self, name: &str) -> BackendResult<()> {
        self.call(format!("arm {name}"))?;
        let track = self.track(name)?;
        track.armed = !track.armed;
        Ok(())
    }

    fn toggle_input_monitor(&mut self, name: &str) -> BackendResult<()> {
        self.call(format!("monitor {name}"))?;
        let track = self.track(name)?;
        track.monitoring = !track.monitoring;
        Ok(())
    }

    fn set_record_enabled(&mut self, on: bool) -> BackendResult<()> {
        self.call(format!("record {on}"))?;
        self.record_enabled = on;
        Ok(())
    }

    /// As Maolan: each armed track's take is a stereo float WAV under `audio/`, appended to the
    /// track's clip list, starting where the transport was.
    fn stop_recording(&mut self) -> BackendResult<RecordingStop> {
        self.call("stop recording".into())?;
        let mut stop = RecordingStop {
            sample: self.position,
            ..RecordingStop::default()
        };
        if self.playing && self.record_enabled {
            let dir = self
                .session_dir
                .clone()
                .expect("a fake that records needs a session directory")
                .join("audio");
            std::fs::create_dir_all(&dir).unwrap();
            let armed: Vec<String> = self
                .tracks
                .iter()
                .filter(|(_, track)| track.armed)
                .map(|(name, _)| name.clone())
                .collect();
            for name in armed {
                if self.fail_take.as_deref() == Some(name.as_str()) {
                    self.fail_take = None;
                    stop.failures
                        .push(format!("Failed to write recording for {name}"));
                    continue;
                }
                self.takes += 1;
                let path = dir.join(format!("{name}_{}.wav", self.takes));
                write_stereo_take(&path, self.rate, self.take_frames, self.takes);
                let take = RecordedTake {
                    track: name.clone(),
                    path: path.clone(),
                    start: self.position,
                    frames: u64::from(self.take_frames),
                    channels: 2,
                };
                self.tracks.get_mut(&name).unwrap().clips.push(ClipLoad {
                    clip_id: format!("maolan-{}", self.takes),
                    kind: ClipKind::Audio,
                    path,
                    start: take.start,
                    offset: 0,
                    length: take.frames,
                });
                stop.takes.push(take);
            }
            let heard: Vec<String> = self
                .tracks
                .iter()
                .filter(|(_, track)| track.armed && !track.midi_from.is_empty())
                .map(|(name, _)| name.clone())
                .collect();
            if !self.played.is_empty() {
                for name in heard {
                    let midi = self.session_dir.clone().unwrap().join("midi");
                    std::fs::create_dir_all(&midi).unwrap();
                    self.takes += 1;
                    let path = midi.join(format!("{name}_{}.mid", self.takes));
                    write_midi_take(&path, self.rate, &self.played);
                    self.tracks.get_mut(&name).unwrap().clips.push(ClipLoad {
                        clip_id: format!("maolan-{}", self.takes),
                        kind: ClipKind::Midi,
                        path: path.clone(),
                        start: self.position,
                        offset: 0,
                        length: 1,
                    });
                    stop.midi_takes.push(RecordedMidi {
                        track: name,
                        path,
                        start: self.position,
                    });
                }
            }
            self.position += u64::from(self.take_frames);
        }
        self.playing = false;
        self.record_enabled = false;
        Ok(stop)
    }

    fn add_clip(&mut self, track: &str, clip: &ClipLoad) -> BackendResult<()> {
        self.call(format!("add_clip {track} {}", clip.clip_id))?;
        if (clip.kind == ClipKind::Midi) != self.track(track)?.instrument_track {
            return Err(BackendError::Rejected(
                "clip kind does not fit the track".into(),
            ));
        }
        self.track(track)?.clips.push(clip.clone());
        Ok(())
    }

    fn remove_clip(&mut self, track: &str, kind: ClipKind, index: usize) -> BackendResult<()> {
        let line = match kind {
            ClipKind::Audio => format!("remove_clip {track} {index}"),
            ClipKind::Midi => format!("remove_midi_clip {track} {index}"),
        };
        self.call(line)?;
        let clips = &mut self.track(track)?.clips;
        if let Some(at) = clips
            .iter()
            .enumerate()
            .filter(|(_, clip)| clip.kind == kind)
            .nth(index)
            .map(|(at, _)| at)
        {
            clips.remove(at);
        }
        Ok(())
    }

    fn add_instrument_track(&mut self, name: &str) -> BackendResult<()> {
        self.call(format!("add_instrument_track {name}"))?;
        if self.tracks.contains_key(name) {
            return Err(BackendError::Rejected("duplicate".into()));
        }
        self.tracks.insert(
            name.into(),
            FakeTrack {
                instrument_track: true,
                ..FakeTrack::default()
            },
        );
        Ok(())
    }

    fn load_instrument(&mut self, track: &str, state: &[u8]) -> BackendResult<()> {
        self.call(format!("load_instrument {track}"))?;
        if self.playing {
            return Err(BackendError::Rejected(
                "stop playback before loading CLAP plugins".into(),
            ));
        }
        let held = self.track(track)?;
        if !held.instrument_track || held.instrument.is_some() {
            return Err(BackendError::Rejected(
                "not an empty instrument track".into(),
            ));
        }
        held.instrument = Some(state.to_vec());
        Ok(())
    }

    fn unload_instrument(&mut self, track: &str) -> BackendResult<()> {
        self.call(format!("unload_instrument {track}"))?;
        self.track(track)?.instrument = None;
        Ok(())
    }

    fn set_loop(&mut self, range: Option<(u64, u64)>) -> BackendResult<()> {
        self.call(match range {
            Some((start, end)) => format!("loop {start}..{end}"),
            None => "loop off".into(),
        })?;
        self.loop_range = range;
        Ok(())
    }

    fn play(&mut self) -> BackendResult<()> {
        self.call("play".into())?;
        self.playing = true;
        Ok(())
    }

    fn stop(&mut self) -> BackendResult<u64> {
        self.call("stop".into())?;
        self.playing = false;
        Ok(self.position)
    }

    fn seek(&mut self, sample: u64) -> BackendResult<()> {
        self.call(format!("seek {sample}"))?;
        self.position = sample;
        Ok(())
    }

    fn set_tempo(&mut self, bpm: f64) -> BackendResult<()> {
        self.call(format!("tempo {bpm}"))?;
        self.tempo = bpm;
        Ok(())
    }

    fn track_names(&mut self) -> BackendResult<Vec<String>> {
        Ok(self.tracks.keys().cloned().collect())
    }

    fn restart(&mut self) -> BackendResult<()> {
        self.call("restart".into())?;
        self.tracks.clear();
        self.routed.clear();
        self.master = FakeTrack::default();
        self.playing = false;
        self.record_enabled = false;
        self.position = 0;
        self.tempo = 120.0;
        self.loop_range = None;
        self.restarts += 1;
        self.capture = self.input_wanted && self.input_available;
        Ok(())
    }

    fn midi_input_devices(&self) -> Vec<String> {
        self.midi_devices.clone()
    }

    fn route_midi_input(&mut self, device: &str, track: &str, on: bool) -> BackendResult<()> {
        self.call(format!("route_midi {device} {track} {on}"))?;
        if !self.midi_devices.iter().any(|open| open == device) {
            return Err(BackendError::Rejected("no such MIDI input".into()));
        }
        let routed = &mut self.track(track)?.midi_from;
        if on {
            routed.insert(device.to_owned());
        } else {
            routed.remove(device);
        }
        Ok(())
    }

    fn toggle_midi_monitor(&mut self, track: &str) -> BackendResult<()> {
        self.call(format!("midi_monitor {track}"))?;
        let track = self.track(track)?;
        track.midi_monitoring = !track.midi_monitoring;
        Ok(())
    }

    fn wants_input(&self) -> bool {
        self.input_wanted
    }

    fn want_input(&mut self, on: bool) -> bool {
        let changed = self.input_wanted != on;
        self.input_wanted = on;
        changed
    }
}

/// A MIDI take as Maolan writes one: notes from the start, at 120 BPM.
fn write_midi_take(path: &std::path::Path, rate: u32, played: &[(u64, u64, u8, u8)]) {
    let tick = |sample: u64| sample * 1_920 / u64::from(rate);
    let notes = played
        .iter()
        .map(|&(start, length, pitch, velocity)| xyn_midi_file::Note {
            start: tick(start),
            length: tick(length).max(1),
            channel: 0,
            pitch,
            velocity,
        })
        .collect();
    let track = xyn_midi_file::Track {
        notes,
        tempos: vec![xyn_midi_file::Tempo {
            tick: 0,
            micros_per_quarter: 500_000,
        }],
        ..xyn_midi_file::Track::default()
    };
    std::fs::write(path, xyn_midi_file::write(&[track]).unwrap()).unwrap();
}

/// A stereo 32-bit float take whose bytes differ per take (`seed` sets the tone).
fn write_stereo_take(path: &std::path::Path, rate: u32, frames: u32, seed: usize) {
    let spec = hound::WavSpec {
        channels: 2,
        sample_rate: rate,
        bits_per_sample: 32,
        sample_format: hound::SampleFormat::Float,
    };
    let mut wav = hound::WavWriter::create(path, spec).unwrap();
    let hz = 220.0 * seed as f32;
    for n in 0..frames {
        let sample = 0.25 * (std::f32::consts::TAU * hz * n as f32 / rate as f32).sin();
        wav.write_sample(sample).unwrap();
        wav.write_sample(-sample).unwrap();
    }
    wav.finalize().unwrap();
}
