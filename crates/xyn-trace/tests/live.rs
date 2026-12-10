use std::{
    fs,
    os::unix::fs::PermissionsExt,
    process::Command,
    thread,
    time::{Duration, Instant},
};
use xyn_trace::live::{Error, MAX_LINE_BYTES, MAX_OBJECTS, Monitor, Replay, Snapshot, Source};

const DUMP: &[u8] = include_bytes!("fixtures/engine.json");

const STREAM: &[u8] = include_bytes!("fixtures/monitor-synthetic.json-stream");

fn until(mut test: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(4);
    while !test() {
        assert!(Instant::now() < deadline);
        thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn monitor_replay_matches_dump_after_changes_and_removal() {
    let mut replay = Replay::default();
    let mut updates = Vec::new();
    for bytes in STREAM.chunks(13) {
        updates.extend(replay.push(bytes).unwrap());
    }
    let final_graph = replay.snapshot().unwrap();
    assert_eq!(final_graph.source, Source::Live);
    assert_eq!(final_graph.graph, Snapshot::file(DUMP).unwrap().graph);
    let mut one_read = Replay::default();
    assert_eq!(
        one_read
            .push(STREAM)
            .unwrap()
            .into_iter()
            .collect::<Vec<_>>(),
        updates
    );
    assert_eq!(one_read.snapshot(), Some(final_graph));
    assert!(updates.iter().any(|diff| !diff.nodes.changed.is_empty()));
    assert!(updates.iter().any(|diff| !diff.links.removed.is_empty()));
}

#[test]
fn monitor_restarts_after_child_is_killed() {
    let dir = tempfile::Builder::new()
        .permissions(fs::Permissions::from_mode(0o700))
        .tempdir()
        .unwrap();
    assert_eq!(
        fs::metadata(dir.path()).unwrap().permissions().mode() & 0o777,
        0o700
    );
    let dump = dir.path().join("input");
    let program = dir.path().join("pw-dump");
    fs::write(&dump, DUMP).unwrap();
    fs::write(
        &program,
        format!(
            "#!/bin/sh\n[ \"$1\" = --monitor ] || exit 2\ncat '{}'\nexec sleep 30\n",
            dump.display()
        ),
    )
    .unwrap();
    fs::set_permissions(&program, fs::Permissions::from_mode(0o700)).unwrap();
    let mut monitor = Monitor::with_program(program);
    until(|| {
        monitor.poll().unwrap();
        !monitor.is_stale()
    });
    let pid = monitor.child_pid().unwrap();
    assert!(
        Command::new("kill")
            .args(["-KILL", &pid.to_string()])
            .status()
            .unwrap()
            .success()
    );
    until(|| matches!(monitor.poll(), Err(Error::Exited)));
    assert!(monitor.is_stale());
    assert_eq!(
        monitor.snapshot().unwrap().graph,
        Snapshot::file(DUMP).unwrap().graph
    );
    until(|| {
        monitor.poll().unwrap();
        !monitor.is_stale()
    });
    assert_ne!(monitor.child_pid(), Some(pid));
    drop(monitor);
}

#[test]
fn monitor_rejects_oversized_lines_batches_and_registry() {
    assert_eq!(
        Replay::default().push(&vec![b' '; MAX_LINE_BYTES + 1]),
        Err(Error::LineLimit)
    );
    let mut replay = Replay::default();
    let chunk = "[\n".repeat(8192);
    for _ in 0..64 {
        replay.push(chunk.as_bytes()).unwrap();
    }
    assert_eq!(replay.push(b"["), Err(Error::BatchLimit));
    let mut replay = Replay::default();
    replay
        .push(br#"[{"id":0,"type":"PipeWire:Interface:Other"}]"#)
        .unwrap();
    let batch = (1..=MAX_OBJECTS)
        .map(|id| format!("{{\"id\":{id},\"type\":\"PipeWire:Interface:Other\"}}"))
        .collect::<Vec<_>>()
        .join(",\n");
    assert_eq!(
        replay.push(format!("[{batch}]").as_bytes()),
        Err(Error::RegistryLimit)
    );
}
