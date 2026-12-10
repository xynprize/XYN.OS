use std::{
    fs,
    path::{Path, PathBuf},
    process::{Command, Output},
    sync::atomic::{AtomicUsize, Ordering},
};

use serde_json::{Value, json};

const INTERFACE: &[u8] = include_bytes!("fixtures/interface.json");
const ENGINE: &[u8] = include_bytes!("fixtures/engine.json");

struct Files(PathBuf);
impl Files {
    fn new() -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let path = std::env::temp_dir().join(format!(
            "trace-dump-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&path).unwrap();
        Self(path)
    }
    fn write(&self, name: &str, bytes: &[u8]) -> PathBuf {
        let path = self.0.join(name);
        fs::write(&path, bytes).unwrap();
        path
    }
}
impl Drop for Files {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).unwrap();
    }
}

fn cli(args: &[&Path]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_xyn-trace-dump"))
        .args(args)
        .output()
        .unwrap()
}

#[test]
fn interface_text_and_json_match_golden_output() {
    let files = Files::new();
    let file = files.write("interface.json", INTERFACE);
    let out = cli(&[&file]);
    assert!(out.status.success());
    assert_eq!(
        String::from_utf8(out.stdout).unwrap(),
        concat!(
            "links\nnodes\n  id=n0 kind=sink rate=48000\n  id=n1 kind=source rate=48000\n",
            "ports\n  channels=1 direction=Input id=p0 media=Audio node=n0 rate=48000\n",
            "  channels=1 direction=Output id=p1 media=Audio node=n1 rate=48000\nwarnings\n  unlinked input p0\n",
        )
    );
    let out = cli(&[&file, Path::new("--json")]);
    assert!(out.status.success());
    assert_eq!(
        serde_json::from_slice::<Value>(&out.stdout).unwrap(),
        json!({
            "nodes":[{"id":"n0","kind":"sink","rate":48000},{"id":"n1","kind":"source","rate":48000}],
            "ports":[{"channels":1,"direction":"Input","id":"p0","media":"Audio","node":"n0","rate":48000},
                {"channels":1,"direction":"Output","id":"p1","media":"Audio","node":"n1","rate":48000}],
            "links":[],"warnings":["unlinked input p0"]
        })
    );
}

#[test]
fn diff_uses_shared_aliases_and_json_shape() {
    let files = Files::new();
    let left = files.write("interface.json", INTERFACE);
    let right = files.write("engine.json", ENGINE);
    let out = cli(&[Path::new("--diff"), &left, &right, Path::new("--json")]);
    assert!(out.status.success());
    let result: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(
        result["nodes"],
        json!({"added":["n0","n1"],"removed":["n2","n3"],"changed":[]})
    );
    assert_eq!(
        result["links"],
        json!({"added":[{"output":"p1","input":"p2"}],"removed":[],"changed":[]})
    );
}

#[test]
fn events_overlay_base_and_plan_output_never_prints_raw_metadata() {
    let files = Files::new();
    let mut dump: Vec<Value> = serde_json::from_slice(INTERFACE).unwrap();
    dump[0]["info"]["props"]["node.name"] = json!("account@private-host");
    dump[0]["info"]["props"]["application.name"] = json!("private-user");
    dump[0]["info"]["props"]["application.process.id"] = json!(987654);
    dump[1]["info"]["props"]["node.description"] = json!("audio-secret");
    let base = files.write("base.json", &serde_json::to_vec(&dump).unwrap());
    let event = files.write(
        "recorded.log",
        br#"{"event":"param","id":11,"name":"Format","values":[{"rate":44100}]}"#,
    );
    let plan = files.write("edit.json", br#"[{"op":"add","output":"p1","input":"p0"}]"#);
    let out = cli(&[
        &base,
        Path::new("--events"),
        &event,
        Path::new("--plan"),
        &plan,
        Path::new("--json"),
    ]);
    assert!(out.status.success(), "{:?}", out);
    let output = String::from_utf8(out.stdout).unwrap();
    for secret in [
        "account@private-host",
        "private-user",
        "987654",
        "audio-secret",
    ] {
        assert!(!output.contains(secret));
    }
    let report: Value = serde_json::from_str(&output).unwrap();
    assert_eq!(report["nodes"][1]["rate"], 44100);
    assert_eq!(report["links"], json!([]));
    assert_eq!(
        report["plan"]["operations"][0]["link"],
        json!({"output":"p1","input":"p0"})
    );
}

#[test]
fn overlays_warn_on_discard_and_unresolved_objects_without_leaking_ids() {
    let files = Files::new();
    let file = files.write("base.json", b"[]");
    let pending = serde_json::json!({"event":"add","object":{"id":95,"type":"PipeWire:Interface:Link",
        "info":{"output-port-id":96,"input-port-id":97}}});
    let pending2 = serde_json::json!({"event":"add","object":{"id":98,"type":"PipeWire:Interface:Link",
        "info":{"output-port-id":99,"input-port-id":100}}});
    let log = files.write(
        "log",
        format!("{pending}\n{{\"event\":\"remove\",\"id\":96}}\n{pending2}").as_bytes(),
    );
    let out = cli(&[&file, Path::new("--events"), &log, Path::new("--json")]);
    assert!(out.status.success(), "{out:?}");
    let report: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(
        report["warnings"],
        json!([
            "1 pending objects discarded after parent removal",
            "1 objects pending at end of log"
        ])
    );
    let text = cli(&[&file, Path::new("--events"), &log]);
    assert!(
        String::from_utf8(text.stdout)
            .unwrap()
            .contains("1 objects pending at end of log")
    );
}

#[test]
fn exports_ambiguous_members_and_declared_counts() {
    let files = Files::new();
    let mut shared: Vec<Value> =
        serde_json::from_slice(include_bytes!("fixtures/shared-player.json")).unwrap();
    shared[1]["info"]["props"]["object.path"] = shared[0]["info"]["props"]["object.path"].clone();
    let fixture = files.write("shared.json", &serde_json::to_vec(&shared).unwrap());
    let out = cli(&[&fixture, Path::new("--json")]);
    let report: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(report["ambiguous_links"].as_array().unwrap().len(), 2);
    assert_eq!(report["ambiguous_ports"].as_array().unwrap().len(), 2);
    assert_eq!(report["ambiguous_ports"][0]["patchable"], false);

    let fixture = files.write("patch.json", include_bytes!("fixtures/patch.json"));
    let out = cli(&[&fixture, Path::new("--json")]);
    let report: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(
        report["ports"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|p| p["channels"] == 2)
            .count(),
        6
    );
}
