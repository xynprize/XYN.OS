//! The mixer wired to a control service through its socket, as the shell runs against one.

use std::path::PathBuf;
use std::thread;

use serde_json::json;
use xyn_control::unix::LocalListener;
use xyn_protocol::{ErrorCode, Status};
use xyn_shell_core::desk::Desk;
use xyn_shell_core::mixer::{Mixer, Refresh, seed};

/// Starts the stand-in service, seeded with the demo, in a directory of this test's own, and gives its socket.
fn service(name: &str) -> PathBuf {
    let directory = std::env::temp_dir().join(format!("xyn-shell-{}-{name}", std::process::id()));
    let listener = LocalListener::bind(&directory).expect("a private directory for the socket");
    let socket = listener.path().to_owned();
    thread::spawn(move || {
        let mut desk = Desk::new();
        seed(&mut desk);
        desk.begin_here().expect("the service starts its project");
        let why = desk.serve(&listener);
        panic!("the service stopped: {why}");
    });
    socket
}

#[test]
fn the_mixer_shows_the_services_project_as_the_demo_shows_its_own() {
    let socket = service("same");
    let linked = Mixer::attach(Desk::connect(&socket)).unwrap();
    let own = Mixer::demo();
    assert!(linked.linked() && !own.linked());
    // The same tracks in the same order, holding the same values. Only the demo draws the mockup's made-up look
    // (meters, pan, colours); a project from a service shows nothing the service did not report.
    let held = |mixer: &Mixer| {
        mixer
            .strips()
            .iter()
            .map(|strip| {
                let held = &strip.held;
                let inserts: Vec<_> = held
                    .inserts
                    .iter()
                    .map(|i| (i.name.clone(), i.bypassed))
                    .collect();
                let sends: Vec<_> = held
                    .sends
                    .iter()
                    .map(|s| (s.target.clone(), s.post, s.gain_db))
                    .collect();
                (
                    strip.id.clone(),
                    held.name.clone(),
                    held.gain_db,
                    held.armed,
                    held.muted,
                    inserts,
                    sends,
                    held.output.clone(),
                )
            })
            .collect::<Vec<_>>()
    };
    assert_eq!(held(&linked), held(&own));
    assert!(linked.strips().iter().all(|strip| strip.look.level == 0.0));
    assert!(own.is_demo() && !linked.is_demo());
}

#[test]
fn a_change_made_in_the_shell_is_held_by_the_service() {
    let socket = service("change");
    let mut mixer = Mixer::attach(Desk::connect(&socket)).unwrap();
    mixer.set_gain_db(3, -9.0, None).unwrap();
    mixer.toggle_arm(5).unwrap();
    let mut other = Mixer::attach(Desk::connect(&socket)).unwrap();
    assert_eq!(other.reported().unwrap(), mixer.reported().unwrap());
    assert_eq!(other.strips()[3].held.gain_db, -9.0);
    // Undo goes to the service too, and takes back its last step, whoever made it.
    other.undo().unwrap();
    assert_eq!(mixer.refresh().unwrap(), Refresh::Values);
    assert_eq!(mixer.strips()[5].held.armed, other.strips()[5].held.armed);
    assert_eq!(mixer.strips()[3].held.gain_db, -9.0);
}

#[test]
fn a_change_made_elsewhere_shows_after_a_refresh() {
    let socket = service("elsewhere");
    let mut mixer = Mixer::attach(Desk::connect(&socket)).unwrap();
    assert_eq!(mixer.refresh().unwrap(), Refresh::Same);
    let id = mixer.strips()[4].id.clone();
    let mut cli = Desk::connect(&socket);
    let answer = cli.send("track.set", json!({"trackId": id, "gainDb": -12.5}));
    assert_eq!(answer.status, Status::Applied);
    assert_ne!(
        mixer.strips()[4].held.gain_db,
        -12.5,
        "not before a refresh"
    );
    assert_eq!(mixer.refresh().unwrap(), Refresh::Values);
    assert_eq!(mixer.strips()[4].held.gain_db, -12.5);
    assert_eq!(mixer.refresh().unwrap(), Refresh::Same);
}

#[test]
fn a_track_made_elsewhere_gets_a_strip_of_its_own() {
    let socket = service("track");
    let mut mixer = Mixer::attach(Desk::connect(&socket)).unwrap();
    let selected = mixer.strips()[mixer.selected()].id.clone();
    let mut cli = Desk::connect(&socket);
    let made = cli.send(
        "track.create",
        json!({"trackId": "0d1c5d3e-5a4b-4e61-9d0a-6f1f2b3c4d5e", "name": "Vox", "kind": "audio"}),
    );
    assert_eq!(made.status, Status::Applied, "{:?}", made.error);
    assert_eq!(mixer.refresh().unwrap(), Refresh::Tracks);
    assert_eq!(mixer.strips().len(), 16);
    let vox = mixer.strips().last().unwrap();
    assert_eq!(
        (vox.held.name.as_str(), vox.look.number.as_str()),
        ("Vox", "12")
    );
    assert_eq!(
        mixer.strips()[mixer.selected()].id,
        selected,
        "the selection stays on its track"
    );
    cli.send("project.undo", json!({}));
    assert_eq!(mixer.refresh().unwrap(), Refresh::Tracks);
    assert_eq!(mixer.strips().len(), 15);
}

#[test]
fn a_service_that_is_not_there_is_said_so() {
    let socket = std::env::temp_dir().join(format!(
        "xyn-shell-{}-none/control.sock",
        std::process::id()
    ));
    let refusal = Mixer::attach(Desk::connect(&socket)).unwrap_err();
    assert_eq!(refusal.code, ErrorCode::IoError);
    assert!(
        refusal.message.contains("did not answer"),
        "{}",
        refusal.message
    );
}
