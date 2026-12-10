//! The mixer as the shell shows it: the session's tracks in the shell's own order, and the few things the shell
//! can change through the control API today.
//!
//! What a strip shows comes from two places. [`Held`] is what the session reports and is shown only once the
//! session has answered `applied`. [`Look`] is what the design draws and the control API cannot hold yet
//! (number, colour, pan, meters and the rest of `docs/design/08-tracks.md`, "What the engine cannot hold yet");
//! the shell draws it from the mockup's demo project and nothing changes it.

use serde_json::{Value, json};
use xyn_protocol::{Error, ErrorCode, Status};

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
    pub muted: bool,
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
        muted: flags.contains('m'),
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
        muted: false,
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

    /// The session's answer to the last change, in words for the bar.
    pub fn status(&self) -> String {
        self.refused.as_ref().map_or_else(
            || "The session applied the last change".to_owned(),
            |words| format!("The session refused: {words}"),
        )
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
        let answer = self.desk.send(command, args);
        match (answer.status, answer.error) {
            (Status::Applied, _) => {
                self.refused = None;
                // Keeps the session's journal from filling; a failed save is shown like a refusal.
                if let Err(error) = self.desk.keep() {
                    self.refused = Some(error.message.clone());
                    return Err(error);
                }
                self.read()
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
    fn a_change_the_session_applies_is_shown_and_is_what_the_session_holds() {
        let mut mixer = Mixer::demo();
        mixer.set_gain_db(2, -3.5, None).unwrap();
        mixer.toggle_arm(2).unwrap();
        assert_eq!(
            mixer.strips()[2].held,
            Held {
                name: "Kick".to_owned(),
                gain_db: -3.5,
                armed: true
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
