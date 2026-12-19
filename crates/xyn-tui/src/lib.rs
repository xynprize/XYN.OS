//! Keyboard mixer commands against the shared XynOS socket.

mod editor;
mod live;
pub use editor::{Edit, Editor, Panel, Pattern};
pub use live::{EventFeed, TransportBar};

use std::collections::BTreeMap;

use serde::Deserialize;
use serde_json::{Value, json};
use xyn_cli::{Result, SocketClient, fresh_id};
use xyn_model::GainDb;
use xyn_protocol::{Capability, EngineHealth, EngineStatus, required_capability, tool_request};

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Track {
    pub name: String,
    pub kind: String,
    pub colour: Option<String>,
    #[serde(default)]
    pub display_order: i32,
    pub input: Option<xyn_protocol::TrackInput>,
    pub gain_db: f32,
    pub armed: bool,
    #[serde(default)]
    pub muted: bool,
    #[serde(default)]
    pub solo: bool,
    #[serde(default)]
    pub pan: f32,
    #[serde(default)]
    pub phase_invert: bool,
    #[serde(default, rename = "swapLR")]
    pub swap_lr: bool,
    #[serde(default)]
    pub stereo_separation: f32,
    #[serde(default)]
    pub fx_off: bool,
    effect_chain: Vec<String>,
    effects: BTreeMap<String, Effect>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Effect {
    pub plugin_id: String,
    pub display_name: Option<String>,
    pub bypass: bool,
}

impl Track {
    pub fn effects(&self) -> impl Iterator<Item = &Effect> {
        self.effect_chain
            .iter()
            .filter_map(|id| self.effects.get(id))
    }

    /// Effect instance IDs in chain order.
    pub fn effect_ids(&self) -> &[String] {
        &self.effect_chain
    }
}

#[derive(Debug, Clone)]
pub enum Action {
    Gain(f32),
    ToggleMute,
    ToggleArm,
    ToggleSolo,
    Pan(f32),
    TogglePhase,
    ToggleSwap,
    Separation(f32),
    ToggleFx,
    Insert(String),
    CreateTrack(Value),
    SetTrackInput {
        track_id: String,
        input: Option<xyn_protocol::TrackInput>,
    },
    ReorderTrack(isize),
    /// Remove one effect, named by IDs captured when the user chose it.
    Remove {
        track_id: String,
        instance_id: String,
    },
    Undo,
    Redo,
}

#[derive(Debug)]
pub struct Mixer {
    client: SocketClient,
    pub tracks: BTreeMap<String, Track>,
    pub patterns: BTreeMap<String, Pattern>,
    transport_snapshot: TransportBar,
    pub engine_status: Option<EngineStatus>,
    pub meter_peaks: BTreeMap<String, f64>,
    pub selected: usize,
    recording_notice: Option<String>,
    revision: u64,
}

impl Mixer {
    pub fn connect(client: SocketClient) -> Result<Self> {
        let mut mixer = Self {
            client,
            tracks: BTreeMap::new(),
            patterns: BTreeMap::new(),
            transport_snapshot: TransportBar::default(),
            engine_status: None,
            meter_peaks: BTreeMap::new(),
            selected: 0,
            recording_notice: None,
            revision: 0,
        };
        mixer.refresh()?;
        Ok(mixer)
    }

    /// O(project size) to replace the view from one consistent snapshot.
    pub fn refresh(&mut self) -> Result<()> {
        let response = self.client.query("project.get")?;
        let mut model = response
            .result
            .ok_or("control service omitted its snapshot")?;
        let tracks = serde_json::from_value(model["tracks"].take())?;
        let patterns = if model["patterns"].is_null() {
            BTreeMap::new()
        } else {
            serde_json::from_value(model["patterns"].take())?
        };
        let transport = TransportBar::from_snapshot(&model, response.revision)?;
        self.engine_status = serde_json::from_value(model["engineStatus"].take())?;
        self.patterns = patterns;
        self.transport_snapshot = transport;
        let previous = self.selected_track().map(|(id, _)| id.clone());
        self.tracks = tracks;
        // Reconciliation uses a copied key so insertions don't change selection.
        self.selected = previous
            .and_then(|id| self.ordered_tracks().position(|(track, _)| track == &id))
            .unwrap_or_else(|| self.selected.min(self.tracks.len().saturating_sub(1)));
        self.revision = response.revision;
        Ok(())
    }

    pub fn take_transport_snapshot(&mut self) -> TransportBar {
        std::mem::take(&mut self.transport_snapshot)
    }

    pub fn take_recording_notice(&mut self) -> Option<String> {
        self.recording_notice.take()
    }

    /// Dispatch one native route. Edits use the displayed revision and reconcile afterward.
    pub fn call_route(&mut self, route: &str, args: Value) -> Result<Option<Value>> {
        let capability = required_capability(route).ok_or("unknown native route")?;
        let response = match route {
            "events.subscribe" | "session.restrict" => {
                return Err("use a dedicated socket connection for this route".into());
            }
            "project.get" if args.as_object().is_some_and(|args| args.is_empty()) => {
                self.client.query(route)
            }
            "project.transaction" | "project.preview" => {
                let id = fresh_id()?;
                let mut request = tool_request(id.clone(), route.into(), args, Some(self.revision));
                request.transaction_id = Some(id);
                self.client.send(&request)
            }
            _ => self.client.command(route, args, Some(self.revision)),
        };
        if capability != Capability::Read {
            let refreshed = self.refresh();
            let response = response?;
            refreshed?;
            return Ok(response.result);
        }
        Ok(response?.result)
    }

    pub fn engine_label(&self) -> String {
        match self.engine_status.as_ref().map(|status| &status.health) {
            None => "Engine status unavailable".into(),
            Some(EngineHealth::Running) => "Engine running".into(),
            Some(EngineHealth::Degraded { reason }) => format!("Engine degraded · {reason}"),
            Some(EngineHealth::Failed { reason }) => format!("Engine failed · {reason}"),
        }
    }

    /// O(tracks log tracks). Keep the rendered rows and selection in the same order.
    pub fn ordered_tracks(&self) -> impl Iterator<Item = (&String, &Track)> {
        let mut tracks = self.tracks.iter().collect::<Vec<_>>();
        tracks.sort_unstable_by_key(|(id, track)| (track.display_order, *id));
        tracks.into_iter()
    }

    pub fn selected_track(&self) -> Option<(&String, &Track)> {
        self.ordered_tracks().nth(self.selected)
    }

    pub fn select(&mut self, delta: isize) {
        self.selected = self
            .selected
            .saturating_add_signed(delta)
            .min(self.tracks.len().saturating_sub(1));
    }

    /// Capture the effect shown at a one-based slot of the selected track.
    /// The removal keeps that target even if live updates reorder the chain
    /// or change the selection before it is applied.
    pub fn removal(&self, slot: usize) -> Result<Action> {
        let (id, track) = self.selected_track().ok_or("select a track first")?;
        removal(id, &track.effect_chain, slot)
    }

    /// Send one revision-checked action, then display the service's current state.
    pub fn apply(&mut self, action: Action) -> Result<()> {
        let (route, args) = match action {
            Action::Undo => ("project.undo", json!({})),
            Action::Redo => ("project.redo", json!({})),
            Action::CreateTrack(mut args) => {
                args.as_object_mut()
                    .ok_or("enter a track creation JSON object")?
                    .insert("trackId".into(), fresh_id()?.into());
                ("track.create", args)
            }
            Action::SetTrackInput { track_id, input } => {
                ("track.setInput", json!({"trackId":track_id,"input":input}))
            }
            Action::ReorderTrack(delta) => {
                let (selected, _) = self.selected_track().ok_or("select a track first")?;
                let mut order = self
                    .ordered_tracks()
                    .filter(|(_, track)| track.kind != "master")
                    .map(|(id, _)| id)
                    .collect::<Vec<_>>();
                let index = order
                    .iter()
                    .position(|id| *id == selected)
                    .ok_or("the master cannot be reordered")?;
                let Some(destination) =
                    index.checked_add_signed(delta).filter(|&i| i < order.len())
                else {
                    return Ok(());
                };
                order.swap(index, destination);
                ("track.reorder", json!({"trackIds":order}))
            }
            Action::Remove {
                track_id,
                instance_id,
            } => {
                if !self
                    .tracks
                    .get(&track_id)
                    .is_some_and(|track| track.effect_chain.contains(&instance_id))
                {
                    return Err("that effect is no longer on the track; nothing was removed".into());
                }
                (
                    "fx.remove",
                    json!({"trackId":track_id,"instanceId":instance_id}),
                )
            }
            action => {
                let (id, track) = self.selected_track().ok_or("select a track first")?;
                let Some(command) = edit(id, track, action)? else {
                    return Ok(());
                };
                command
            }
        };
        self.apply_command(route, args)
    }

    fn apply_command(&mut self, route: &str, args: Value) -> Result<()> {
        let result = self.client.command(route, args, Some(self.revision));
        // A stale revision or refusal also gets an authoritative refresh.
        let refreshed = self.refresh();
        let response = result?;
        refreshed?;
        if let Some(warning) = response
            .result
            .as_ref()
            .and_then(|v| v["journalWarning"].as_str())
        {
            return Err(warning.to_owned().into());
        }
        Ok(())
    }
}

fn edit(id: &str, track: &Track, action: Action) -> Result<Option<(&'static str, Value)>> {
    Ok(Some(match action {
        Action::Gain(delta) => {
            let gain = GainDb::new((track.gain_db + delta).clamp(GainDb::MIN, GainDb::MAX))?;
            if gain.db() == track.gain_db {
                return Ok(None);
            }
            ("track.set", json!({"trackId":id,"gainDb":gain.db()}))
        }
        Action::ToggleMute => ("track.set", json!({"trackId":id,"muted":!track.muted})),
        Action::ToggleArm => ("track.set", json!({"trackId":id,"arm":!track.armed})),
        Action::ToggleSolo => ("track.set", json!({"trackId":id,"solo":!track.solo})),
        Action::Pan(delta) => (
            "track.set",
            json!({"trackId":id,"pan":((track.pan + delta) * 10.0).round().clamp(-10.0,10.0)/10.0}),
        ),
        Action::TogglePhase => (
            "track.set",
            json!({"trackId":id,"phaseInvert":!track.phase_invert}),
        ),
        Action::ToggleSwap => ("track.set", json!({"trackId":id,"swapLR":!track.swap_lr})),
        Action::Separation(delta) => (
            "track.set",
            json!({"trackId":id,"stereoSeparation":((track.stereo_separation+delta)*10.0).round().clamp(-10.0,10.0)/10.0}),
        ),
        Action::ToggleFx => ("track.set", json!({"trackId":id,"fxOff":!track.fx_off})),
        Action::Insert(plugin) => (
            "fx.add",
            json!({"trackId":id,"instanceId":fresh_id()?,"pluginId":plugin}),
        ),
        Action::Remove { .. }
        | Action::Undo
        | Action::Redo
        | Action::CreateTrack(_)
        | Action::SetTrackInput { .. }
        | Action::ReorderTrack(_) => {
            unreachable!("handled before selection")
        }
    }))
}

/// Resolve a one-based slot in a captured effect chain to a removal.
pub fn removal(track_id: &str, chain: &[String], slot: usize) -> Result<Action> {
    let instance_id = slot
        .checked_sub(1)
        .and_then(|index| chain.get(index))
        .ok_or("effect slot is out of range")?;
    Ok(Action::Remove {
        track_id: track_id.to_owned(),
        instance_id: instance_id.clone(),
    })
}
