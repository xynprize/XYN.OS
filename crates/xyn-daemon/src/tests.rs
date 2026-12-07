use super::*;
use serde_json::{Value, json};
use std::{io::Write, os::unix::net::UnixStream, path::Path, time::Instant};
use xyn_control::unix::{call, subscribe};
use xyn_protocol::{Command, Error, EventKind, Response, Status, tool_request};

static NEXT: AtomicU64 = AtomicU64::new(0);
const TRACK: &str = "00000000-0000-4000-8000-000000000001";
const OTHER: &str = "00000000-0000-4000-8000-000000000002";

struct Server {
    root: PathBuf,
    socket: PathBuf,
    running: Arc<AtomicBool>,
    worker: Option<thread::JoinHandle<Result<(), DaemonError>>>,
}

impl Server {
    fn start(engine: impl EngineControl + Send + 'static, capabilities: Capabilities) -> Self {
        let serial = NEXT.fetch_add(1, Ordering::Relaxed);
        let root = env::temp_dir().join(format!("xynd-test-{}-{serial}", std::process::id()));
        fs::create_dir(&root).unwrap();
        Self::start_in(engine, capabilities, root)
    }

    fn start_in(
        engine: impl EngineControl + Send + 'static,
        capabilities: Capabilities,
        root: PathBuf,
    ) -> Self {
        let mut config = DaemonConfig::new(root.join("run"), root.join("projects")).unwrap();
        config.capabilities = capabilities;
        let socket = config.runtime_dir.join("control.sock");
        let running = Arc::new(AtomicBool::new(true));
        let live = running.clone();
        let worker =
            thread::spawn(move || run_until(engine, config, || live.load(Ordering::Acquire)));
        let server = Self {
            root,
            socket,
            running,
            worker: Some(worker),
        };
        let until = Instant::now() + Duration::from_secs(5);
        while !server.socket.exists() {
            assert!(Instant::now() < until, "daemon did not bind");
            thread::sleep(Duration::from_millis(5));
        }
        server
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.running.store(false, Ordering::Release);
        let result = self.worker.take().unwrap().join();
        let _ = fs::remove_dir_all(&self.root);
        if !thread::panicking() {
            result.unwrap().unwrap();
        }
    }
}

fn request(socket: &Path, id: &str, route: &str, args: Value) -> Response {
    call(socket, &tool_request(id.into(), route.into(), args, None)).unwrap()
}

#[test]
fn concurrent_edits_and_independent_event_subscription() {
    let server = Server::start(NullEngine::default(), "read,edit".parse().unwrap());
    let socket = &server.socket;
    let (response, events) = subscribe(
        socket,
        &tool_request("events".into(), "events.subscribe".into(), json!({}), None),
    )
    .unwrap();
    assert_eq!(response.status, Status::Applied);
    let mut events = events.unwrap();
    thread::scope(|scope| {
        let a = scope.spawn(|| {
            request(
                socket,
                "a",
                "track.create",
                json!({"trackId":TRACK,"name":"Drums"}),
            )
        });
        let b = scope.spawn(|| {
            request(
                socket,
                "b",
                "track.create",
                json!({"trackId":OTHER,"name":"Bass"}),
            )
        });
        let mut revisions = [a.join().unwrap().revision, b.join().unwrap().revision];
        revisions.sort();
        assert_eq!(revisions, [1, 2]);
    });
    for revision in 1..=2 {
        let event = events.read_event().unwrap().unwrap();
        assert_eq!(event.kind, EventKind::Model);
        // Distinct acknowledgments arrive in control-thread order.
        assert_eq!(event.revision, revision);
    }
    let model = request(socket, "get", "project.get", json!({}))
        .result
        .unwrap();
    assert_eq!(model["tracks"][TRACK]["name"], "Drums");
    assert_eq!(model["tracks"][OTHER]["name"], "Bass");
    let forbidden = request(socket, "new", "project.new", json!({}));
    assert_eq!(forbidden.error.unwrap().code, ErrorCode::PermissionDenied);
}

#[test]
fn a_partial_frame_does_not_hold_the_session() {
    let server = Server::start(NullEngine::default(), Capabilities::full());
    let mut pending = UnixStream::connect(&server.socket).unwrap();
    pending.write_all(&[0, 0]).unwrap();
    let start = Instant::now();
    let response = request(&server.socket, "independent", "project.get", json!({}));
    assert_eq!(response.status, Status::Applied);
    assert!(
        start.elapsed() < Duration::from_secs(2),
        "full frame deadline elapsed"
    );
}

struct HeldEngine {
    entered: SyncSender<()>,
    release: mpsc::Receiver<()>,
}

impl EngineControl for HeldEngine {
    fn apply(&mut self, _: &Command) -> Result<(), Error> {
        self.entered.send(()).unwrap();
        self.release.recv_timeout(Duration::from_secs(3)).unwrap();
        Ok(())
    }
}

#[test]
fn a_saturated_queue_replies_busy_while_engine_is_blocked() {
    let (entered, waiting) = mpsc::sync_channel(1);
    let (release, blocked) = mpsc::sync_channel(1);
    let server = Server::start(
        HeldEngine {
            entered,
            release: blocked,
        },
        Capabilities::full(),
    );
    let socket = &server.socket;
    thread::scope(|scope| {
        let edit = scope.spawn(|| {
            request(
                socket,
                "first",
                "track.create",
                json!({"trackId":TRACK,"name":"Drums"}),
            )
        });
        waiting.recv_timeout(Duration::from_secs(2)).unwrap();
        let (replies, results) = mpsc::channel();
        for i in 0..QUEUE_CAPACITY + 8 {
            let replies = replies.clone();
            scope.spawn(move || {
                let response = request(socket, &format!("load-{i}"), "project.get", json!({}));
                replies.send(response).unwrap();
            });
        }
        drop(replies);
        let early = results.recv_timeout(Duration::from_secs(2));
        release.send(()).unwrap();
        let busy = early.unwrap();
        assert_eq!(busy.revision, 0);
        assert_eq!(busy.error.unwrap().code, ErrorCode::Busy);
        assert_eq!(edit.join().unwrap().revision, 1);
        let rest: Vec<_> = results.into_iter().collect();
        assert_eq!(rest.len(), QUEUE_CAPACITY + 7);
        assert!(rest.iter().any(|reply| reply.status == Status::Applied));
    });
}

struct HealthEngine {
    health: Arc<AtomicU64>,
    restored: SyncSender<Value>,
}

impl EngineControl for HealthEngine {
    fn status(&mut self) -> xyn_protocol::EngineStatus {
        use xyn_protocol::{EngineHealth, EngineStatus};
        let health = match self.health.load(Ordering::Acquire) {
            1 => EngineHealth::Degraded {
                reason: "device clock slipping".into(),
            },
            2 => EngineHealth::Failed {
                reason: "device lost".into(),
            },
            _ => EngineHealth::Running,
        };
        EngineStatus {
            health,
            sample_rate: Some(48_000),
            block_size: Some(256),
            device_name: Some("Fixture".into()),
        }
    }

    fn apply(&mut self, command: &Command) -> Result<(), Error> {
        if matches!(command, Command::TrackSet(_)) {
            self.health.store(2, Ordering::Release);
            return Err(Error {
                code: ErrorCode::IoError,
                message: "device I/O".into(),
                cycle_path: vec![],
            });
        }
        Ok(())
    }

    fn restart(&mut self) -> Result<(), Error> {
        // Keep the test's restore failure flag once set.
        if self.health.load(Ordering::Acquire) != 3 {
            self.health.store(0, Ordering::Release);
        }
        Ok(())
    }

    fn restore_open_project(&mut self, snapshot: &Value) -> Result<(), Error> {
        if self.health.load(Ordering::Acquire) == 3 {
            return Err(Error {
                code: ErrorCode::LoadFailed,
                message: "graph refused".into(),
                cycle_path: vec![],
            });
        }
        self.restored.try_send(snapshot.clone()).unwrap();
        Ok(())
    }
}

#[test]
fn engine_health_events_gate_edits_and_restart_restores_the_same_revision() {
    let health = Arc::new(AtomicU64::new(0));
    let (restored, snapshot) = mpsc::sync_channel(1);
    let server = Server::start(
        HealthEngine {
            health: health.clone(),
            restored,
        },
        Capabilities::full(),
    );
    let socket = &server.socket;
    let status = request(socket, "status", "engine.status", json!({}))
        .result
        .unwrap();
    assert_eq!(
        status,
        json!({"status":"running","sampleRate":48000,"blockSize":256,"deviceName":"Fixture"})
    );
    let (_, stream) = subscribe(
        socket,
        &tool_request(
            "watch".into(),
            "events.subscribe".into(),
            json!({"kinds":["engine"]}),
            None,
        ),
    )
    .unwrap();
    let mut stream = stream.unwrap();
    let created = request(
        socket,
        "add",
        "track.create",
        json!({"trackId":TRACK,"name":"Before error"}),
    );
    assert_eq!(created.status, Status::Applied);
    health.store(1, Ordering::Release);
    let degraded = stream.read_event().unwrap().unwrap();
    assert_eq!(degraded.kind, EventKind::Engine);
    assert_eq!(degraded.payload["status"], "degraded");

    let failed = request(
        socket,
        "fail",
        "track.set",
        json!({"trackId":TRACK,"gainDb":-7}),
    );
    assert_eq!(failed.error.unwrap().code, ErrorCode::EngineUnavailable);
    let event = stream.read_event().unwrap().unwrap();
    assert_eq!(event.revision, created.revision);
    assert_eq!(event.payload["reason"], "device lost");
    let blocked = request(
        socket,
        "blocked",
        "track.create",
        json!({"trackId":OTHER,"name":"Blocked"}),
    );
    assert_eq!(blocked.error.unwrap().code, ErrorCode::EngineUnavailable);
    assert_eq!(blocked.revision, created.revision);
    let read = request(socket, "get", "project.get", json!({}))
        .result
        .unwrap();
    assert_eq!(read["tracks"][TRACK]["name"], "Before error");
    assert!(read["tracks"].get(OTHER).is_none());
    assert_eq!(
        request(socket, "save", "project.save", json!({"path":"Song.json"})).status,
        Status::Applied
    );

    let reloaded = request(socket, "restart", "engine.restart", json!({}));
    assert_eq!(reloaded.status, Status::Applied);
    assert_eq!(reloaded.revision, created.revision);
    assert_eq!(
        snapshot.try_recv().unwrap()["tracks"][TRACK]["name"],
        "Before error"
    );
    assert_eq!(
        stream.read_event().unwrap().unwrap().payload["status"],
        "running"
    );

    health.store(3, Ordering::Release);
    let refused = request(socket, "bad-restart", "engine.restart", json!({}));
    assert_eq!(refused.error.unwrap().code, ErrorCode::LoadFailed);
    let event = stream.read_event().unwrap().unwrap();
    assert_eq!(event.payload["status"], "failed");
    assert!(
        event.payload["reason"]
            .as_str()
            .unwrap()
            .contains("graph refused")
    );
    thread::sleep(Duration::from_millis(150));
    let refused = request(socket, "still-blocked", "transport.play", json!({}));
    assert_eq!(refused.error.unwrap().code, ErrorCode::EngineUnavailable);
    assert_eq!(refused.revision, created.revision);
}

#[derive(Default)]
struct MixerMock {
    settings: Arc<std::sync::Mutex<Vec<Command>>>,
}

impl EngineControl for MixerMock {
    fn apply(&mut self, command: &Command) -> Result<(), Error> {
        self.settings.lock().unwrap().push(command.clone());
        Ok(())
    }

    fn apply_transaction(&mut self, commands: &[Command]) -> Result<(), (Option<usize>, Error)> {
        self.settings.lock().unwrap().extend_from_slice(commands);
        Ok(())
    }

    fn restore_project(&mut self, _: &Value) -> Result<(), Error> {
        Ok(())
    }

    fn has_plugin_descriptor(&self, _: &str) -> bool {
        true
    }

    fn plugin_latency_samples(&mut self, _: &xyn_protocol::PluginInstance) -> u32 {
        128
    }
}

#[test]
fn mixer_fields_survive_transaction_history_checkpoint_and_events() {
    const BUS: &str = "00000000-0000-4000-8000-000000000003";
    const RETURN: &str = "00000000-0000-4000-8000-000000000004";
    const FX: &str = "00000000-0000-4000-8000-000000000005";
    const MASTER: &str = "00000000-0000-0000-0000-000000000000";
    let engine = MixerMock::default();
    let acknowledged = engine.settings.clone();
    let server = Server::start(engine, Capabilities::full());
    let socket = &server.socket;
    let apply = |id, route, args| {
        let response = request(socket, id, route, args);
        assert_eq!(response.status, Status::Applied, "{response:?}");
        response
    };
    apply(
        "track",
        "track.create",
        json!({"trackId":TRACK,"name":"Drums"}),
    );
    apply(
        "other",
        "track.create",
        json!({"trackId":OTHER,"name":"Other"}),
    );
    apply("bus", "bus.create", json!({"trackId":BUS,"name":"Group"}));
    apply(
        "return",
        "bus.create",
        json!({"trackId":RETURN,"name":"Return","kind":"return","soloSafe":true}),
    );
    apply(
        "fx",
        "fx.add",
        json!({"trackId":TRACK,"instanceId":FX,"pluginId":"fixture:effect","mix":0.75}),
    );
    let saved = apply("before", "project.save", json!({"path":"Song.json"}));
    let (_, events) = subscribe(
        socket,
        &tool_request(
            "model-events".into(),
            "events.subscribe".into(),
            json!({"kinds":["model"]}),
            None,
        ),
    )
    .unwrap();
    let mut events = events.unwrap();
    let mut change = tool_request(
        "mix".into(),
        "project.transaction".into(),
        json!({
            "commands":[
                {"command":"track.set","args":{"trackId":TRACK,"pan":-0.25,"inputMonitor":"auto",
                    "colour":"#FF0033","displayOrder":4,"rowHeight":96,"mainOutput":BUS,
                    "phaseInvert":true,"swapLR":true,"stereoSeparation":-0.5,"fxOff":true}},
                {"command":"track.set","args":{"trackId":BUS,"solo":true,"folded":true}},
                {"command":"track.set","args":{"trackId":RETURN,"busKind":"return","soloSafe":true}},
                {"command":"fx.setMix","args":{"trackId":TRACK,"instanceId":FX,"mix":0.25}}
            ]
        }),
        Some(saved.revision),
    );
    change.transaction_id = Some("mixer-transaction".into());
    let applied = call(socket, &change).unwrap();
    assert_eq!(applied.status, Status::Applied, "{applied:?}");
    let model_event = events.read_event().unwrap().unwrap();
    assert_eq!(model_event.kind, EventKind::Model);
    assert_eq!(model_event.revision, applied.revision);
    assert_eq!(
        model_event.payload["commands"][0]["args"]["stereoSeparation"],
        -0.5
    );
    assert_eq!(model_event.payload["commands"][3]["args"]["mix"], 0.25);
    assert!(
        acknowledged
            .lock()
            .unwrap()
            .iter()
            .any(|cmd| matches!(cmd, Command::TrackSet(args) if args.swap_lr == Some(true)))
    );
    let state = apply("after", "project.get", json!({})).result.unwrap();
    assert_eq!(state["tracks"][TRACK]["mainOutput"], BUS);
    assert_eq!(state["tracks"][TRACK]["effects"][FX]["mix"], 0.25);
    assert_eq!(state["tracks"][TRACK]["effects"][FX]["bypass"], false);
    assert_eq!(state["tracks"][RETURN]["busKind"], "return");
    let latency = apply("held", "mixer.latency", json!({})).result.unwrap();
    assert_eq!(latency["pluginLatencySamples"][FX], 0);
    assert!(latency["tracks"][TRACK]["masterDelaySamples"].is_null());
    assert_eq!(latency["tracks"][TRACK]["mainOutputDelaySamples"], 0);
    assert_eq!(latency["soloAudible"], json!([MASTER, TRACK, BUS, RETURN]));

    let cycle = request(
        socket,
        "cycle",
        "route.connect",
        json!({
            "routeId":"00000000-0000-4000-8000-000000000006",
            "source":{"kind":"track","trackId":BUS,"channel":0},
            "destination":{"kind":"track","trackId":TRACK,"channel":0}
        }),
    );
    assert_eq!(cycle.error.unwrap().cycle_path, [BUS, TRACK, BUS]);
    apply("undo", "project.undo", json!({}));
    assert_eq!(
        apply("undone", "mixer.latency", json!({})).result.unwrap()["pluginLatencySamples"][FX],
        128
    );
    apply("redo", "project.redo", json!({}));
    let restored = apply("redone", "project.get", json!({})).result.unwrap();
    assert_eq!(restored["tracks"], state["tracks"]);
    apply("checkpoint", "project.save", json!({"path":"Song.json"}));
    apply("open", "project.open", json!({"path":"Song.json"}));
    let reopened = apply("opened", "project.get", json!({})).result.unwrap();
    assert_eq!(reopened["tracks"], state["tracks"]);
    apply(
        "re-enable",
        "track.set",
        json!({"trackId":TRACK,"fxOff":false,"colour":null}),
    );
    let unheld = apply("unheld", "project.get", json!({})).result.unwrap();
    assert!(unheld["tracks"][TRACK].get("colour").is_none());
    assert_eq!(unheld["tracks"][TRACK]["effects"][FX]["bypass"], false);
}

#[test]
fn schema_twelve_projects_keep_neutral_mixer_defaults() {
    let server = Server::start(MixerMock::default(), Capabilities::full());
    let socket = &server.socket;
    let create = request(
        socket,
        "track",
        "track.create",
        json!({"trackId":TRACK,"name":"Legacy"}),
    );
    assert_eq!(create.status, Status::Applied);
    let saved = request(socket, "save", "project.save", json!({"path":"New.json"}));
    assert_eq!(saved.status, Status::Applied);
    let root = server.root.join("projects");
    let mut v12: Value = serde_json::from_slice(&fs::read(root.join("New.json")).unwrap()).unwrap();
    v12["schemaVersion"] = 12.into();
    fs::write(root.join("Legacy.json"), serde_json::to_vec(&v12).unwrap()).unwrap();
    let opened = request(
        socket,
        "open-legacy",
        "project.open",
        json!({"path":"Legacy.json"}),
    );
    assert_eq!(opened.status, Status::Applied, "{opened:?}");
    let upgraded = request(
        socket,
        "upgrade",
        "project.save",
        json!({"path":"Legacy.json"}),
    );
    assert_eq!(upgraded.status, Status::Applied);
    let v13: Value = serde_json::from_slice(&fs::read(root.join("Legacy.json")).unwrap()).unwrap();
    assert_eq!(v13["schemaVersion"], 15);
    assert_eq!(v13["project"], v12["project"]);
}

struct MeterEngine {
    consumer: Option<xyn_meter::MeterConsumer>,
}

impl EngineControl for MeterEngine {
    fn apply(&mut self, _: &Command) -> Result<(), Error> {
        Ok(())
    }

    fn restore_project(&mut self, _: &Value) -> Result<(), Error> {
        Ok(())
    }

    fn meter_bus(&mut self) -> Option<xyn_meter::MeterConsumer> {
        self.consumer.take()
    }

    fn meter_track(&self, slot: usize) -> Option<xyn_control::MeterTrack<'_>> {
        let track_id = *[TRACK, OTHER].get(slot)?;
        Some(xyn_control::MeterTrack {
            track_id,
            after_sequence: 0,
        })
    }
}

#[test]
fn meter_topics_are_rate_limited_coalesced_and_keep_control_responsive() {
    const LAST: u64 = 220;
    let (mut producer, consumer) = xyn_meter::MeterBus::prepare(2, 1, 48_000).unwrap();
    let server = Server::start(
        MeterEngine {
            consumer: Some(consumer),
        },
        Capabilities::full(),
    );
    let socket = &server.socket;
    let apply = |id, route, args| {
        let response = request(socket, id, route, args);
        assert_eq!(response.status, Status::Applied, "{response:?}");
        response
    };
    apply(
        "track",
        "track.create",
        json!({"trackId":TRACK,"name":"Metered"}),
    );
    apply(
        "bus",
        "bus.create",
        json!({"trackId":OTHER,"name":"Metered bus"}),
    );
    apply(
        "tap",
        "track.set",
        json!({"trackId":TRACK,"meterTap":"preFader"}),
    );
    let refused = request(
        socket,
        "too-fast",
        "events.subscribe",
        json!({"kinds":["meters"],"metersHz":61}),
    );
    assert_eq!(refused.error.unwrap().code, ErrorCode::InvalidArgument);

    let open = |hertz| {
        let (_, reader) = subscribe(
            socket,
            &tool_request(
                format!("meter-{hertz}"),
                "events.subscribe".into(),
                json!({"kinds":["meters"],"metersHz":hertz}),
                None,
            ),
        )
        .unwrap();
        reader.unwrap()
    };
    let slow = open(10);
    let fast = open(60);
    let (reports, snapshots) = mpsc::channel();
    let readers = [slow, fast]
        .into_iter()
        .enumerate()
        .map(|(index, mut reader)| {
            let reports = reports.clone();
            let cancel = reader.cancellation().unwrap();
            let thread = thread::spawn(move || {
                while let Ok(Some(event)) = reader.read_event() {
                    assert_eq!(event.kind, EventKind::Meters);
                    let track = &event.payload["tracks"][TRACK];
                    let bus = &event.payload["tracks"][OTHER];
                    assert_eq!(track["tap"], "preFader");
                    if bus.is_object() {
                        assert_eq!(bus["tap"], "postFader");
                    }
                    let sequence = track["sequence"].as_u64().unwrap();
                    reports
                        .send((
                            index,
                            sequence,
                            track["channels"][0]["samplePeak"].as_f64().unwrap(),
                        ))
                        .unwrap();
                    if sequence == LAST {
                        return;
                    }
                }
            });
            (cancel, thread)
        })
        .collect::<Vec<_>>();
    drop(reports);
    let audio = thread::spawn(move || {
        for n in 1..=LAST {
            let sample = (n as f32) / 512.0;
            producer.push(0, &[&[sample; 128]]).unwrap();
            producer.push(1, &[&[sample * 0.5; 128]]).unwrap();
            thread::sleep(Duration::from_micros(2667));
        }
    });

    let start = Instant::now();
    for query in 0..6 {
        let answer = request(socket, &format!("get-{query}"), "project.get", json!({}));
        assert_eq!(answer.status, Status::Applied);
    }
    assert!(start.elapsed() < Duration::from_millis(500));
    audio.join().unwrap();
    let mut sequences = [Vec::new(), Vec::new()];
    while sequences.iter().any(|seq| seq.last() != Some(&LAST)) {
        match snapshots.recv_timeout(Duration::from_secs(2)) {
            Ok((reader, sequence, peak)) => {
                assert_eq!(peak, sequence as f64 / 512.0);
                sequences[reader].push(sequence);
            }
            Err(err) => {
                for (cancel, _) in &readers {
                    let _ = cancel.shutdown(std::net::Shutdown::Both);
                }
                panic!("meter readers did not deliver the latest frame: {err}");
            }
        }
    }
    for (_, thread) in readers {
        thread.join().unwrap();
    }
    assert!(
        sequences[0].len() >= 3 && sequences[0].len() <= 12,
        "{sequences:?}"
    );
    assert!(sequences[1].len() > sequences[0].len() * 2, "{sequences:?}");
    assert!(
        sequences[1].len() <= 60
            && sequences
                .iter()
                .all(|seq| seq.windows(2).all(|pair| pair[0] < pair[1]))
    );
    assert!(
        sequences
            .iter()
            .all(|seq| seq.windows(2).any(|pair| pair[1] > pair[0] + 1))
    );

    apply("save", "project.save", json!({"path":"Meters.json"}));
    apply("new", "project.new", json!({}));
    apply("reopen", "project.open", json!({"path":"Meters.json"}));
    assert_eq!(
        apply("state", "project.get", json!({})).result.unwrap()["tracks"][TRACK]["meterTap"],
        "preFader"
    );
}

#[test]
fn schema_thirteen_checkpoints_keep_the_post_fader_tap_by_default() {
    let server = Server::start(MixerMock::default(), Capabilities::full());
    let socket = &server.socket;
    let apply = |id, route, args| {
        let response = request(socket, id, route, args);
        assert_eq!(response.status, Status::Applied, "{response:?}");
        response
    };
    apply(
        "bus",
        "bus.create",
        json!({"trackId":OTHER,"name":"Legacy return","kind":"return","soloSafe":true}),
    );
    apply("save", "project.save", json!({"path":"New.json"}));
    let root = server.root.join("projects");
    let mut legacy: Value =
        serde_json::from_slice(&fs::read(root.join("New.json")).unwrap()).unwrap();
    legacy["schemaVersion"] = 13.into();
    fs::write(
        root.join("Legacy.json"),
        serde_json::to_vec(&legacy).unwrap(),
    )
    .unwrap();
    apply("open", "project.open", json!({"path":"Legacy.json"}));
    assert!(
        apply("state", "project.get", json!({})).result.unwrap()["tracks"][OTHER]
            .get("meterTap")
            .is_none()
    );
    apply(
        "tap",
        "track.set",
        json!({"trackId":OTHER,"meterTap":"preFader"}),
    );
    apply("undo", "project.undo", json!({}));
    apply("upgrade", "project.save", json!({"path":"Legacy.json"}));
    let upgraded: Value =
        serde_json::from_slice(&fs::read(root.join("Legacy.json")).unwrap()).unwrap();
    assert_eq!(upgraded["schemaVersion"], 15);
    assert_eq!(upgraded["project"], legacy["project"]);
}

#[test]
fn daemon_binding_survives_a_failed_engine_and_a_failed_restore() {
    for initial in [2, 3] {
        let serial = NEXT.fetch_add(1, Ordering::Relaxed);
        let root = env::temp_dir().join(format!("xynd-test-{}-{serial}", std::process::id()));
        let projects = root.join("projects");
        let daemon_data = projects.join(".xyn-daemon");
        use std::os::unix::fs::DirBuilderExt;
        fs::create_dir_all(&projects).unwrap();
        fs::DirBuilder::new()
            .mode(0o700)
            .create(&daemon_data)
            .unwrap();
        fs::write(
            daemon_data.join("active.json"),
            br#"{"path":"Song.json","readOnly":false}"#,
        )
        .unwrap();
        let mut session = Session::new(NullEngine::default())
            .with_project_store(RootedProjectStore::new(&projects).unwrap());
        for (route, args) in [
            ("track.create", json!({"trackId":TRACK,"name":"Remembered"})),
            ("project.save", json!({"path":"Song.json"})),
        ] {
            assert_eq!(
                session
                    .dispatch(tool_request(route.into(), route.into(), args, None))
                    .status,
                Status::Applied
            );
        }
        drop(session);
        let health = Arc::new(AtomicU64::new(initial));
        let (restored, snapshot) = mpsc::sync_channel(2);
        let server = Server::start_in(
            HealthEngine {
                health: health.clone(),
                restored,
            },
            Capabilities::full(),
            root,
        );
        let socket = &server.socket;
        let first = request(socket, "get", "project.get", json!({}))
            .result
            .unwrap();
        assert_eq!(first["tracks"][TRACK]["name"], "Remembered");
        let reason = first["journalWarning"].as_str().unwrap();
        assert!(reason.contains(if initial == 2 {
            "device lost"
        } else {
            "graph refused"
        }));
        assert!(
            request(socket, "get-again", "project.get", json!({}))
                .result
                .unwrap()
                .get("journalWarning")
                .is_none()
        );
        let preview = request(
            socket,
            "preview",
            "project.preview",
            json!({
                "commands":[{"command":"track.set","args":{"trackId":TRACK,"gainDb":-4}}]
            }),
        )
        .result
        .unwrap();
        assert_eq!(preview["error"]["code"], "ENGINE_UNAVAILABLE");
        let (_, events) = subscribe(
            socket,
            &tool_request(
                "watch".into(),
                "events.subscribe".into(),
                json!({"fromSequence":0,"kinds":["engine","transport"]}),
                None,
            ),
        )
        .unwrap();
        let mut events = events.unwrap();
        // The startup replay starts with its new-project boundary.
        let event = loop {
            let event = events.read_event().unwrap().unwrap();
            if event.kind == EventKind::Engine {
                break event;
            }
        };
        assert_eq!(event.payload["reason"], reason);
        health.store(3, Ordering::Release);
        let failure = request(socket, "failed-restart", "engine.restart", json!({}));
        assert_eq!(failure.error.unwrap().code, ErrorCode::LoadFailed);
        let reset = events.read_event().unwrap().unwrap();
        assert_eq!(reset.kind, EventKind::Transport);
        assert_eq!(reset.payload["reset"], true);
        health.store(0, Ordering::Release);
        let recovered = request(socket, "restart", "engine.restart", json!({}));
        assert_eq!(recovered.status, Status::Applied);
        assert_eq!(
            snapshot.recv_timeout(Duration::from_secs(1)).unwrap()["tracks"][TRACK]["name"],
            "Remembered"
        );
    }
}

#[test]
fn library_routes_enforce_the_agent_profile() {
    let server = Server::start(NullEngine::default(), "read,edit".parse().unwrap());
    for route in ["plugin.scan", "recall.export", "recall.send_to_sampler"] {
        let blocked = request(&server.socket, route, route, json!({}));
        assert_eq!(blocked.error.unwrap().code, ErrorCode::PermissionDenied);
    }
    assert_eq!(
        request(&server.socket, "available", "recall.status", json!({})).status,
        Status::Applied
    );
}

#[test]
fn a_refused_switch_keeps_a_missing_checkpoint_remembered() {
    use std::os::unix::fs::DirBuilderExt;
    let serial = NEXT.fetch_add(1, Ordering::Relaxed);
    let root = env::temp_dir().join(format!("xynd-test-{}-{serial}", std::process::id()));
    let state = root.join("projects/.xyn-daemon");
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(&state)
        .unwrap();
    let active = state.join("active.json");
    let attachment = br#"{"path":"Missing.json","readOnly":false}"#;
    fs::write(&active, attachment).unwrap();
    let server = Server::start_in(NullEngine::default(), Capabilities::full(), root);
    let socket = &server.socket;
    let model = request(socket, "read", "project.get", json!({}))
        .result
        .unwrap();
    assert!(model["journalWarning"].as_str().is_some());
    let denied = request(
        socket,
        "switch",
        "project.open",
        json!({"path":"StillMissing.json"}),
    );
    assert_eq!(denied.error.unwrap().code, ErrorCode::NotFound);
    assert_eq!(fs::read(active).unwrap(), attachment);
}

fn recording_wav(frames: usize, truncated: bool) -> Vec<u8> {
    let data = (frames * 2) as u32;
    let mut wav = Vec::new();
    wav.extend_from_slice(b"RIFF");
    wav.extend_from_slice(&(36 + data).to_le_bytes());
    wav.extend_from_slice(b"WAVEfmt ");
    wav.extend_from_slice(&16u32.to_le_bytes());
    wav.extend_from_slice(&1u16.to_le_bytes());
    wav.extend_from_slice(&1u16.to_le_bytes());
    wav.extend_from_slice(&48_000u32.to_le_bytes());
    wav.extend_from_slice(&96_000u32.to_le_bytes());
    wav.extend_from_slice(&2u16.to_le_bytes());
    wav.extend_from_slice(&16u16.to_le_bytes());
    wav.extend_from_slice(b"data");
    wav.extend_from_slice(&data.to_le_bytes());
    for sample in 0..(frames - usize::from(truncated)) {
        wav.extend_from_slice(&(sample as i16).to_le_bytes());
    }
    wav
}

struct RecordingEngine {
    root: Option<PathBuf>,
    tracks: Vec<(&'static str, bool)>,
}

impl EngineControl for RecordingEngine {
    fn apply(&mut self, _: &Command) -> Result<(), Error> {
        Ok(())
    }

    fn apply_transaction(&mut self, _: &[Command]) -> Result<(), (Option<usize>, Error)> {
        Ok(())
    }

    fn restore_project(&mut self, _: &Value) -> Result<(), Error> {
        Ok(())
    }

    fn project_context_changed(&mut self, context: &xyn_control::ProjectContext) {
        self.root.clone_from(&context.asset_root);
    }

    fn transport(
        &mut self,
        command: xyn_protocol::TransportCommand,
    ) -> Result<xyn_protocol::TransportState, Error> {
        use xyn_protocol::{TransportCommand, TransportMode};
        let mode = match command {
            TransportCommand::Record => TransportMode::Recording,
            TransportCommand::Play => TransportMode::Playing,
            _ => TransportMode::Stopped,
        };
        Ok(xyn_protocol::TransportState {
            mode,
            ..Default::default()
        })
    }

    fn recording_finished(&mut self) -> Vec<xyn_control::FinishedTake> {
        let root = self.root.as_ref().unwrap();
        let directory = root.join("takes");
        fs::create_dir_all(&directory).unwrap();
        std::mem::take(&mut self.tracks)
            .into_iter()
            .enumerate()
            .map(|(index, (track, truncated))| {
                let path = directory.join(format!("take{index}.wav"));
                fs::write(&path, recording_wav(4, truncated)).unwrap();
                xyn_control::FinishedTake {
                    path,
                    track_id: track.into(),
                    start_sample: 120,
                    channels: 1,
                    sample_rate: 48_000,
                    frames: 4,
                    encoding: xyn_control::WaveEncoding::Pcm16,
                    capture_offset_frames: None,
                }
            })
            .collect()
    }
}

fn recording_server(tracks: Vec<(&'static str, bool)>) -> Server {
    let server = Server::start(
        RecordingEngine {
            root: None,
            tracks: tracks.clone(),
        },
        Capabilities::full(),
    );
    for (index, (track, _)) in tracks.into_iter().enumerate() {
        let create = request(
            &server.socket,
            &format!("track{index}"),
            "track.create",
            json!({"trackId":track,"name":"Recording track"}),
        );
        assert_eq!(create.status, Status::Applied, "{create:?}");
        let arm = request(
            &server.socket,
            &format!("arm{index}"),
            "track.set",
            json!({"trackId":track,"arm":true}),
        );
        assert_eq!(arm.status, Status::Applied, "{arm:?}");
    }
    let save = request(
        &server.socket,
        "save",
        "project.save",
        json!({"path":"Song.json"}),
    );
    assert_eq!(save.status, Status::Applied, "{save:?}");
    server
}

fn record_and_stop(socket: &Path) -> Response {
    let recorded = request(socket, "record", "transport.record", json!({}));
    assert_eq!(recorded.status, Status::Applied, "{recorded:?}");
    let stopped = request(socket, "stop", "transport.stop", json!({}));
    assert_eq!(stopped.status, Status::Applied, "{stopped:?}");
    stopped
}

#[test]
fn stopped_recording_imports_and_undoes_one_asset_and_clip_transaction() {
    let server = recording_server(vec![(TRACK, false)]);
    let socket = &server.socket;
    let (_, events) = subscribe(
        socket,
        &tool_request(
            "feed".into(),
            "events.subscribe".into(),
            json!({"kinds":["record.take"]}),
            None,
        ),
    )
    .unwrap();
    let mut events = events.unwrap();
    let stop = record_and_stop(socket);
    let event = events.read_event().unwrap().unwrap();
    assert_eq!(event.kind, EventKind::RecordTake);
    assert_eq!(event.revision, stop.revision);
    assert_eq!(event.payload["trackId"], TRACK);
    assert_eq!(event.payload["lengthSamples"], 4);
    let clip = event.payload["clipId"].as_str().unwrap();
    let model = request(socket, "get", "project.get", json!({}))
        .result
        .unwrap();
    assert_eq!(model["audioClips"][clip]["startSample"], 120);
    assert_eq!(model["assets"].as_object().unwrap().len(), 1);
    let undone = request(socket, "undo", "project.undo", json!({}));
    assert_eq!(undone.status, Status::Applied, "{undone:?}");
    let model = request(socket, "after", "project.get", json!({}))
        .result
        .unwrap();
    assert!(model["audioClips"].as_object().unwrap().is_empty());
    assert!(model["assets"].as_object().unwrap().is_empty());
}

#[test]
fn truncated_recording_warns_and_keeps_the_original_without_placing_a_clip() {
    let server = recording_server(vec![(TRACK, true)]);
    let socket = &server.socket;
    let (_, events) = subscribe(
        socket,
        &tool_request(
            "feed".into(),
            "events.subscribe".into(),
            json!({"kinds":["record.warning"]}),
            None,
        ),
    )
    .unwrap();
    let stopped = record_and_stop(socket);
    let event = events.unwrap().read_event().unwrap().unwrap();
    assert_eq!(event.kind, EventKind::RecordWarning);
    assert_eq!(event.payload["trackId"], TRACK);
    assert_eq!(event.payload["code"], "LOAD_FAILED");
    assert_eq!(stopped.result.unwrap()["takeWarnings"][0], event.payload);
    let model = request(socket, "get", "project.get", json!({}))
        .result
        .unwrap();
    assert!(model["audioClips"].as_object().unwrap().is_empty());
    assert!(model["assets"].as_object().unwrap().is_empty());
    assert_eq!(
        fs::read(server.root.join("projects/takes/take0.wav")).unwrap(),
        recording_wav(4, true)
    );
}

#[test]
fn two_recorded_tracks_are_placed_with_distinct_clip_ids() {
    let server = recording_server(vec![(TRACK, false), (OTHER, false)]);
    let socket = &server.socket;
    record_and_stop(socket);
    let model = request(socket, "get", "project.get", json!({}))
        .result
        .unwrap();
    let clips = model["audioClips"].as_object().unwrap();
    assert_eq!(clips.len(), 2);
    assert!(clips.values().any(|clip| clip["trackId"] == TRACK));
    assert!(clips.values().any(|clip| clip["trackId"] == OTHER));
    // Both WAV files have identical content, so the second take reuses the asset.
    assert_eq!(model["assets"].as_object().unwrap().len(), 1);
}

#[test]
fn startup_salvages_a_torn_take_without_changing_the_original() {
    let serial = NEXT.fetch_add(1, Ordering::Relaxed);
    let root = env::temp_dir().join(format!("xynd-test-{}-{serial}", std::process::id()));
    let takes = root.join("projects/takes");
    fs::create_dir_all(&takes).unwrap();
    let original = recording_wav(4, true);
    fs::write(takes.join("torn.wav"), &original).unwrap();
    let _server = Server::start_in(NullEngine::default(), Capabilities::full(), root);
    assert_eq!(fs::read(takes.join("torn.wav")).unwrap(), original);
    assert_eq!(
        fs::read(takes.join("torn.recovered.wav")).unwrap(),
        recording_wav(3, false)
    );
}

#[test]
fn a_pending_take_stays_with_its_project_across_play_and_failed_replacement() {
    let server = recording_server(vec![(TRACK, false)]);
    let socket = &server.socket;
    let copy = request(socket, "copy", "project.saveAs", json!({"path":"Copy.xyn"}));
    assert_eq!(copy.status, Status::Applied, "{copy:?}");
    let recorded = request(socket, "record", "transport.record", json!({}));
    assert_eq!(recorded.status, Status::Applied, "{recorded:?}");
    let playing = request(socket, "play", "transport.play", json!({}));
    assert_eq!(playing.result.unwrap()["mode"], "playing");
    for (route, args) in [
        ("project.open", json!({"path":"Copy.xyn"})),
        ("project.new", json!({})),
        ("project.snapshot.restore", json!({"name":"Snapshot"})),
    ] {
        let rejected = request(socket, route, route, args);
        let error = rejected.error.unwrap();
        assert_eq!(error.code, xyn_protocol::ErrorCode::Busy);
        assert!(error.message.contains("stop recording"), "{error:?}");
        assert_eq!(rejected.revision, playing.revision);
    }

    let stopped = request(socket, "stop", "transport.stop", json!({}));
    assert_eq!(stopped.status, Status::Applied, "{stopped:?}");
    let model = request(socket, "get-original", "project.get", json!({}))
        .result
        .unwrap();
    assert_eq!(model["projectPath"], "Song.json");
    assert_eq!(model["audioClips"].as_object().unwrap().len(), 1);
    let stopped_again = request(socket, "stop-again", "transport.stop", json!({}));
    assert_eq!(stopped_again.status, Status::Applied, "{stopped_again:?}");

    let opened = request(
        socket,
        "open-copy",
        "project.open",
        json!({"path":"Copy.xyn"}),
    );
    assert_eq!(opened.status, Status::Applied, "{opened:?}");
    let copy = request(socket, "get-copy", "project.get", json!({}))
        .result
        .unwrap();
    assert_eq!(copy["projectPath"], "Copy.xyn");
    assert!(copy["tracks"].get(TRACK).is_some());
    assert!(copy["audioClips"].as_object().unwrap().is_empty());
}

#[test]
fn event_subscription_accepts_all_nine_filter_kinds() {
    let server = Server::start(NullEngine::default(), Capabilities::full());
    let kinds = json!([
        "model",
        "transport",
        "history",
        "project",
        "engine",
        "render",
        "meters",
        "record.take",
        "record.warning"
    ]);
    let schema = xyn_protocol::action("events.subscribe").unwrap().arguments;
    assert_eq!(schema["properties"]["kinds"]["maxItems"], 9);
    assert_eq!(schema["properties"]["kinds"]["items"]["enum"], kinds);
    let (ack, reader) = subscribe(
        &server.socket,
        &tool_request(
            "all-kinds".into(),
            "events.subscribe".into(),
            json!({"kinds":kinds}),
            None,
        ),
    )
    .unwrap();
    assert_eq!(ack.status, Status::Applied, "{ack:?}");
    assert!(reader.is_some());
}
