use std::{
    fs,
    os::unix::net::UnixStream,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    thread,
    time::{Duration, Instant},
};

use serde_json::{Value, json};
use xyn_cli::SocketClient;
use xyn_control::{
    EngineControl, Session,
    unix::{LocalListener, serve_client},
};
use xyn_protocol::{Command, Error, TransportCommand, TransportMode, TransportState};
use xyn_tui::{Action, Edit, Editor, EventFeed, Mixer};

const PATTERN: &str = "00000000-0000-4000-8000-000000000002";
const NOTE: &str = "00000000-0000-4000-8000-000000000003";

struct Engine {
    entered: mpsc::Sender<()>,
    accept: mpsc::Receiver<()>,
}

impl EngineControl for Engine {
    fn apply(&mut self, _: &Command) -> Result<(), Error> {
        Ok(())
    }

    fn restore_project(&mut self, _: &Value) -> Result<(), Error> {
        Ok(())
    }

    fn transport(&mut self, cmd: TransportCommand) -> Result<TransportState, Error> {
        assert_eq!(cmd, TransportCommand::Play);
        self.entered.send(()).unwrap();
        self.accept.recv_timeout(Duration::from_secs(3)).unwrap();
        Ok(TransportState {
            mode: TransportMode::Playing,
            position_ticks: 240,
            ..Default::default()
        })
    }
}

#[test]
fn editor_edits_match_native_snapshot_and_transport_waits_for_ack() {
    let root = std::env::temp_dir().join(format!("xyn-tui-editors-{}", std::process::id()));
    let listener = LocalListener::bind(&root).unwrap();
    let socket = listener.path().to_owned();
    let exit = Arc::new(AtomicBool::new(false));
    let server_exit = exit.clone();
    let (entered, began) = mpsc::channel();
    let (accept, accepted) = mpsc::channel();
    let server = thread::spawn(move || {
        let mut session = Session::new(Engine {
            entered,
            accept: accepted,
        });
        while let Ok(stream) = listener.accept() {
            if server_exit.load(Ordering::Acquire) {
                break;
            }
            serve_client(stream, &mut session).unwrap();
        }
    });
    let client = SocketClient::new(socket.clone());
    let mut feed = EventFeed::connect(&client).unwrap();
    client
        .command(
            "pattern.create",
            json!({"patternId":PATTERN,"name":"Verse"}),
            None,
        )
        .unwrap();
    client
        .command(
            "note.add",
            json!({"patternId":PATTERN,"notes":[
                {"noteId":NOTE,"startTick":101,"lengthTicks":100,"pitch":60,"velocity":80}
            ]}),
            None,
        )
        .unwrap();
    client
        .command(
            "loop.set",
            json!({"startTick":0,"endTick":960,"enabled":true}),
            None,
        )
        .unwrap();
    client
        .command(
            "marker.add",
            json!({"markerId":NOTE,"tick":960,"name":"Turn"}),
            None,
        )
        .unwrap();

    let mut mixer = Mixer::connect(SocketClient::new(socket.clone())).unwrap();
    let mut editor = Editor::default();
    editor.cycle();
    editor.reconcile(&mixer.patterns);
    editor.select_item(&mixer.patterns, 1);
    for edit in [Edit::ToggleStep, Edit::StepVelocity(8), Edit::StepLength(1)] {
        editor.apply(&mut mixer, edit).unwrap();
    }
    editor.cycle();
    for edit in [
        Edit::MoveNote(1),
        Edit::ResizeNote(1),
        Edit::Transpose(1),
        Edit::Quantize,
    ] {
        editor.apply(&mut mixer, edit).unwrap();
    }
    let model = client.query("project.get").unwrap().result.unwrap();
    assert_eq!(model["patterns"][PATTERN]["steps"][1], 108);
    assert_eq!(
        model["patterns"][PATTERN]["steps"]
            .as_array()
            .unwrap()
            .len(),
        17
    );
    assert_eq!(
        model["patterns"][PATTERN]["notes"][0],
        json!({"noteId":NOTE,"startTick":240,"lengthTicks":340,"pitch":61,"velocity":80})
    );
    assert_eq!(mixer.patterns[PATTERN].steps[1], 108);

    // An edit that changes nothing must not clear redo.
    editor.apply(&mut mixer, Edit::ResizeNote(-100)).unwrap();
    mixer.apply(Action::Undo).unwrap();
    let redo_depth = || client.query("project.get").unwrap().result.unwrap()["redoDepth"].clone();
    assert_eq!(redo_depth(), 1);
    editor.apply(&mut mixer, Edit::Quantize).unwrap();
    assert_eq!(redo_depth(), 1);
    editor.cycle();
    editor.cycle();
    editor.apply(&mut mixer, Edit::StepVelocity(127)).unwrap();
    editor.apply(&mut mixer, Edit::StepVelocity(127)).unwrap();
    assert_eq!(mixer.patterns[PATTERN].steps[1], 127);
    // Undo reverts the real change, not an empty entry from the clamped press.
    mixer.apply(Action::Undo).unwrap();
    assert_eq!(mixer.patterns[PATTERN].steps[1], 108);

    let mut bar = mixer.take_transport_snapshot();
    let before = bar.label();
    let command_socket = socket.clone();
    let play = thread::spawn(move || {
        SocketClient::new(command_socket)
            .command("transport.play", json!({}), None)
            .unwrap()
    });
    began.recv_timeout(Duration::from_secs(2)).unwrap();
    feed.update(&mut mixer, &mut bar).unwrap();
    assert_eq!(bar.label(), before);
    assert!(bar.state.is_none());
    accept.send(()).unwrap();
    play.join().unwrap();
    let wait = Instant::now() + Duration::from_secs(2);
    while bar.state.is_none() {
        feed.update(&mut mixer, &mut bar).unwrap();
        assert!(Instant::now() < wait);
        thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(bar.state.unwrap().mode, TransportMode::Playing);
    assert_eq!(bar.loop_region.as_ref().unwrap().end_tick, 960);
    assert_eq!(bar.next_marker.as_ref().unwrap().name, "Turn");

    client.command("project.new", json!({}), None).unwrap();
    let wait = Instant::now() + Duration::from_secs(2);
    while !mixer.patterns.is_empty() {
        feed.update(&mut mixer, &mut bar).unwrap();
        assert!(Instant::now() < wait);
        thread::sleep(Duration::from_millis(5));
    }
    assert!(bar.loop_region.is_none());
    assert!(bar.next_marker.is_none());

    drop(feed);
    exit.store(true, Ordering::Release);
    drop(UnixStream::connect(socket).unwrap());
    server.join().unwrap();
    fs::remove_dir_all(root).unwrap();
}
