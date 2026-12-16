use std::{
    fs,
    os::unix::fs::PermissionsExt,
    path::Path,
    process::{Child, Command, Stdio},
    thread,
    time::{Duration, Instant},
};

use serde_json::{Value, json};
use xyn_control::unix::call;
use xyn_protocol::{Response, Status, tool_request};

struct Service(Child);

impl Drop for Service {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn start(root: &Path) -> Service {
    Service(
        Command::new(env!("CARGO_BIN_EXE_xyn-control-preview"))
            .env("XDG_RUNTIME_DIR", root.join("run"))
            .env("HOME", root.join("home"))
            .stderr(Stdio::null())
            .spawn()
            .unwrap(),
    )
}

fn send(socket: &Path, id: &str, route: &str, args: Value) -> Response {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        match call(
            socket,
            &tool_request(id.into(), route.into(), args.clone(), None),
        ) {
            Ok(response) => return response,
            Err(_) if Instant::now() < deadline => thread::sleep(Duration::from_millis(20)),
            Err(error) => panic!("{route}: {error}"),
        }
    }
}

#[test]
fn the_silent_preview_serves_edits_transport_and_projects_without_audio() {
    let root = std::env::temp_dir().join(format!("xyn-preview-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(root.join("run")).unwrap();
    fs::set_permissions(root.join("run"), fs::Permissions::from_mode(0o700)).unwrap();
    let socket = root.join("run/xyn/control.sock");
    let service = start(&root);

    let track = "00000000-0000-4000-8000-000000000001";
    let created = send(
        &socket,
        "track",
        "track.create",
        json!({"trackId":track,"name":"Drums"}),
    );
    assert_eq!(created.status, Status::Applied, "{created:?}");
    let play = send(&socket, "play", "transport.play", json!({}));
    assert_eq!(play.result.unwrap()["mode"], "playing");
    // Recording needs an engine, which the preview does not have.
    let armed = send(
        &socket,
        "arm",
        "track.set",
        json!({"trackId":track,"arm":true}),
    );
    assert_eq!(armed.status, Status::Applied, "{armed:?}");
    let record = send(&socket, "record", "transport.record", json!({}));
    assert_eq!(record.status, Status::Failed);
    assert!(record.error.unwrap().message.contains("no audio engine"));

    let saved = send(&socket, "save", "project.save", json!({"path":"demo.json"}));
    assert_eq!(saved.status, Status::Applied, "{saved:?}");
    let file: Value =
        serde_json::from_slice(&fs::read(root.join("home/XynOS/Projects/demo.json")).unwrap())
            .unwrap();
    assert_eq!(file["project"]["tracks"][track]["name"], "Drums");

    // A second instance refuses to take over the running service's socket.
    let mut second = Command::new(env!("CARGO_BIN_EXE_xyn-control-preview"))
        .env("XDG_RUNTIME_DIR", root.join("run"))
        .env("HOME", root.join("home"))
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    assert!(!second.wait().unwrap().success());
    assert_eq!(
        send(&socket, "get", "project.get", json!({})).status,
        Status::Applied
    );

    // After the service dies, its leftover socket is replaced on restart.
    drop(service);
    assert!(socket.exists());
    let restarted = start(&root);
    let fresh = send(&socket, "fresh", "project.get", json!({}));
    assert_eq!(fresh.revision, 0);
    drop(restarted);
    let _ = fs::remove_dir_all(root);
}
