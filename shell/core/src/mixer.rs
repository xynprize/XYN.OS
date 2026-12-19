//! The mixer as the shell shows it: the session's tracks in the shell's own order, and the few things the shell
//! can change through the control API today.
//!
//! What a strip shows comes from two places. [`Held`] is what the session reports (name, gain, arm, mute, the
//! plug-ins, the sends and where the track plays into) and is shown only once the session has answered `applied`.
//! [`Look`] is what the design draws and the control API cannot hold yet (number, colour, pan, meters and the rest
//! of `docs/design/08-tracks.md`, "What the engine cannot hold yet"). For a real project the look holds no made-up
//! values: the number is the track's place among its kind, the colour is given in turn, the knobs rest in the
//! middle and the meters are empty, since the engine reports no levels yet. Only `--demo` draws the mockup's look.

use serde_json::{Value, json};
use xyn_protocol::{
    Error, ErrorCode, MAX_PATTERN_STEPS, MAX_TRANSACTION_COMMANDS, Response, Status, TICKS_PER_BEAT,
};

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
    /// The track's plug-ins, in the order they play.
    pub inserts: Vec<Insert>,
    /// The sends out of the track, by the bus they go to.
    pub sends: Vec<Send>,
    /// The track it plays into: a route's destination, or the master when it has no route (the session's own rule,
    /// `xyn-control` `mixer_latency`). `None` for the master itself.
    pub output: Option<String>,
}

/// One plug-in on a track, as the session reports it.
#[derive(Debug, Clone, PartialEq)]
pub struct Insert {
    pub instance: String,
    /// The plug-in's name as far as the project says: the last part of its id.
    pub name: String,
    pub bypassed: bool,
}

/// One send, as the session reports it.
#[derive(Debug, Clone, PartialEq)]
pub struct Send {
    pub id: String,
    /// The bus it goes to, by track id.
    pub target: String,
    pub post: bool,
    pub gain_db: f32,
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
    /// Play mode switches made from here (`Mixer::switches`).
    switches: u64,
    /// Whether this is the mockup's demo project (`--demo`), the only case where the look is the mockup's.
    demo: bool,
    /// Whether anything was asked of the session yet, so that the bar says nothing before the first change.
    acted: bool,
    /// Every track's mute from before the last solo, by id, to put back when it ends. Kept after an unsolo, so
    /// that an Undo that brings the solo back can still end it.
    soloed: Option<Vec<(String, bool)>>,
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
    seed_with(desk, true);
}

/// The demo, with or without its patterns and clips.
pub fn seed_with(desk: &mut Desk, clips: bool) {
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
    // The mockup's routing, plug-ins and sends, made in the session too, so that the demo also shows only what
    // the session holds. The tracks of the Drums folder play into the Drums bus.
    let id_of = |number: &str| {
        DEMO.iter()
            .position(|demo| demo.0 == number)
            .map(|index| {
                if index == 0 {
                    master.clone()
                } else {
                    track_id(index)
                }
            })
            .expect("the demo has the track")
    };
    let mut made = |command: &str, args: Value| {
        let answer = desk.send(command, args);
        assert_eq!(
            answer.status,
            Status::Applied,
            "the session refused {command}: {:?}",
            answer.error
        );
    };
    for (index, demo) in DEMO.iter().enumerate() {
        if demo.4.is_some() && demo.2 != Kind::Bus {
            for channel in 0..2 {
                made(
                    "route.connect",
                    json!({
                        "routeId": new_id(),
                        "source": {"kind": "track", "trackId": track_id(index), "channel": channel},
                        "destination": {"kind": "track", "trackId": id_of("B1"), "channel": channel},
                    }),
                );
            }
        }
    }
    for &(number, plugins) in DEMO_INSERTS {
        for &plugin in plugins {
            let (plugin, bypassed) = match plugin.strip_prefix('-') {
                Some(plugin) => (plugin, true),
                None => (plugin, false),
            };
            let instance = new_id();
            made(
                "fx.add",
                json!({"trackId": id_of(number), "instanceId": instance, "pluginId": format!("xyn-demo:{plugin}")}),
            );
            if bypassed {
                made(
                    "fx.bypass",
                    json!({"trackId": id_of(number), "instanceId": instance, "bypass": true}),
                );
            }
        }
    }
    for &(number, target, gain_db) in DEMO_SENDS {
        made(
            "send.add",
            json!({"sendId": new_id(), "sourceTrackId": id_of(number), "targetBusId": id_of(target), "tap": "postFader", "gainDb": gain_db}),
        );
    }
    // The mockup's song parts and its loop over the hook, in bars of four beats.
    let bar = 4 * TICKS_PER_BEAT;
    // Its patterns, as steps or notes of one bar, and where the playlist plays them: track, first bar, bars.
    let step = |pattern: &str| -> Vec<u8> {
        pattern
            .chars()
            .map(|c| match c {
                'x' => 110,
                'o' => 60,
                _ => 0,
            })
            .collect::<Vec<u8>>()
            .repeat(4)
    };
    // Each pattern is four bars of its one, so that a clip of up to four bars plays it whole.
    for (name, steps, notes, places) in DEMO_PATTERNS.iter().filter(|_| clips) {
        let pattern = new_id();
        made(
            "pattern.create",
            json!({"patternId": pattern, "name": name, "lengthSteps": 64}),
        );
        if !steps.is_empty() {
            made(
                "pattern.setSteps",
                json!({"patternId": pattern, "steps": step(steps)}),
            );
        }
        if !notes.is_empty() {
            let notes: Vec<Value> = (0..4u32)
                .flat_map(|lap| notes.iter().enumerate().map(move |(index, &pitch)| (lap * 16 + index as u32, pitch)))
                .filter(|&(_, pitch)| pitch > 0)
                .map(|(index, pitch)| {
                    json!({"startTick": index * TICKS_PER_BEAT / 4, "lengthTicks": TICKS_PER_BEAT / 4 - 12, "pitch": pitch, "velocity": 100})
                })
                .collect();
            made(
                "pattern.setNotes",
                json!({"patternId": pattern, "notes": notes}),
            );
        }
        for &(number, first, bars) in *places {
            made(
                "clip.place",
                json!({"clipId": new_id(), "trackId": id_of(number), "patternId": pattern, "startTick": first * bar, "lengthTicks": bars * bar}),
            );
        }
    }
    for (at, name) in [(0, "Intro"), (4, "Hook"), (12, "Verse")] {
        made(
            "marker.add",
            json!({"markerId": new_id(), "tick": at * bar, "name": name}),
        );
    }
    made(
        "loop.set",
        json!({"startTick": 4 * bar, "endTick": 12 * bar, "enabled": true}),
    );
}

/// The mockup's plug-ins (`design/preview/preview.js`), by track number; a leading `-` is a bypassed one.
const DEMO_INSERTS: &[(&str, &[&str])] = &[
    ("M", &["Glue", "Limiter"]),
    ("B1", &["Compressor"]),
    ("1", &["EQ"]),
    ("3", &["-EQ"]),
    ("7", &["Saturator", "EQ", "Compressor", "Limiter"]),
    ("8", &["Chorus"]),
    ("9", &["EQ", "Tape"]),
    ("10", &["De-esser", "Compressor", "EQ"]),
    ("R1", &["Plate reverb"]),
    ("R2", &["Tape delay"]),
];

/// The mockup's sends: from, to, level in dB.
/// The mockup's patterns (`CLIPS` in design/preview/layout.html): name, steps (x hit, o soft), notes as pitches
/// on eighths, and the clips that play it as track number, first bar and length in bars.
type DemoPattern = (
    &'static str,
    &'static str,
    &'static [u8],
    &'static [(&'static str, u32, u32)],
);
const DEMO_PATTERNS: &[DemoPattern] = &[
    (
        "Pattern 1 · Drums",
        "x...x...x...x...",
        &[],
        &[("1", 4, 4), ("1", 8, 3), ("1", 12, 4), ("1", 16, 3)],
    ),
    (
        "Clap part",
        "....x.......x...",
        &[],
        &[("2", 4, 4), ("2", 8, 3), ("2", 12, 4), ("2", 16, 3)],
    ),
    (
        "Open hat part",
        "..x...x...x...x.",
        &[],
        &[("4", 4, 4), ("4", 8, 3), ("4", 12, 4), ("4", 16, 3)],
    ),
    (
        "Snare part",
        "........x.......",
        &[],
        &[("5", 4, 4), ("5", 8, 3), ("5", 12, 4), ("5", 16, 3)],
    ),
    (
        "Pattern 2 · Drums fill",
        "x..x..x...x.x...",
        &[],
        &[("1", 11, 1), ("5", 11, 1)],
    ),
    (
        "Hats A",
        "x.x.x.x.x.x.x.x.",
        &[],
        &[("3", 4, 2), ("3", 8, 2), ("3", 12, 2), ("3", 16, 2)],
    ),
    (
        "Hats roll",
        "xoxoxxxoxoxoxxxx",
        &[],
        &[("3", 6, 2), ("3", 10, 2), ("3", 14, 2)],
    ),
    (
        "Perc",
        "..o...x...o..x..",
        &[],
        &[("6", 8, 4), ("6", 16, 3)],
    ),
    (
        "808 main",
        "",
        &[36, 36, 0, 36, 39, 0, 36, 34, 36, 36, 0, 41, 39, 0, 36, 34],
        &[("7", 4, 4), ("7", 12, 4), ("7", 16, 3)],
    ),
    (
        "808 bounce",
        "",
        &[36, 0, 36, 43, 0, 36, 41, 0, 39, 36, 0, 34, 36, 0, 43, 41],
        &[("7", 8, 4)],
    ),
    (
        "Counter melody",
        "",
        &[72, 75, 77, 0, 79, 77, 75, 0, 72, 70, 72, 0, 75, 77, 0, 0],
        &[("8", 8, 4), ("8", 16, 3)],
    ),
];

const DEMO_SENDS: &[(&str, &str, f32)] = &[
    ("8", "R1", -12.0),
    ("8", "R2", -18.0),
    ("9", "R1", -9.0),
    ("10", "R1", -10.0),
    ("10", "R2", -14.0),
];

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

fn no_pattern() -> Refusal {
    Error {
        code: ErrorCode::NotFound,
        message: "No patterns yet: press an empty bar in a row to make one".to_owned(),
        cycle_path: Vec::new(),
    }
}

fn kind_of(project: &Value, id: &str) -> Kind {
    match project["tracks"][id]["kind"].as_str() {
        Some("instrument") => Kind::Instrument,
        Some("audio") => Kind::Audio,
        Some("master") => Kind::Master,
        _ => Kind::Bus,
    }
}

/// The look of a track of a real project: its kind from the session, a number as the mockup writes it (`M` for the
/// master, `B1`.. for buses, `1`.. for the rest, counted in the mixer's order), a colour in turn, the knobs in the
/// middle and an empty meter: nothing the session did not say.
fn plain_look(kind: Kind, count: usize) -> Look {
    let (number, colour) = match kind {
        Kind::Master => ("M".to_owned(), "amber"),
        Kind::Bus | Kind::Return => (
            format!("B{count}"),
            PLAIN_COLOURS[(count + 3) % PLAIN_COLOURS.len()],
        ),
        Kind::Instrument | Kind::Audio => (
            count.to_string(),
            PLAIN_COLOURS[(count - 1) % PLAIN_COLOURS.len()],
        ),
    };
    Look {
        number,
        kind,
        colour,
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
        Self::demo_with(true)
    }

    /// The demo's tracks, routing and plug-ins without its patterns and clips: an empty timeline.
    pub fn demo_without_clips() -> Self {
        Self::demo_with(false)
    }

    fn demo_with(clips: bool) -> Self {
        let mut desk = Desk::new();
        seed_with(&mut desk, clips);
        desk.begin_here()
            .expect("the session saves the demo and opens it again");
        let mut mixer = Self::attach(desk).expect("the session reports the project it just made");
        mixer.demo = true;
        let project = mixer.project.clone();
        mixer
            .rebuild(&project)
            .expect("the session reports the project it just made");
        mixer.selected = mixer
            .strips
            .iter()
            .position(|strip| demo_of(&strip.id).is_some_and(|demo| demo.8.contains('x')))
            .unwrap_or(0);
        mixer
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
            switches: 0,
            demo: false,
            acted: false,
            soloed: None,
        };
        let project = mixer.desk.snapshot()?;
        mixer.apply(&project)?;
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
        format!("{} {}", chosen.look.number, chosen.held.name)
    }

    /// Whether this is the mockup's demo project, whose look is made up.
    pub fn is_demo(&self) -> bool {
        self.demo
    }

    /// A strip by its track id.
    pub fn strip_of(&self, id: &str) -> Option<&Strip> {
        self.strips.iter().find(|strip| strip.id == id)
    }

    /// The session's answer to the last change, in words for the bar, or what a press on a control the engine
    /// has no call for yet did.
    pub fn status(&self) -> String {
        if let Some(told) = &self.told {
            return told.clone();
        }
        if !self.acted && self.refused.is_none() {
            return String::new();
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
        // A light changed by hand makes the lights the person's own again: a solo no longer remembers them.
        self.soloed = None;
        let muted = !self.strips.get(index).is_some_and(|strip| strip.held.muted);
        let args = json!({"trackId": self.id(index)?, "muted": muted});
        self.change(args)
    }

    /// Solos a track as FL Studio's right-click on a mute light does, with the mutes the session holds (it has no
    /// solo of its own): every other track is muted and this one heard. Solo it again and every track's light goes
    /// back to what it was before the solo; solo another and the solo moves to it. A mute pressed by hand forgets
    /// the solo. A solo is on while, of the
    /// tracks it knew, exactly one is heard: a track made since is left as it is, and an Undo that brings the
    /// solo's lights back brings the solo back. The busses, returns and master are left as they are. One step for
    /// undo, or one for every 32 tracks changed (the most a transaction holds).
    pub fn solo(&mut self, index: usize) -> Result<(), Refusal> {
        let tracks: Vec<(String, bool)> = self
            .strips
            .iter()
            .filter(|strip| matches!(strip.look.kind, Kind::Instrument | Kind::Audio))
            .map(|strip| (strip.id.clone(), strip.held.muted))
            .collect();
        let id = self.id(index)?.to_owned();
        if !self
            .strips
            .get(index)
            .is_some_and(|strip| matches!(strip.look.kind, Kind::Instrument | Kind::Audio))
        {
            return Err(Refusal {
                code: ErrorCode::InvalidArgument,
                message: "Only a track can be soloed".to_owned(),
                cycle_path: Vec::new(),
            });
        }
        let before = self.soloed.take().unwrap_or_default();
        let known = |track: &String| before.iter().any(|(old, _)| old == track);
        let mut heard = tracks
            .iter()
            .filter(|(track, muted)| known(track) && !muted)
            .map(|(track, _)| track.clone());
        let soloing = match (heard.next(), heard.next()) {
            (Some(one), None) => Some(one),
            _ => None,
        };
        let (wanted, before, label): (Vec<(String, bool)>, _, _) = match soloing {
            Some(heard) if heard == id => {
                let wanted = tracks
                    .iter()
                    .map(|(track, muted)| {
                        let was = before.iter().find(|(old, _)| old == track);
                        (track.clone(), was.map_or(*muted, |(_, was)| *was))
                    })
                    .collect();
                (wanted, before, "Unsolo")
            }
            soloing => {
                // A solo that moves keeps the lights from before the first; tracks made since join as they are.
                let mut before = if soloing.is_some() {
                    before
                } else {
                    Vec::new()
                };
                for (track, muted) in &tracks {
                    if !before.iter().any(|(old, _)| old == track) {
                        before.push((track.clone(), *muted));
                    }
                }
                let wanted = tracks
                    .iter()
                    .map(|(track, _)| (track.clone(), *track != id))
                    .collect();
                (wanted, before, "Solo")
            }
        };
        let edits: Vec<(&str, Value)> = tracks
            .iter()
            .zip(&wanted)
            .filter(|((_, muted), (_, want))| muted != want)
            .map(|(_, (track, want))| ("track.set", json!({"trackId": track, "muted": want})))
            .collect();
        for part in edits.chunks(MAX_TRANSACTION_COMMANDS) {
            self.act_together(label, part)?;
        }
        self.soloed = Some(before);
        Ok(())
    }

    /// Sets a fader back to 0 dB, as FL Studio's reset does.
    pub fn reset_fader(&mut self, index: usize) -> Result<(), Refusal> {
        self.set_gain_db(index, 0.0, None)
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

    /// Starts recording on the armed tracks, in song mode only (see [`Mixer::play_pattern`]).
    pub fn record(&mut self) -> Result<(), Refusal> {
        if self.play_mode().is_some() {
            return Err(Error {
                code: ErrorCode::InvalidArgument,
                message: "Recording works in song mode: press SONG first".to_owned(),
                cycle_path: Vec::new(),
            });
        }
        self.act("transport.record", json!({}))
    }

    pub fn stop(&mut self) -> Result<(), Refusal> {
        self.act("transport.stop", json!({}))
    }

    pub fn seek(&mut self, tick: u64) -> Result<(), Refusal> {
        self.act("transport.seek", json!({"tick": tick}))
    }

    /// The picker's pattern: in pattern mode the one the session loops, else the one last placed, made or picked,
    /// else the session's last by id.
    pub fn brush(&self) -> Option<String> {
        let patterns = self.project["patterns"].as_object();
        self.play_mode()
            .map(|(pattern, _)| pattern)
            .or_else(|| self.brush.clone())
            .filter(|id| patterns.is_some_and(|patterns| patterns.contains_key(id)))
            .or_else(|| patterns.and_then(|patterns| patterns.keys().next_back().cloned()))
    }

    /// The patterns in the order the picker steps through them: as the playlist first plays them (bar, then row),
    /// then by name, then by id.
    pub fn pattern_order(&self) -> Vec<String> {
        let project = &self.project;
        let first_play = |id: &str| {
            project["clips"]
                .as_object()
                .into_iter()
                .flatten()
                .filter(|(_, clip)| clip["patternId"].as_str() == Some(id))
                .filter_map(|(_, clip)| {
                    let row = clip["trackId"]
                        .as_str()
                        .and_then(|track| self.index_of(track))?;
                    Some((clip["startTick"].as_u64()?, row))
                })
                .min()
                .unwrap_or((u64::MAX, usize::MAX))
        };
        let mut patterns: Vec<((u64, usize), &str, &str)> = project["patterns"]
            .as_object()
            .into_iter()
            .flatten()
            .map(|(id, pattern)| {
                (
                    first_play(id),
                    pattern["name"].as_str().unwrap_or(id),
                    id.as_str(),
                )
            })
            .collect();
        patterns.sort();
        patterns
            .into_iter()
            .map(|(_, _, id)| id.to_owned())
            .collect()
    }

    /// Steps the picker's pattern by `step` in [`Mixer::pattern_order`], stopping at either end, as FL Studio's
    /// picker does. In pattern mode the transport follows it, as FL Studio's does.
    pub fn step_brush(&mut self, step: i32) -> Result<(), Refusal> {
        let order = self.pattern_order();
        let Some(now) = self.brush() else {
            return Err(no_pattern());
        };
        let at = order.iter().position(|id| *id == now).unwrap_or(0) as i64;
        let next = (at + i64::from(step)).clamp(0, order.len() as i64 - 1) as usize;
        let next = order[next].clone();
        if next == now {
            return Ok(());
        }
        if self.play_mode().is_some() {
            return self.loop_pattern(next);
        }
        self.brush = Some(next);
        Ok(())
    }

    /// What the transport plays: `None` for the song (the playlist), or the pattern and the instrument track it
    /// loops on, as the session reports `playMode`.
    pub fn play_mode(&self) -> Option<(String, String)> {
        let mode = &self.project["playMode"];
        (mode["mode"].as_str() == Some("pattern")).then(|| {
            (
                mode["patternId"].as_str().unwrap_or_default().to_owned(),
                mode["trackId"].as_str().unwrap_or_default().to_owned(),
            )
        })
    }

    /// The instrument track a pattern plays on in pattern mode: the one whose earliest clip places it, else the
    /// selected track, else the first instrument track.
    pub fn pattern_track(&self, pattern: &str) -> Option<String> {
        let instrument = |id: &str| {
            self.strip_of(id)
                .is_some_and(|strip| strip.look.kind == Kind::Instrument)
        };
        let placed = self.project["clips"]
            .as_object()
            .into_iter()
            .flatten()
            .filter(|(_, clip)| clip["patternId"].as_str() == Some(pattern))
            .filter_map(|(_, clip)| {
                let track = clip["trackId"].as_str()?;
                instrument(track).then(|| {
                    (
                        clip["startTick"].as_u64().unwrap_or(0),
                        self.index_of(track),
                        track,
                    )
                })
            })
            .min()
            .map(|(_, _, track)| track.to_owned());
        placed
            .or_else(|| {
                self.strips
                    .get(self.selected)
                    .filter(|strip| strip.look.kind == Kind::Instrument)
                    .map(|strip| strip.id.clone())
            })
            .or_else(|| {
                self.strips
                    .iter()
                    .find(|strip| strip.look.kind == Kind::Instrument)
                    .map(|strip| strip.id.clone())
            })
    }

    /// FL Studio's PAT: loops the picker's pattern on its instrument track ([`Mixer::pattern_track`]).
    pub fn play_pattern(&mut self) -> Result<(), Refusal> {
        let pattern = self.brush().ok_or_else(no_pattern)?;
        self.loop_pattern(pattern)
    }

    /// Loops a pattern on its track. The picker takes it only once the session has.
    fn loop_pattern(&mut self, pattern: String) -> Result<(), Refusal> {
        // Maolan writes a take at each pass of a loop and hands only the last to the session, so a recording and
        // pattern mode are kept apart until loop takes come through whole.
        if self.project["transport"]["mode"].as_str() == Some("recording") {
            return Err(Error {
                code: ErrorCode::InvalidArgument,
                message: "Stop recording before switching to pattern mode".to_owned(),
                cycle_path: Vec::new(),
            });
        }
        let track = self.pattern_track(&pattern).ok_or_else(|| Error {
            code: ErrorCode::NotFound,
            message: "Pattern mode plays on an instrument track, and the project has none"
                .to_owned(),
            cycle_path: Vec::new(),
        })?;
        self.act(
            "transport.setPlayMode",
            json!({"mode": "pattern", "patternId": pattern, "trackId": track}),
        )?;
        self.brush = Some(pattern);
        self.switches += 1;
        Ok(())
    }

    /// FL Studio's SONG: plays the playlist.
    pub fn play_song(&mut self) -> Result<(), Refusal> {
        self.act("transport.setPlayMode", json!({"mode": "song"}))?;
        self.switches += 1;
        Ok(())
    }

    /// How many times the play mode was switched from here. Each switch moves the playhead to 0, even when the
    /// transport the session reports reads the same as before.
    pub fn switches(&self) -> u64 {
        self.switches
    }

    /// Places a pattern on a track at a tick: the brush, the pattern last placed or made, or a new empty pattern one
    /// bar of the opening meter long if the project has none yet. The shell writes no steps of its own into it: what
    /// plays is what the user puts in it. A new pattern and its clip go in one transaction, so a refused clip leaves
    /// no pattern behind and Undo takes both back.
    pub fn place(&mut self, index: usize, tick: u64) -> Result<(), Refusal> {
        let track = self.id(index)?.to_owned();
        let patterns = self.project["patterns"].as_object();
        let brush = self.brush();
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
        let mut placed = clip(&pattern);
        if steps * step != bar {
            placed["lengthTicks"] = json!(bar.min(steps * step));
        }
        let edits = [
            (
                "pattern.create",
                json!({"patternId": pattern, "name": format!("Pattern {}", count + 1), "lengthSteps": steps}),
            ),
            ("clip.place", placed),
        ];
        self.act_together("shell-place", &edits)?;
        self.brush = Some(pattern);
        Ok(())
    }

    /// Sends one edit of the channel rack or the piano roll (a pattern or note command). Like every change, it shows
    /// only once the session has applied it, and a refusal goes to the bar.
    pub fn edit(&mut self, command: &str, args: Value) -> Result<(), Refusal> {
        self.act(command, args)
    }

    /// As [`Mixer::edit`], for edits the session applies all together, as one step for undo, or not at all.
    pub fn edit_together(&mut self, label: &str, edits: &[(&str, Value)]) -> Result<(), Refusal> {
        self.act_together(label, edits)
    }

    /// As [`Mixer::edit`], for an edit that replaces a whole list (a pattern's steps) as the mixer last read it:
    /// the session applies it only if nothing has changed since. If something has, the project is read again,
    /// so that the next press works on what the session holds, and the refusal says so.
    pub fn replace(&mut self, command: &str, args: Value) -> Result<(), Refusal> {
        self.told = None;
        let answer = match self.seen {
            Some(seen) => self.desk.send_expecting(command, args, seen),
            None => self.desk.send(command, args),
        };
        self.take_fresh(answer)
    }

    /// As [`Mixer::replace`], for edits the session applies all together or not at all.
    pub fn replace_together(
        &mut self,
        label: &str,
        edits: &[(&str, Value)],
    ) -> Result<(), Refusal> {
        self.told = None;
        let answer = match self.seen {
            Some(seen) => self.desk.send_together_expecting(label, edits, seen),
            None => self.desk.send_together(label, edits),
        };
        self.take_fresh(answer)
    }

    fn take_fresh(&mut self, answer: Response) -> Result<(), Refusal> {
        let stale = answer
            .error
            .as_ref()
            .is_some_and(|error| error.code == ErrorCode::RevisionConflict);
        let taken = self.take(answer);
        if stale {
            self.read()?;
            self.refused = Some(
                "The project changed elsewhere first; it is shown afresh, so press again"
                    .to_owned(),
            );
        }
        taken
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
        self.acted = true;
        let answer = self.desk.send(command, args);
        self.take(answer)
    }

    /// As [`Mixer::act`], for edits the session applies all together or not at all.
    fn act_together(&mut self, label: &str, edits: &[(&str, Value)]) -> Result<(), Refusal> {
        self.told = None;
        self.acted = true;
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
        // A recording that stopped with takes the session could not place (`transport.stop`).
        let takes: Vec<(String, String)> = answer
            .result
            .as_ref()
            .and_then(|result| result["takeWarnings"].as_array())
            .into_iter()
            .flatten()
            .map(|take| {
                let field = |name: &str| take[name].as_str().unwrap_or_default().to_owned();
                (field("trackId"), field("reason"))
            })
            .collect();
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
                } else if !takes.is_empty() {
                    let lost: Vec<String> = takes
                        .iter()
                        .map(|(track, reason)| {
                            let name = self
                                .strip_of(track)
                                .map_or(track.as_str(), |strip| strip.held.name.as_str());
                            format!("{name}: {reason}")
                        })
                        .collect();
                    self.told = Some(format!(
                        "Stopped, but {} not placed: {}",
                        if lost.len() == 1 {
                            "a take was"
                        } else {
                            "takes were"
                        },
                        lost.join("; ")
                    ));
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
        let (mut buses, mut tracks) = (0, 0);
        let mut strips = Vec::with_capacity(ids.len());
        for id in ids {
            let held = held(project, &id)?;
            let demo = if !self.demo {
                None
            } else if id == master {
                Some(&DEMO[0])
            } else {
                demo_of(&id)
            };
            let look = match demo {
                Some(demo) => demo_look(demo),
                None => {
                    let kind = if id == master {
                        Kind::Master
                    } else {
                        kind_of(project, &id)
                    };
                    let count = match kind {
                        Kind::Master => 0,
                        Kind::Bus | Kind::Return => {
                            buses += 1;
                            buses
                        }
                        Kind::Instrument | Kind::Audio => {
                            tracks += 1;
                            tracks
                        }
                    };
                    plain_look(kind, count)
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
            inserts: inserts(track),
            sends: sends(project, id),
            output: output(project, id),
        }),
        _ => Err(Error {
            code: ErrorCode::NotFound,
            message: format!("the session reports no track {id}"),
            cycle_path: Vec::new(),
        }),
    }
}

/// A track's plug-ins in the order of its chain, as `project.get` reports them.
fn inserts(track: &Value) -> Vec<Insert> {
    let effects = &track["effects"];
    track["effectChain"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(|instance| {
            let effect = &effects[instance];
            let plugin = effect["pluginId"].as_str().unwrap_or(instance);
            Insert {
                instance: instance.to_owned(),
                name: plugin_name(plugin),
                bypassed: effect["bypass"].as_bool().unwrap_or(false),
            }
        })
        .collect()
}

/// A plug-in's name from its id, which is all the project holds of it: the part after the last `/`, `:` or `#`,
/// such as `Compressor` for `lv2:urn:example#Compressor`.
pub fn plugin_name(plugin: &str) -> String {
    let tail = plugin
        .rsplit(['/', ':', '#'])
        .find(|part| !part.is_empty())
        .unwrap_or(plugin);
    tail.to_owned()
}

/// The sends out of a track, in the order of the buses they go to.
fn sends(project: &Value, id: &str) -> Vec<Send> {
    let mut out: Vec<Send> = project["sends"]
        .as_object()
        .into_iter()
        .flatten()
        .filter(|(_, send)| send["sourceTrackId"].as_str() == Some(id))
        .map(|(send_id, send)| Send {
            id: send_id.clone(),
            target: send["targetBusId"].as_str().unwrap_or_default().to_owned(),
            post: send["tap"].as_str() != Some("preFader"),
            gain_db: send["gainDb"].as_f64().unwrap_or(0.0) as f32,
        })
        .collect();
    out.sort_by(|a, b| (&a.target, &a.id).cmp(&(&b.target, &b.id)));
    out
}

/// Where a track plays into: the destination of a route out of it, or the master, as the session sums it.
fn output(project: &Value, id: &str) -> Option<String> {
    let master = project["masterTrackId"].as_str()?;
    if id == master {
        return None;
    }
    let routed = project["routes"]
        .as_object()
        .into_iter()
        .flatten()
        .map(|(_, route)| route)
        .filter(|route| {
            route["source"]["kind"].as_str() == Some("track")
                && route["source"]["trackId"].as_str() == Some(id)
        })
        .find_map(|route| route["destination"]["trackId"].as_str());
    Some(routed.unwrap_or(master).to_owned())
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
    fn a_solo_mutes_the_other_tracks_and_a_second_puts_the_lights_back() {
        let mut mixer = Mixer::demo_without_clips();
        let tracks: Vec<usize> = (0..mixer.strips().len())
            .filter(|&at| matches!(mixer.strips()[at].look.kind, Kind::Instrument | Kind::Audio))
            .collect();
        let chosen = tracks[1];
        let lights = |mixer: &Mixer| -> Vec<bool> {
            tracks
                .iter()
                .map(|&at| mixer.strips()[at].held.muted)
                .collect()
        };
        let before = lights(&mixer);
        mixer.solo(chosen).expect("the session applies the mutes");
        for &at in &tracks {
            assert_eq!(mixer.strips()[at].held.muted, at != chosen, "{at}");
        }
        mixer.solo(chosen).expect("the session applies the mutes");
        assert_eq!(lights(&mixer), before);
        // One step for undo each.
        mixer.undo().unwrap();
        assert!(mixer.strips()[tracks[0]].held.muted);
        let master = mixer
            .strips()
            .iter()
            .position(|strip| strip.look.kind == Kind::Master)
            .unwrap();
        assert!(mixer.solo(master).is_err());
    }

    #[test]
    fn an_unsolo_puts_back_the_mutes_from_before_and_a_solo_moves() {
        let mut mixer = Mixer::demo_without_clips();
        let tracks: Vec<usize> = (0..mixer.strips().len())
            .filter(|&at| matches!(mixer.strips()[at].look.kind, Kind::Instrument | Kind::Audio))
            .collect();
        let (quiet, kick, snare) = (tracks[0], tracks[1], tracks[2]);
        if !mixer.strips()[quiet].held.muted {
            mixer.toggle_mute(quiet).unwrap();
        }
        let before: Vec<bool> = tracks
            .iter()
            .map(|&at| mixer.strips()[at].held.muted)
            .collect();
        mixer.solo(kick).unwrap();
        mixer.solo(snare).unwrap();
        for &at in &tracks {
            assert_eq!(mixer.strips()[at].held.muted, at != snare, "{at}");
        }
        mixer.solo(snare).unwrap();
        let after: Vec<bool> = tracks
            .iter()
            .map(|&at| mixer.strips()[at].held.muted)
            .collect();
        assert_eq!(after, before, "the lights are as they were before the solo");
        assert!(
            mixer.strips()[quiet].held.muted,
            "a track muted before stays muted"
        );
    }

    #[test]
    fn a_solo_survives_a_new_track_and_an_undone_unsolo() {
        let mut mixer = Mixer::demo_without_clips();
        let tracks = |mixer: &Mixer| -> Vec<usize> {
            (0..mixer.strips().len())
                .filter(|&at| {
                    matches!(mixer.strips()[at].look.kind, Kind::Instrument | Kind::Audio)
                })
                .collect()
        };
        let lights = |mixer: &Mixer, of: &[usize]| -> Vec<bool> {
            of.iter().map(|&at| mixer.strips()[at].held.muted).collect()
        };
        let first = tracks(&mixer);
        let before = lights(&mixer, &first);
        let kick = mixer.strips()[first[1]].id.clone();
        let at = |mixer: &Mixer, id: &str| mixer.strips().iter().position(|s| s.id == id).unwrap();
        mixer.solo(at(&mixer, &kick)).unwrap();
        // A track made while soloed is heard, and stays as it is when the solo ends.
        mixer.add_track().unwrap();
        mixer.solo(at(&mixer, &kick)).unwrap();
        let now = tracks(&mixer);
        let made = *now
            .iter()
            .find(|at| !first.contains(at))
            .unwrap_or(now.last().unwrap());
        assert!(!mixer.strips()[made].held.muted);
        let old: Vec<usize> = now.iter().copied().filter(|&t| t != made).collect();
        assert_eq!(lights(&mixer, &old), before);
        // Undo brings the solo back; the next right-click ends it again.
        mixer.undo().unwrap();
        mixer.solo(at(&mixer, &kick)).unwrap();
        assert_eq!(lights(&mixer, &old), before);
    }

    #[test]
    fn a_solo_reaches_more_tracks_than_a_transaction_holds() {
        let mut mixer = Mixer::demo_without_clips();
        for _ in 0..MAX_TRANSACTION_COMMANDS + 2 {
            mixer.add_track().unwrap();
        }
        let tracks: Vec<usize> = (0..mixer.strips().len())
            .filter(|&at| matches!(mixer.strips()[at].look.kind, Kind::Instrument | Kind::Audio))
            .collect();
        let chosen = *tracks.last().unwrap();
        let before: Vec<bool> = tracks
            .iter()
            .map(|&at| mixer.strips()[at].held.muted)
            .collect();
        mixer.solo(chosen).expect("the mutes go in parts");
        for &at in &tracks {
            assert_eq!(mixer.strips()[at].held.muted, at != chosen, "{at}");
        }
        mixer.solo(chosen).unwrap();
        let after: Vec<bool> = tracks
            .iter()
            .map(|&at| mixer.strips()[at].held.muted)
            .collect();
        assert_eq!(after, before);
    }

    #[test]
    fn pat_loops_the_picked_pattern_on_its_track_and_song_plays_the_playlist() {
        let mut mixer = Mixer::demo();
        assert_eq!(mixer.play_mode(), None, "a session starts in song mode");
        let order = mixer.pattern_order();
        assert!(order.len() > 1, "the demo has patterns to pick from");
        let first = mixer.brush().unwrap();
        mixer.play_pattern().unwrap();
        let (pattern, track) = mixer.play_mode().expect("pattern mode is on");
        assert_eq!(pattern, first);
        assert_eq!(mixer.strip_of(&track).unwrap().look.kind, Kind::Instrument);
        // The track is the instrument track that plays the pattern first in the playlist, when one does.
        let placed_on = mixer.project()["clips"]
            .as_object()
            .unwrap()
            .values()
            .filter(|clip| clip["patternId"].as_str() == Some(&pattern))
            .filter_map(|clip| {
                let id = clip["trackId"].as_str()?;
                (mixer.strip_of(id).unwrap().look.kind == Kind::Instrument)
                    .then(|| (clip["startTick"].as_u64().unwrap(), mixer.index_of(id), id))
            })
            .min()
            .map(|(_, _, id)| id);
        if let Some(placed_on) = placed_on {
            assert_eq!(mixer.pattern_track(&pattern).as_deref(), Some(placed_on));
        }
        // Stepping the picker in pattern mode plays the next pattern; at the end it stays.
        let at = order.iter().position(|id| *id == first).unwrap();
        let step = if at + 1 < order.len() { 1 } else { -1 };
        mixer.step_brush(step).unwrap();
        let next = mixer.brush().unwrap();
        assert_ne!(next, first);
        assert_eq!(mixer.play_mode().unwrap().0, next);
        for _ in 0..order.len() + 2 {
            mixer.step_brush(1).unwrap();
        }
        assert_eq!(mixer.brush().as_ref(), order.last());
        // A recording waits for song mode.
        let refusal = mixer.record().unwrap_err();
        assert!(refusal.message.contains("song mode"), "{}", refusal.message);
        // The picker shows and steps from the pattern the session loops, whatever it last picked here (a shell
        // opened on a session already in pattern mode picked nothing).
        mixer.step_brush(-(order.len() as i32)).unwrap();
        let looped = mixer.play_mode().unwrap().0;
        assert_eq!(looped, order[0]);
        mixer.brush = None;
        assert_eq!(mixer.brush(), Some(looped));
        mixer.step_brush(1).unwrap();
        assert_eq!(mixer.play_mode().unwrap().0, order[1]);
        let switches = mixer.switches();
        mixer.play_song().unwrap();
        assert_eq!(mixer.switches(), switches + 1);
        assert_eq!(mixer.play_mode(), None);
        // In song mode the picker only picks.
        mixer.step_brush(-1).unwrap();
        assert_eq!(mixer.play_mode(), None);
    }

    #[test]
    fn pat_says_why_with_no_pattern_or_no_instrument_track() {
        let mut mixer = Mixer::demo_without_clips();
        let mut fresh = Mixer::attach(Desk::new()).unwrap();
        let refusal = fresh.play_pattern().unwrap_err();
        assert!(
            refusal.message.starts_with("No patterns"),
            "{}",
            refusal.message
        );
        assert!(fresh.step_brush(1).is_err());
        // A pattern with only audio tracks to play it on.
        let audio = fresh.add_track().map(|()| fresh.selected()).unwrap();
        fresh.place(audio, 0).unwrap();
        let refusal = fresh.play_pattern().unwrap_err();
        assert!(
            refusal.message.contains("instrument track"),
            "{}",
            refusal.message
        );
        assert_eq!(fresh.play_mode(), None);
        // With no clips, the selected instrument track plays it.
        let index = (0..mixer.strips().len())
            .find(|&at| mixer.strips()[at].look.kind == Kind::Instrument)
            .unwrap();
        mixer.select(index);
        let id = mixer.strips()[index].id.clone();
        mixer
            .edit(
                "pattern.create",
                json!({"patternId": new_id(), "name": "Loose"}),
            )
            .unwrap();
        mixer.play_pattern().unwrap();
        assert_eq!(mixer.play_mode().unwrap().1, id);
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
        let mut mixer = Mixer::demo_without_clips();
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
    fn takes_the_session_could_not_place_are_named_in_the_bar() {
        let mut mixer = Mixer::demo();
        let strip = mixer.strips()[2].clone();
        let answer = Response {
            request_id: "r".into(),
            status: Status::Applied,
            revision: 0,
            result: Some(json!({"takeWarnings": [
                {"trackId": strip.id, "code": "IO_ERROR", "reason": "the take file is empty"}
            ]})),
            error: None,
        };
        mixer.take(answer).unwrap();
        assert_eq!(
            mixer.status(),
            format!(
                "Stopped, but a take was not placed: {}: the take file is empty",
                strip.held.name
            )
        );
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
        let mut mixer = Mixer::demo_without_clips();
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
        // The new pattern is one empty bar of 3/4, twelve steps, so the bars beside it stay free.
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
        assert_eq!(hits, [0; 12]);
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
        let before = mixer.strips()[2].held.clone();
        mixer.set_gain_db(2, -3.5, None).unwrap();
        mixer.toggle_arm(2).unwrap();
        assert_eq!(
            mixer.strips()[2].held,
            Held {
                name: "Kick".to_owned(),
                gain_db: -3.5,
                armed: true,
                ..before
            }
        );
        // Kick plays into the Drums bus through its routes, and has its EQ.
        assert_eq!(
            mixer.strips()[2].held.output.as_deref(),
            Some(mixer.strips()[1].id.as_str())
        );
        assert_eq!(mixer.strips()[2].held.inserts[0].name, "EQ");
        assert_eq!(shown(&mixer), mixer.reported().unwrap());
        assert_eq!(mixer.refused(), None);
    }

    #[test]
    fn a_real_project_shows_only_what_the_session_holds() {
        let mut desk = Desk::new();
        let (bus, track) = (new_id(), new_id());
        for (command, args) in [
            ("bus.create", json!({"trackId": bus, "name": "Verb"})),
            (
                "track.create",
                json!({"trackId": track, "name": "Keys", "kind": "audio"}),
            ),
            (
                "fx.add",
                json!({"trackId": track, "instanceId": new_id(), "pluginId": "lv2:urn:x#Chorus"}),
            ),
            (
                "send.add",
                json!({"sendId": new_id(), "sourceTrackId": track, "targetBusId": bus, "tap": "preFader", "gainDb": -12.0}),
            ),
        ] {
            let answer = desk.send(command, args);
            assert_eq!(
                answer.status,
                Status::Applied,
                "{command}: {:?}",
                answer.error
            );
        }
        let mixer = Mixer::attach(desk).unwrap();
        assert!(!mixer.is_demo());
        assert_eq!(mixer.strips()[0].look.number, "M");
        // No made-up meter, pan or width: the engine reports none.
        for strip in mixer.strips() {
            assert_eq!(strip.look.level, 0.0, "{}", strip.held.name);
            assert_eq!(strip.look.pan, 0.5);
            assert_eq!(strip.look.separation, 0.0);
        }
        let keys = mixer.strip_of(&track).unwrap();
        assert_eq!(keys.look.number, "1");
        assert_eq!(keys.held.inserts.len(), 1);
        assert_eq!(keys.held.inserts[0].name, "Chorus");
        assert!(!keys.held.inserts[0].bypassed);
        assert_eq!(keys.held.sends.len(), 1);
        assert_eq!(keys.held.sends[0].target, bus);
        assert!(!keys.held.sends[0].post);
        assert_eq!(keys.held.sends[0].gain_db, -12.0);
        assert_eq!(
            keys.held.output.as_deref(),
            mixer.project()["masterTrackId"].as_str()
        );
        assert_eq!(mixer.strip_of(&bus).unwrap().look.number, "B1");
        assert_eq!(mixer.strips()[0].held.output, None);
        // Nothing was asked yet, so the bar says nothing.
        assert_eq!(mixer.status(), "");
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
