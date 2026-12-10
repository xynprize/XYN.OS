//! The mixer as the shell shows it: the session's tracks in the shell's own order, and the few things the shell
//! can change through the control API today.
//!
//! What a strip shows comes from two places. [`Held`] is what the session reports and is shown only once the
//! session has answered `applied`. [`Look`] is what the design draws and the control API cannot hold yet
//! (number, colour, pan, meters and the rest of `docs/design/08-tracks.md`, "What the engine cannot hold yet");
//! the shell draws it from the mockup's demo project and nothing changes it.

use serde_json::{Value, json};
use xyn_protocol::{Error, ErrorCode, MAX_PATTERN_STEPS, Response, Status, TICKS_PER_BEAT};

use crate::desk::Desk;

/// The mockup's fader law: three quarters of the way up is 0 dB, the top is +6 dB, and the travel is 24 dB.
pub const FADER_UNITY: f32 = 0.75;
pub const FADER_SPAN_DB: f32 = 24.0;

pub fn fader_to_db(position: f32) -> f32 {
    (position.clamp(0.0, 1.0) - FADER_UNITY) * FADER_SPAN_DB
}

pub fn db_to_fader(gain_db: f32) -> f32 {
    (gain_db / FADER_SPAN_DB + FADER_UNITY).clamp(0.0, 1.0)
}

/// How the mockup writes a level under a strip.
pub fn db_text(gain_db: f32) -> String {
    let rounded = (gain_db * 10.0).round() / 10.0;
    if rounded > 0.0 {
        format!("+{rounded:.1}")
    } else if rounded == 0.0 {
        "0.0".to_owned()
    } else {
        format!("{rounded:.1}")
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Master,
    Bus,
    Instrument,
    Audio,
    Return,
}

/// What the session reports of a track.
#[derive(Debug, Clone, PartialEq)]
pub struct Held {
    pub name: String,
    pub gain_db: f32,
    pub armed: bool,
    pub muted: bool,
}

/// What the design draws on a strip and the control API has no word for yet.
#[derive(Debug, Clone, PartialEq)]
pub struct Look {
    pub number: String,
    pub kind: Kind,
    /// A track colour of the tokens, such as `red`.
    pub colour: &'static str,
    /// The colour of the folder band above the number, if the strip is in a folder or is one.
    pub group: Option<&'static str>,
    pub pan: f32,
    pub separation: f32,
    pub level: f32,
    pub phase: bool,
    pub swapped: bool,
    pub effects_held: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Strip {
    pub id: String,
    pub held: Held,
    pub look: Look,
}

/// Why a change was not made: the session's own code and words.
pub type Refusal = Error;

#[derive(Debug)]
pub struct Mixer {
    desk: Desk,
    strips: Vec<Strip>,
    selected: usize,
    refused: Option<String>,
    drags: u64,
    /// The session's revision when the mixer last read the project.
    seen: Option<u64>,
    /// How many times the strips were made anew; a shell keeps its layout while this stays the same.
    shape: u64,
    /// The project as the session last reported it, for the playlist.
    project: Value,
    /// A word for the bar that is not the session's answer: what a press on a control with no engine call did.
    told: Option<String>,
    /// The pattern a press on an empty part of the playlist places: the last one placed or made.
    brush: Option<String>,
}

/// What a refresh found.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refresh {
    /// Nothing changed.
    Same,
    /// A track's held values changed.
    Values,
    /// Tracks were made or removed, so the strips and the layout are new.
    Tracks,
}

// The mockup's demo project (design/preview/preview.js, TRACKS), in the order the mixer docks its strips:
// number, name, kind, colour, folder, fader position, meter level, separation, flags.
type Demo = (
    &'static str,
    &'static str,
    Kind,
    &'static str,
    Option<&'static str>,
    f32,
    f32,
    f32,
    &'static str,
);
const DEMO: [Demo; 15] = [
    (
        "M",
        "Master",
        Kind::Master,
        "amber",
        None,
        0.75,
        0.80,
        0.0,
        "",
    ),
    (
        "B1",
        "Drums",
        Kind::Bus,
        "red",
        Some("red"),
        0.70,
        0.72,
        0.0,
        "",
    ),
    (
        "1",
        "Kick",
        Kind::Instrument,
        "red",
        Some("red"),
        0.72,
        0.70,
        1.0,
        "",
    ),
    (
        "2",
        "Clap",
        Kind::Instrument,
        "orange",
        Some("red"),
        0.66,
        0.50,
        0.0,
        "",
    ),
    (
        "3",
        "Hat",
        Kind::Instrument,
        "amber",
        Some("red"),
        0.58,
        0.42,
        -0.3,
        "",
    ),
    (
        "4",
        "Open hat",
        Kind::Instrument,
        "amber",
        Some("red"),
        0.55,
        0.20,
        0.0,
        "",
    ),
    (
        "5",
        "Snare",
        Kind::Instrument,
        "orange",
        Some("red"),
        0.64,
        0.48,
        0.0,
        "",
    ),
    (
        "6",
        "Perc",
        Kind::Instrument,
        "lime",
        Some("red"),
        0.50,
        0.0,
        0.0,
        "m",
    ),
    (
        "7",
        "808",
        Kind::Instrument,
        "teal",
        None,
        0.78,
        0.82,
        1.0,
        "xp",
    ),
    (
        "8",
        "Counter",
        Kind::Instrument,
        "blue",
        None,
        0.52,
        0.40,
        -0.2,
        "",
    ),
    (
        "9",
        "Melody",
        Kind::Audio,
        "violet",
        None,
        0.60,
        0.55,
        -0.4,
        "b",
    ),
    ("10", "Vox", Kind::Audio, "pink", None, 0.62, 0.35, 0.0, "r"),
    ("11", "FX", Kind::Audio, "sky", None, 0.50, 0.15, 0.0, "w"),
    (
        "R1",
        "Reverb",
        Kind::Return,
        "violet",
        None,
        0.50,
        0.30,
        -0.5,
        "",
    ),
    (
        "R2",
        "Delay",
        Kind::Return,
        "blue",
        None,
        0.45,
        0.22,
        0.0,
        "",
    ),
];

fn track_id(index: usize) -> String {
    format!("5f845e90-2f87-4832-89ca-3730{index:08x}")
}

/// The track colours a track the demo does not know is given, in turn.
const PLAIN_COLOURS: [&str; 6] = ["red", "orange", "lime", "teal", "blue", "violet"];

/// Makes the mockup's demo project in a session, through the control API: every track is created and set by a
/// command the session applied. The stand-in control service seeds its session with it too.
pub fn seed(desk: &mut Desk) {
    let master = desk.snapshot().expect("a new session reports its project")["masterTrackId"]
        .as_str()
        .expect("the session names its master track")
        .to_owned();
    for (index, &(_, name, kind, _, _, position, _, _, flags)) in DEMO.iter().enumerate() {
        let id = if kind == Kind::Master {
            master.clone()
        } else {
            track_id(index)
        };
        let made = match kind {
            Kind::Master => None,
            Kind::Bus | Kind::Return => {
                Some(desk.send("bus.create", json!({"trackId": id, "name": name})))
            }
            Kind::Instrument => Some(desk.send(
                "track.create",
                json!({"trackId": id, "name": name, "kind": "instrument"}),
            )),
            Kind::Audio => Some(desk.send(
                "track.create",
                json!({"trackId": id, "name": name, "kind": "audio"}),
            )),
        };
        if let Some(answer) = made {
            assert_eq!(
                answer.status,
                Status::Applied,
                "the session refused to make {name}: {:?}",
                answer.error
            );
        }
        let mut set = json!({"trackId": id, "gainDb": fader_to_db(position)});
        if flags.contains('r') {
            set["arm"] = Value::Bool(true);
        }
        if flags.contains('m') {
            set["muted"] = Value::Bool(true);
        }
        let answer = desk.send("track.set", set);
        assert_eq!(
            answer.status,
            Status::Applied,
            "the session refused to set {name}: {:?}",
            answer.error
        );
    }
}

/// The place in the demo of a track the demo made, by its id. The master is not found this way: its id is the
/// session's.
fn demo_index(id: &str) -> Option<usize> {
    (1..DEMO.len()).find(|&index| track_id(index) == id)
}

fn demo_of(id: &str) -> Option<&'static Demo> {
    demo_index(id).map(|index| &DEMO[index])
}

fn demo_look(&(number, name, kind, colour, group, _, level, separation, flags): &Demo) -> Look {
    Look {
        number: number.to_owned(),
        kind,
        colour,
        group,
        // The mockup gives each pan from the length of the name, so that the knobs differ.
        pan: 0.5 + ((name.len() * 7) % 5) as f32 * 0.07 - 0.14,
        separation,
        level,
        phase: flags.contains('p'),
        swapped: flags.contains('w'),
        effects_held: flags.contains('b'),
    }
}

/// The look of a track the demo does not know: its kind from the session, a number of its own, a colour in turn,
/// the knobs in the middle and a quiet meter.
fn plain_look(project: &Value, id: &str, count: usize) -> Look {
    let kind = match project["tracks"][id]["kind"].as_str() {
        Some("instrument") => Kind::Instrument,
        Some("audio") => Kind::Audio,
        Some("master") => Kind::Master,
        _ => Kind::Bus,
    };
    Look {
        number: format!("N{count}"),
        kind,
        colour: PLAIN_COLOURS[(count - 1) % PLAIN_COLOURS.len()],
        group: None,
        pan: 0.5,
        separation: 0.0,
        level: 0.0,
        phase: false,
        swapped: false,
        effects_held: false,
    }
}

fn ids(project: &Value) -> Option<Vec<String>> {
    project["tracks"]
        .as_object()
        .map(|tracks| tracks.keys().cloned().collect())
}

impl Mixer {
    /// The mockup's demo project, made through the control API in a session of the shell's own, with an engine
    /// that plays nothing. The project is then saved and opened again, so that Undo reaches only what is done
    /// after it, and never the demo's own setup.
    pub fn demo() -> Self {
        let mut desk = Desk::new();
        seed(&mut desk);
        desk.begin_here()
            .expect("the session saves the demo and opens it again");
        Self::attach(desk).expect("the session reports the project it just made")
    }

    /// The mixer of whatever project the desk's session holds: a strip for each of its tracks, in the shell's own
    /// order. A track of the demo gets the demo's look; any other track a plain one.
    pub fn attach(desk: Desk) -> Result<Self, Refusal> {
        let mut mixer = Self {
            desk,
            strips: Vec::new(),
            selected: 0,
            refused: None,
            drags: 0,
            seen: None,
            shape: 0,
            project: Value::Null,
            told: None,
            brush: None,
        };
        let project = mixer.desk.snapshot()?;
        mixer.apply(&project)?;
        mixer.selected = mixer
            .strips
            .iter()
            .position(|strip| demo_of(&strip.id).is_some_and(|demo| demo.8.contains('x')))
            .unwrap_or(0);
        Ok(mixer)
    }

    /// Changes whenever the strips are made anew, after any command or refresh: tracks were made or removed, so a
    /// layout made before is out of date, and a strip's index may now be another track's.
    pub fn shape(&self) -> u64 {
        self.shape
    }

    /// Where a track's strip is now.
    pub fn index_of(&self, id: &str) -> Option<usize> {
        self.strips.iter().position(|strip| strip.id == id)
    }

    /// Whether the session is a control service reached through its socket, not one of the shell's own.
    pub fn linked(&self) -> bool {
        self.desk.linked()
    }

    /// Reads the project again if the session's revision has moved since the mixer last read it: someone else,
    /// such as the `xyn` command line, may have changed it.
    pub fn refresh(&mut self) -> Result<Refresh, Refusal> {
        let project = self.desk.snapshot().inspect_err(|error| {
            self.refused = Some(error.message.clone());
        })?;
        if self.seen == Some(self.desk.revision()) {
            // The transport may move without a new revision: the playhead follows it.
            self.project = project;
            return Ok(Refresh::Same);
        }
        self.apply(&project)
    }

    pub fn strips(&self) -> &[Strip] {
        &self.strips
    }

    pub fn selected(&self) -> usize {
        self.selected
    }

    pub fn select(&mut self, index: usize) {
        if index < self.strips.len() {
            self.selected = index;
        }
    }

    /// What the session said when it last refused a change, until a change is applied.
    pub fn refused(&self) -> Option<&str> {
        self.refused.as_deref()
    }

    /// What the bar over the strips says of the selected strip, as the mockup's bar does.
    pub fn title(&self) -> String {
        let chosen = &self.strips[self.selected];
        format!("Mixer · {} {}", chosen.look.number, chosen.held.name)
    }

    /// The session's answer to the last change, in words for the bar, or what a press on a control the engine
    /// has no call for yet did.
    pub fn status(&self) -> String {
        if let Some(told) = &self.told {
            return told.clone();
        }
        self.refused.as_ref().map_or_else(
            || "The session applied the last change".to_owned(),
            |words| format!("The session refused: {words}"),
        )
    }

    /// Puts a word in the bar until the next change: for a control that has no engine call yet.
    pub fn tell(&mut self, words: impl Into<String>) {
        self.told = Some(words.into());
    }

    /// Whether the last refusal says the engine behind the service stopped answering, which only a restart of the
    /// service mends.
    pub fn engine_stopped(&self) -> bool {
        self.told.is_none()
            && self
                .refused
                .as_deref()
                .is_some_and(|words| words.contains("stopped answering"))
    }

    /// The project as the session last reported it.
    pub fn project(&self) -> &Value {
        &self.project
    }

    /// Begins a drag. Every change made with the number it returns is one step for undo.
    pub fn begin_drag(&mut self) -> u64 {
        self.drags += 1;
        self.drags
    }

    /// Asks the session for a fader position. The strip moves only if the session applies it.
    pub fn set_fader(
        &mut self,
        index: usize,
        position: f32,
        drag: Option<u64>,
    ) -> Result<(), Refusal> {
        self.set_gain_db(index, fader_to_db(position), drag)
    }

    pub fn set_gain_db(
        &mut self,
        index: usize,
        gain_db: f32,
        drag: Option<u64>,
    ) -> Result<(), Refusal> {
        let mut args = json!({"trackId": self.id(index)?, "gainDb": gain_db});
        if let Some(drag) = drag {
            args["gestureId"] = Value::String(format!("shell-drag-{drag}"));
        }
        self.change(args)
    }

    pub fn toggle_arm(&mut self, index: usize) -> Result<(), Refusal> {
        let armed = !self.strips.get(index).is_some_and(|strip| strip.held.armed);
        let args = json!({"trackId": self.id(index)?, "arm": armed});
        self.change(args)
    }

    pub fn toggle_mute(&mut self, index: usize) -> Result<(), Refusal> {
        let muted = !self.strips.get(index).is_some_and(|strip| strip.held.muted);
        let args = json!({"trackId": self.id(index)?, "muted": muted});
        self.change(args)
    }

    /// Makes a new audio track, named after its place, and selects it. Audio, because it is the kind every engine
    /// behind the service takes: Maolan has no instrument tracks yet.
    pub fn add_track(&mut self) -> Result<(), Refusal> {
        let id = new_id();
        let count = self
            .strips
            .iter()
            .filter(|strip| matches!(strip.look.kind, Kind::Instrument | Kind::Audio))
            .count();
        self.act(
            "track.create",
            json!({"trackId": id, "name": format!("Track {}", count + 1), "kind": "audio"}),
        )?;
        if let Some(index) = self.index_of(&id) {
            self.selected = index;
        }
        Ok(())
    }

    pub fn play(&mut self) -> Result<(), Refusal> {
        self.act("transport.play", json!({}))
    }

    pub fn stop(&mut self) -> Result<(), Refusal> {
        self.act("transport.stop", json!({}))
    }

    pub fn seek(&mut self, tick: u64) -> Result<(), Refusal> {
        self.act("transport.seek", json!({"tick": tick}))
    }

    /// Places a pattern on a track at a tick: the brush, the pattern last placed or made, or a new pattern one bar of
    /// the opening meter long, with a hit on each beat, if the project has none yet. The hits are steps (sixteenths):
    /// in a meter of 32nds every step is hit, and the beats between steps are not. A new pattern and its clip go in one transaction,
    /// so a refused clip leaves no pattern behind and Undo takes both back.
    pub fn place(&mut self, index: usize, tick: u64) -> Result<(), Refusal> {
        let track = self.id(index)?.to_owned();
        let patterns = self.project["patterns"].as_object();
        let brush = self
            .brush
            .clone()
            .filter(|id| patterns.is_some_and(|patterns| patterns.contains_key(id)))
            .or_else(|| patterns.and_then(|patterns| patterns.keys().next_back().cloned()));
        let clip = |pattern: &str| json!({"clipId": new_id(), "trackId": track, "patternId": pattern, "startTick": tick});
        if let Some(pattern) = brush {
            let args = clip(&pattern);
            self.brush = Some(pattern);
            return self.act("clip.place", args);
        }
        let pattern = new_id();
        let count = patterns.map_or(0, serde_json::Map::len);
        // One bar of the opening meter, so that the next bar is free for the next press: 16 steps in 4/4, 12 in
        // 3/4 and 6/8. A bar that is not whole steps, or longer than a pattern can be, is cut by the clip's length.
        let meter = &self.project["tempoMap"][0];
        let beats = meter["numerator"].as_u64().map_or(4, |n| n.clamp(1, 32));
        let beat_ticks = meter["denominator"]
            .as_u64()
            .filter(|unit| matches!(unit, 1 | 2 | 4 | 8 | 16 | 32))
            .map_or(u64::from(TICKS_PER_BEAT), |unit| {
                u64::from(TICKS_PER_BEAT) * 4 / unit
            });
        let bar = beats * beat_ticks;
        let step = u64::from(TICKS_PER_BEAT / 4);
        let steps = bar.div_ceil(step).clamp(1, u64::from(MAX_PATTERN_STEPS));
        let hits: Vec<u8> = (0..steps)
            .map(|index| {
                if index * step % beat_ticks == 0 {
                    100
                } else {
                    0
                }
            })
            .collect();
        let mut placed = clip(&pattern);
        if steps * step != bar {
            placed["lengthTicks"] = json!(bar.min(steps * step));
        }
        let edits = [
            (
                "pattern.create",
                json!({"patternId": pattern, "name": format!("Pattern {}", count + 1), "lengthSteps": steps}),
            ),
            (
                "pattern.setSteps",
                json!({"patternId": pattern, "steps": hits}),
            ),
            ("clip.place", placed),
        ];
        self.act_together("shell-place", &edits)?;
        self.brush = Some(pattern);
        Ok(())
    }

    /// Takes back the last step, as the session counts steps.
    pub fn undo(&mut self) -> Result<(), Refusal> {
        self.act("project.undo", json!({}))
    }

    /// What the session holds for each strip, read afresh: name, gain and arm, in the strips' order.
    pub fn reported(&mut self) -> Result<Vec<Held>, Refusal> {
        let project = self.desk.snapshot()?;
        self.strips
            .iter()
            .map(|strip| held(&project, &strip.id))
            .collect()
    }

    fn id(&self, index: usize) -> Result<&str, Refusal> {
        self.strips
            .get(index)
            .map(|strip| strip.id.as_str())
            .ok_or_else(|| Error {
                code: ErrorCode::NotFound,
                message: format!("the mixer has no strip {index}"),
                cycle_path: Vec::new(),
            })
    }

    fn change(&mut self, args: Value) -> Result<(), Refusal> {
        self.act("track.set", args)
    }

    fn act(&mut self, command: &str, args: Value) -> Result<(), Refusal> {
        self.told = None;
        let answer = self.desk.send(command, args);
        self.take(answer)
    }

    /// As [`Mixer::act`], for edits the session applies all together or not at all.
    fn act_together(&mut self, label: &str, edits: &[(&str, Value)]) -> Result<(), Refusal> {
        self.told = None;
        let answer = self.desk.send_together(label, edits);
        self.take(answer)
    }

    /// Takes in the session's answer to a change: the project read again, or the refusal for the bar.
    /// A change the session applied but could not write to its journal comes with a warning, which takes the bar:
    /// the change is live but would be lost if the service stopped before a save.
    fn take(&mut self, answer: Response) -> Result<(), Refusal> {
        let warning = answer
            .result
            .as_ref()
            .and_then(|result| result["journalWarning"].as_str())
            .map(str::to_owned);
        match (answer.status, answer.error) {
            (Status::Applied, _) => {
                self.refused = None;
                // Keeps the session's journal from filling; a failed save is shown like a refusal.
                if let Err(error) = self.desk.keep() {
                    self.refused = Some(error.message.clone());
                    return Err(error);
                }
                self.read()?;
                if let Some(warning) = warning {
                    self.told = Some(format!("Applied, but not kept: {warning}"));
                }
                Ok(())
            }
            (_, Some(error)) => {
                self.refused = Some(error.message.clone());
                Err(error)
            }
            (status, None) => {
                let error = Error {
                    code: ErrorCode::IoError,
                    message: format!("the session answered {status:?} with no reason"),
                    cycle_path: Vec::new(),
                };
                self.refused = Some(error.message.clone());
                Err(error)
            }
        }
    }

    fn read(&mut self) -> Result<(), Refusal> {
        let project = self.desk.snapshot()?;
        self.apply(&project).map(|_| ())
    }

    /// Takes in a project the session reported: the held values if the tracks are the same, all strips if not.
    fn apply(&mut self, project: &Value) -> Result<Refresh, Refusal> {
        let same = ids(project).is_some_and(|ids| {
            ids.len() == self.strips.len()
                && self.strips.iter().all(|strip| ids.contains(&strip.id))
        });
        let refresh = if same {
            for strip in &mut self.strips {
                strip.held = held(project, &strip.id)?;
            }
            Refresh::Values
        } else {
            self.rebuild(project)?;
            Refresh::Tracks
        };
        self.project = project.clone();
        self.seen = Some(self.desk.revision());
        Ok(refresh)
    }

    /// A strip for each track of the project: the master, the demo's tracks in the demo's order, then any other
    /// track in the order of its id, since the control API keeps no order of tracks yet.
    fn rebuild(&mut self, project: &Value) -> Result<(), Refusal> {
        let master = project["masterTrackId"]
            .as_str()
            .unwrap_or_default()
            .to_owned();
        let mut ids = ids(project).ok_or_else(|| Error {
            code: ErrorCode::InvalidArgument,
            message: "the session reported a project with no tracks".to_owned(),
            cycle_path: Vec::new(),
        })?;
        ids.sort_by_key(|id| {
            let place = if *id == master {
                0
            } else {
                demo_index(id).unwrap_or(DEMO.len())
            };
            (place, id.clone())
        });
        let chosen = self.strips.get(self.selected).map(|strip| strip.id.clone());
        let mut plain = 0;
        let mut strips = Vec::with_capacity(ids.len());
        for id in ids {
            let held = held(project, &id)?;
            let look = match demo_of(&id).or(if id == master { Some(&DEMO[0]) } else { None }) {
                Some(demo) => demo_look(demo),
                None => {
                    plain += 1;
                    plain_look(project, &id, plain)
                }
            };
            strips.push(Strip { id, held, look });
        }
        self.strips = strips;
        self.shape += 1;
        self.selected = chosen
            .and_then(|id| self.strips.iter().position(|strip| strip.id == id))
            .unwrap_or(0);
        Ok(())
    }
}

/// A fresh id in the form the control API asks for (a version 4 UUID), from the clock, the process and a count:
/// unique in a session without a random source.
pub fn new_id() -> String {
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::time::{SystemTime, UNIX_EPOCH};
    static COUNT: AtomicU64 = AtomicU64::new(0);
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| since.as_nanos());
    let count = u128::from(COUNT.fetch_add(1, Ordering::Relaxed));
    // Mixed so that ids made close together differ in more than their last digits.
    let mut bits = now ^ (u128::from(std::process::id()) << 64) ^ (count << 96);
    bits = bits.wrapping_mul(0x9E37_79B9_7F4A_7C15_F39C_C060_5CED_C835) ^ count;
    let bits = (bits & !(0xF << 76) | (0x4 << 76)) & !(0x3 << 62) | (0x2 << 62);
    let hex = format!("{bits:032x}");
    format!(
        "{}-{}-{}-{}-{}",
        &hex[0..8],
        &hex[8..12],
        &hex[12..16],
        &hex[16..20],
        &hex[20..32]
    )
}

fn held(project: &Value, id: &str) -> Result<Held, Refusal> {
    let track = &project["tracks"][id];
    match (
        track["name"].as_str(),
        track["gainDb"].as_f64(),
        track["armed"].as_bool(),
    ) {
        (Some(name), Some(gain_db), Some(armed)) => Ok(Held {
            name: name.to_owned(),
            gain_db: gain_db as f32,
            armed,
            muted: track["muted"].as_bool().unwrap_or(false),
        }),
        _ => Err(Error {
            code: ErrorCode::NotFound,
            message: format!("the session reports no track {id}"),
            cycle_path: Vec::new(),
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shown(mixer: &Mixer) -> Vec<Held> {
        mixer
            .strips()
            .iter()
            .map(|strip| strip.held.clone())
            .collect()
    }

    #[test]
    fn the_demo_shows_what_the_session_holds() {
        let mut mixer = Mixer::demo();
        assert_eq!(mixer.strips().len(), 15);
        assert_eq!(shown(&mixer), mixer.reported().unwrap());
        let names: Vec<&str> = mixer
            .strips()
            .iter()
            .map(|strip| strip.held.name.as_str())
            .collect();
        assert_eq!(names[..4], ["Master", "Drums", "Kick", "Clap"]);
        assert_eq!(mixer.strips()[mixer.selected()].held.name, "808");
        assert!(mixer.strips()[11].held.armed, "Vox is armed in the mockup");
        assert_eq!(db_text(mixer.strips()[8].held.gain_db), "+0.7");
        assert_eq!(db_text(mixer.strips()[0].held.gain_db), "0.0");
        assert_eq!(db_text(mixer.strips()[14].held.gain_db), "-7.2");
    }

    #[test]
    fn a_stopped_engine_is_told_apart_from_other_refusals() {
        let mut mixer = Mixer::demo();
        assert!(!mixer.engine_stopped());
        mixer.refused = Some("the track is not armed".to_owned());
        assert!(!mixer.engine_stopped());
        mixer.refused = Some(
            "the Maolan engine stopped answering (engine did not answer in time (stop)); reopen the project to restart it"
                .to_owned(),
        );
        assert!(mixer.engine_stopped());
        // A word of the shell's own takes the bar, and the next change gives it back to the session.
        mixer.tell("Restarting the engine…");
        assert!(!mixer.engine_stopped());
        assert_eq!(mixer.status(), "Restarting the engine…");
        mixer.toggle_mute(2).unwrap();
        assert_eq!(mixer.status(), "The session applied the last change");
    }

    fn patterns_and_clips(mixer: &Mixer) -> (usize, usize) {
        let count = |key: &str| {
            mixer.project()[key]
                .as_object()
                .map_or(0, serde_json::Map::len)
        };
        (count("patterns"), count("clips"))
    }

    #[test]
    fn a_new_pattern_and_its_clip_are_one_step_and_a_refused_clip_leaves_nothing() {
        let mut mixer = Mixer::demo();
        let kick = 2;
        assert_eq!(patterns_and_clips(&mixer), (0, 0));
        // Past the end of the timeline: the clip is refused, and the pattern made for it with it.
        assert!(mixer.place(kick, u64::MAX).is_err());
        assert_eq!(patterns_and_clips(&mixer), (0, 0));
        assert_eq!(mixer.brush, None);
        mixer.place(kick, 3840).unwrap();
        assert_eq!(patterns_and_clips(&mixer), (1, 1));
        mixer.undo().unwrap();
        assert_eq!(
            patterns_and_clips(&mixer),
            (0, 0),
            "one undo takes both back"
        );
    }

    #[test]
    fn a_change_applied_but_not_journalled_says_so() {
        let mut mixer = Mixer::demo();
        let answer = Response {
            request_id: "r".into(),
            status: Status::Applied,
            revision: 0,
            result: Some(
                json!({"journalWarning": "edit applied but journal sync failed; save to keep the edit: disk full"}),
            ),
            error: None,
        };
        mixer.take(answer).unwrap();
        assert_eq!(
            mixer.status(),
            "Applied, but not kept: edit applied but journal sync failed; save to keep the edit: disk full"
        );
        mixer.toggle_mute(2).unwrap();
        assert_eq!(mixer.status(), "The session applied the last change");
    }

    #[test]
    fn a_new_track_is_an_audio_track() {
        let mut mixer = Mixer::demo();
        mixer.add_track().unwrap();
        let id = &mixer.strips()[mixer.selected()].id;
        assert_eq!(mixer.project()["tracks"][id]["kind"], "audio");
        assert_eq!(mixer.strips()[mixer.selected()].held.name, "Track 12");
    }

    #[test]
    fn a_press_in_three_four_places_the_clip_where_the_bar_is_drawn() {
        use crate::playlist::{Arrangement, BAR_WIDTH, HEAD, ROW, RULER, Spot, View};
        let mut mixer = Mixer::demo();
        mixer
            .act(
                "tempoMap.set",
                json!({"points": [{"tick": 0, "microsPerQuarter": 500_000, "numerator": 3, "denominator": 4}]}),
            )
            .unwrap();
        let arrangement = Arrangement::of(&mixer);
        assert_eq!(arrangement.bar_ticks(), 2880.0);
        let view = View {
            width: 1200.0,
            height: 600.0,
            ..View::default()
        };
        let y = RULER + ROW / 2.0;
        let Some(Spot::Place(strip, tick)) =
            arrangement.spot(&mixer, view, HEAD + 1.5 * BAR_WIDTH, y)
        else {
            panic!("an empty part of the first row");
        };
        assert_eq!(tick, 2880);
        mixer.place(strip, tick).unwrap();
        let clips = mixer.project()["clips"].as_object().unwrap();
        let starts: Vec<_> = clips
            .values()
            .map(|clip| clip["startTick"].clone())
            .collect();
        assert_eq!(starts, [json!(2880)]);
        assert_eq!(Arrangement::of(&mixer).blocks[0].start, 2880);
        // The starter beat is one bar of 3/4, three hits in twelve steps, so the bars beside it stay free.
        let pattern = mixer.project()["patterns"]
            .as_object()
            .unwrap()
            .values()
            .next()
            .unwrap()
            .clone();
        let hits: Vec<u64> = pattern["steps"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_u64().unwrap())
            .collect();
        assert_eq!(hits, [100, 0, 0, 0, 100, 0, 0, 0, 100, 0, 0, 0]);
        mixer.place(strip, 0).unwrap();
        mixer.place(strip, 2 * 2880).unwrap();
        assert_eq!(mixer.project()["clips"].as_object().unwrap().len(), 3);
    }

    #[test]
    fn new_ids_are_version_4_uuids_and_differ() {
        let (one, two) = (new_id(), new_id());
        assert_ne!(one, two);
        for id in [one, two] {
            let parts: Vec<&str> = id.split('-').collect();
            let lengths: Vec<usize> = parts.iter().map(|part| part.len()).collect();
            assert_eq!(lengths, [8, 4, 4, 4, 12], "{id}");
            assert!(parts[2].starts_with('4'), "{id}");
            assert!(
                matches!(parts[3].as_bytes()[0], b'8' | b'9' | b'a' | b'b'),
                "{id}"
            );
        }
    }

    #[test]
    fn a_change_the_session_applies_is_shown_and_is_what_the_session_holds() {
        let mut mixer = Mixer::demo();
        mixer.set_gain_db(2, -3.5, None).unwrap();
        mixer.toggle_arm(2).unwrap();
        assert_eq!(
            mixer.strips()[2].held,
            Held {
                name: "Kick".to_owned(),
                gain_db: -3.5,
                armed: true,
                muted: false
            }
        );
        assert_eq!(shown(&mixer), mixer.reported().unwrap());
        assert_eq!(mixer.refused(), None);
    }

    #[test]
    fn a_change_the_session_refuses_is_not_shown() {
        let mut mixer = Mixer::demo();
        let before = shown(&mixer);
        let refusal = mixer.set_gain_db(2, 30.0, None).unwrap_err();
        assert_eq!(refusal.code, ErrorCode::InvalidArgument);
        assert_eq!(shown(&mixer), before);
        assert_eq!(before, mixer.reported().unwrap());
        assert_eq!(mixer.refused(), Some("gain 30 dB is outside -144..=24 dB"));
        let refusal = mixer.set_gain_db(2, f32::NAN, None).unwrap_err();
        assert_eq!(refusal.code, ErrorCode::InvalidArgument);
        assert_eq!(
            mixer.set_gain_db(99, 0.0, None).unwrap_err().code,
            ErrorCode::NotFound
        );
        assert_eq!(before, mixer.reported().unwrap());
        mixer.set_gain_db(2, -1.0, None).unwrap();
        assert_eq!(
            mixer.refused(),
            None,
            "an applied change clears the refusal"
        );
    }

    #[test]
    fn a_drag_is_one_step_for_undo() {
        let mut mixer = Mixer::demo();
        mixer.set_gain_db(3, -2.0, None).unwrap();
        mixer.set_gain_db(3, -9.0, None).unwrap();
        let drag = mixer.begin_drag();
        for step in 0..20 {
            mixer
                .set_fader(3, 0.4 + step as f32 * 0.01, Some(drag))
                .unwrap();
        }
        assert_eq!(db_text(mixer.strips()[3].held.gain_db), "-3.8");
        mixer.undo().unwrap();
        assert_eq!(
            mixer.strips()[3].held.gain_db,
            -9.0,
            "one undo takes the whole drag back"
        );
        mixer.undo().unwrap();
        assert_eq!(
            mixer.strips()[3].held.gain_db,
            -2.0,
            "and the next one the change before it"
        );
        assert_eq!(shown(&mixer), mixer.reported().unwrap());
    }

    #[test]
    fn undo_at_the_start_leaves_the_demo_as_it_is() {
        let mut mixer = Mixer::demo();
        let before = shown(&mixer);
        assert!(
            mixer.undo().is_err(),
            "there is nothing of the user's to take back"
        );
        assert!(mixer.refused().is_some(), "and the bar says why");
        assert_eq!(shown(&mixer), before);
        assert_eq!(
            mixer.reported().unwrap(),
            before,
            "every strip is still in the session"
        );
    }

    #[test]
    fn undo_cannot_reach_past_the_users_first_change() {
        let mut mixer = Mixer::demo();
        let before = shown(&mixer);
        mixer.set_gain_db(14, -2.0, None).unwrap();
        mixer.undo().unwrap();
        assert_eq!(shown(&mixer), before);
        assert!(
            mixer.undo().is_err(),
            "the demo's setup is not the user's to undo"
        );
        assert!(mixer.undo().is_err());
        assert_eq!(mixer.reported().unwrap(), before);
        mixer.set_gain_db(14, -4.0, None).unwrap();
        assert_eq!(
            mixer.reported().unwrap()[14].gain_db,
            -4.0,
            "the last strip's fader still works"
        );
    }

    #[test]
    fn a_long_session_of_drags_does_not_fill_the_journal() {
        // The session refuses edits once its journal holds 4,096 records; the mixer saves after each change.
        let mut mixer = Mixer::demo();
        for round in 0..42 {
            let drag = mixer.begin_drag();
            for step in 0..100 {
                let position = 0.2 + ((round + step) % 50) as f32 * 0.01;
                mixer.set_fader(round % 15, position, Some(drag)).unwrap();
            }
        }
        assert_eq!(shown(&mixer), mixer.reported().unwrap());
    }

    #[test]
    fn the_fader_law_is_the_mockups() {
        assert_eq!(fader_to_db(0.75), 0.0);
        assert_eq!(fader_to_db(1.0), 6.0);
        assert_eq!(fader_to_db(0.0), -18.0);
        assert!((db_to_fader(fader_to_db(0.62)) - 0.62).abs() < 1e-6);
        assert_eq!(db_text(fader_to_db(0.78)), "+0.7");
        assert_eq!(db_text(fader_to_db(0.50)), "-6.0");
        assert_eq!(db_text(-0.04), "0.0");
    }
}
