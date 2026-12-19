use std::{
    env, fs,
    io::{BufRead, BufReader},
    os::unix::fs::PermissionsExt,
    process::{Command, Stdio},
    thread,
    time::{Duration, Instant},
};

use serde_json::Value;

const STREAM: &[u8] = include_bytes!("fixtures/monitor-synthetic.json-stream");

#[test]
fn trace_helper_once_and_follow_emit_graphs_in_batch_order() {
    let temp = tempfile::Builder::new()
        .permissions(fs::Permissions::from_mode(0o700))
        .tempdir()
        .unwrap();
    let monitor = temp.path().join("pw-dump");
    let input = temp.path().join("stream");
    fs::write(&input, STREAM).unwrap();
    fs::write(
        &monitor,
        format!(
            "#!/bin/sh\n[ \"$1\" = --monitor ] || exit 4\nexec cat '{}'\n",
            input.display()
        ),
    )
    .unwrap();
    fs::set_permissions(&monitor, fs::Permissions::from_mode(0o700)).unwrap();
    let path = env::join_paths(
        std::iter::once(temp.path().into()).chain(env::split_paths(&env::var_os("PATH").unwrap())),
    )
    .unwrap();
    let tool = env!("CARGO_BIN_EXE_xyn-trace");
    let command = |arg| {
        let mut command = Command::new(tool);
        command.arg(arg).env("PATH", &path);
        command
    };
    let help = command("--help").output().unwrap();
    assert!(help.status.success());
    assert!(String::from_utf8(help.stdout).unwrap().contains("--follow"));
    assert_eq!(command("--wrong").output().unwrap().status.code(), Some(2));

    let once = command("--once").output().unwrap();
    assert!(once.status.success(), "{once:?}");
    let first: Value = serde_json::from_slice(&once.stdout).unwrap();
    assert_eq!(first["source"], "live");
    assert_eq!(first["stale"], false);
    assert_eq!(first["graph"]["links"].as_array().unwrap().len(), 1);

    let mut child = command("--follow").stdout(Stdio::piped()).spawn().unwrap();
    let mut lines = BufReader::new(child.stdout.take().unwrap()).lines();
    let snapshots: Vec<Value> = (0..4)
        .map(|_| serde_json::from_str(&lines.next().unwrap().unwrap()).unwrap())
        .collect();
    assert_eq!(snapshots[0], first);
    assert!(snapshots.iter().all(|row| row["stale"] == false));
    let counts: Vec<_> = snapshots
        .iter()
        .map(|row| row["graph"]["links"].as_array().unwrap().len())
        .collect();
    assert_eq!(counts, [1, 1, 0, 1]);
    drop(lines);
    let deadline = Instant::now() + Duration::from_secs(3);
    let status = loop {
        if let Some(status) = child.try_wait().unwrap() {
            break status;
        }
        if Instant::now() >= deadline {
            child.kill().unwrap();
            child.wait().unwrap();
            panic!("follow did not exit on a closed output pipe");
        }
        thread::sleep(Duration::from_millis(5));
    };
    assert!(status.success());
}

fn monitor_fixture(script: &str) -> (tempfile::TempDir, Command) {
    let temp = tempfile::tempdir().unwrap();
    let monitor = temp.path().join("pw-dump");
    fs::write(&monitor, format!("#!/bin/sh\n{script}\n")).unwrap();
    fs::set_permissions(&monitor, fs::Permissions::from_mode(0o700)).unwrap();
    let path = env::join_paths(
        std::iter::once(temp.path().into()).chain(env::split_paths(&env::var_os("PATH").unwrap())),
    )
    .unwrap();
    let mut command = Command::new(env!("CARGO_BIN_EXE_xyn-trace"));
    command.env("PATH", path).current_dir(temp.path());
    (temp, command)
}

#[test]
#[cfg(target_os = "linux")]
fn follow_exits_and_reaps_an_idle_monitor_after_stdout_closes() {
    let (_temp, mut command) =
        monitor_fixture("printf '%s' \"$$\" > monitor.pid\ncat graph\nexec sleep 5");
    let root = command.get_current_dir().unwrap().to_owned();
    fs::write(root.join("graph"), b"[]\n").unwrap();
    let mut child = command
        .arg("--follow")
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut output = BufReader::new(child.stdout.take().unwrap());
    let mut line = String::new();
    output.read_line(&mut line).unwrap();
    assert_eq!(
        serde_json::from_str::<Value>(&line).unwrap()["stale"],
        false
    );
    let pid: u32 = fs::read_to_string(root.join("monitor.pid"))
        .unwrap()
        .parse()
        .unwrap();
    let proc_path = format!("/proc/{pid}");
    assert!(std::path::Path::new(&proc_path).exists());
    drop(output);
    let deadline = Instant::now() + Duration::from_secs(2);
    loop {
        if let Some(status) = child.try_wait().unwrap() {
            assert!(status.success());
            break;
        }
        if Instant::now() >= deadline {
            child.kill().unwrap();
            child.wait().unwrap();
            panic!("follow waited for another graph");
        }
        thread::sleep(Duration::from_millis(5));
    }
    assert!(!std::path::Path::new(&proc_path).exists());
}

#[test]
fn ambiguous_input_connections_use_signal_direction() {
    let (temp, mut command) = monitor_fixture("exec cat graph");
    fs::write(
        temp.path().join("graph"),
        br#"[
            {"id":1,"type":"PipeWire:Interface:Node","info":{"props":{"node.name":"shared"}}},
            {"id":2,"type":"PipeWire:Interface:Node","info":{"props":{"node.name":"shared"}}},
            {"id":3,"type":"PipeWire:Interface:Node","info":{"props":{"node.name":"source"}}},
            {"id":10,"type":"PipeWire:Interface:Port","info":{"direction":"input","props":{"node.id":1,"port.name":"in"}}},
            {"id":20,"type":"PipeWire:Interface:Port","info":{"direction":"input","props":{"node.id":2,"port.name":"in"}}},
            {"id":30,"type":"PipeWire:Interface:Port","info":{"direction":"output","props":{"node.id":3,"port.name":"out"}}},
            {"id":40,"type":"PipeWire:Interface:Link","info":{"output-port-id":30,"input-port-id":10,"state":"active"}}
        ]"#,
    )
    .unwrap();
    let output = command.output().unwrap();
    assert!(output.status.success(), "{output:?}");
    let snapshot: Value = serde_json::from_slice(&output.stdout).unwrap();
    let graph = &snapshot["graph"];
    let link = &graph["ambiguous_links"][0];
    let index = link["observations"][0]["input_member"].as_u64().unwrap() as usize;
    let connection = &graph["ambiguous_nodes"][0]["observations"][index]["connections"][0];
    assert_eq!(link["output"]["direction"], "Output");
    assert_eq!(link["input"]["direction"], "Input");
    assert_eq!(connection["output"], link["output"]);
    assert_eq!(connection["input"], link["input"]);
}

#[test]
fn helper_distinguishes_links_rewired_between_ambiguous_members() {
    use serde_json::json;

    let (temp, mut command) = monitor_fixture("exec cat graph");
    let mut graph = json!([
        {"id": 1, "type":"PipeWire:Interface:Node","info":{"props":{"node.name":"shared","node.description":"A"}}},
        {"id": 2, "type":"PipeWire:Interface:Node","info":{"props":{"node.name":"shared","node.description":"B"}}},
        {"id": 3, "type":"PipeWire:Interface:Node","info":{"props":{"node.name":"sink"}}},
        {"id": 10, "type":"PipeWire:Interface:Port","info":{"direction":"output","props":{"node.id":1,"port.name":"out","media.type":"Audio","audio.channel":"MONO"}}},
        {"id": 20, "type":"PipeWire:Interface:Port","info":{"direction":"output","props":{"node.id":2,"port.name":"out","media.type":"Audio","audio.channel":"MONO"}}},
        {"id": 30, "type":"PipeWire:Interface:Port","info":{"direction":"input","props":{"node.id":3,"port.name":"in","media.type":"Audio","audio.channel":"MONO"}}},
        {"id": 40, "type":"PipeWire:Interface:Link","info":{"output-port-id":10,"input-port-id":30,"state":"active"}}
    ]);
    let mut snapshot = |graph: &Value| {
        fs::write(
            temp.path().join("graph"),
            serde_json::to_vec(graph).unwrap(),
        )
        .unwrap();
        let output = command.output().unwrap();
        assert!(output.status.success(), "{output:?}");
        serde_json::from_slice::<Value>(&output.stdout).unwrap()["graph"].clone()
    };
    let first = snapshot(&graph);
    graph[6]["info"]["output-port-id"] = json!(20);
    let second = snapshot(&graph);
    assert_ne!(first, second);
    assert_eq!(
        first["ambiguous_nodes"][0]["observations"][0]["node"]["description"],
        "A"
    );
    assert_eq!(
        first["ambiguous_nodes"][0]["observations"][0]["ports"][0]["key"]["name"],
        "out"
    );
    assert_eq!(
        first["ambiguous_links"][0]["observations"][0]["output_member"],
        0
    );
    assert_eq!(
        second["ambiguous_links"][0]["observations"][0]["output_member"],
        1
    );
    graph.as_array_mut().unwrap().reverse();
    assert_eq!(second, snapshot(&graph));
}
