use serde_json::json;
use std::{
    fs,
    os::unix::fs::PermissionsExt,
    path::Path,
    thread,
    time::{Duration, Instant},
};
use xyn_trace::{
    Direction, Graph, LinkKey, NodeKey, PortKey,
    device::{DevicePolicy, Transport},
    live::Monitor,
    patch::{Edit, LinkOptions},
    patch_apply::{Applier, Error},
};

fn fixture() -> Vec<u8> {
    let mut objects = Vec::new();
    for (id, name) in [(1, "a"), (2, "b"), (3, "c")] {
        objects.push(
            json!({"id":id,"type":"PipeWire:Interface:Node","info":{"props":{"node.name":name}}}),
        );
        let direction = if id == 1 { "output" } else { "input" };
        objects.push(json!({"id":id+100,"type":"PipeWire:Interface:Port","info":{"direction":direction,
            "props":{"node.id":id,"port.name":"port","media.type":"Audio","audio.channels":1,"audio.position":["MONO"]}}}));
    }
    serde_json::to_vec(&objects).unwrap()
}

fn route(input: &str) -> LinkKey {
    let port = |node, direction| PortKey {
        node: NodeKey::named(node),
        direction,
        name: "port".into(),
    };
    LinkKey {
        output: port("a", Direction::Output),
        input: port(input, Direction::Input),
    }
}

fn executable(path: &Path, script: String) {
    fs::write(path, script).unwrap();
    fs::set_permissions(path, fs::Permissions::from_mode(0o700)).unwrap();
}

#[derive(Clone, Copy)]
enum Scenario {
    Normal,
    FailSecond,
    QueuedConflict,
    IncompleteBatch,
    RateChange,
    Replace,
}

struct Fake(tempfile::TempDir, Monitor, Applier);

impl Fake {
    fn new(fail: bool) -> Self {
        Self::scenario(if fail {
            Scenario::FailSecond
        } else {
            Scenario::Normal
        })
    }

    fn scenario(scenario: Scenario) -> Self {
        let temp = tempfile::Builder::new()
            .permissions(fs::Permissions::from_mode(0o700))
            .tempdir()
            .unwrap();
        let dir = temp.path();
        let stream = dir.join("stream");
        let log = dir.join("log");
        let first = dir.join("first");
        let second = dir.join("second");
        let change = |id, port| json!({"id":id,"type":"PipeWire:Interface:Link","info":{"output-port-id":101,"input-port-id":port,"state":"active"}});
        let mut initial: serde_json::Value = serde_json::from_slice(&fixture()).unwrap();
        if matches!(scenario, Scenario::Replace) {
            initial.as_array_mut().unwrap().push(change(201, 102));
        }
        fs::write(&stream, format!("{initial}\n")).unwrap();
        fs::write(&log, b"").unwrap();
        let dump = dir.join("pw-dump");
        executable(
            &dump,
            format!(
                "#!/bin/sh\nexec tail -n +1 -f -s 0.01 '{}'\n",
                stream.display()
            ),
        );
        let mut batches = format!(
            "{}\n",
            json!([change(
                if matches!(scenario, Scenario::Replace) {
                    211
                } else {
                    201
                },
                102
            )])
        );
        if matches!(scenario, Scenario::RateChange) {
            let mut port = initial[1].clone();
            port["info"]["params"] =
                json!({"Format":[{"rate":48000,"channels":1,"position":["MONO"]}]});
            batches = format!("{}\n", json!([change(201, 102), port]));
        }
        if matches!(
            scenario,
            Scenario::QueuedConflict | Scenario::IncompleteBatch
        ) {
            batches.push('[');
            batches.push_str(&"\n".repeat(3 * 8192));
            if matches!(scenario, Scenario::QueuedConflict) {
                batches.push_str(&format!("{}]\n", change(777, 103)));
            }
        }
        fs::write(&first, batches).unwrap();
        fs::write(&second, format!("{}\n", json!([change(202, 103)]))).unwrap();
        let second_action = if matches!(scenario, Scenario::FailSecond) {
            "exit 7".to_owned()
        } else {
            format!("cat '{}' >> '{}'", second.display(), stream.display())
        };
        let link = dir.join("pw-link");
        executable(
            &link,
            format!(
                "#!/bin/sh\nprintf '%s\\n' \"$*\" >> '{}'\ncase \"$*\" in\n'--linger 101 102') cat '{}' >> '{}' ;;\n'--linger 101 103') {} ;;\n'--disconnect 201') printf '%s\\n' '[{{\"id\":201,\"info\":null}}]' >> '{}' ;;\n*) exit 22 ;;\nesac\n",
                log.display(),
                first.display(),
                stream.display(),
                second_action,
                stream.display()
            ),
        );
        let mut monitor = Monitor::with_program(dump);
        let start = Instant::now();
        while monitor.is_stale() {
            monitor.poll().unwrap();
            assert!(start.elapsed() < Duration::from_secs(4));
            thread::sleep(Duration::from_millis(5));
        }
        Self(
            temp,
            monitor,
            Applier::with_program(link, Duration::from_millis(450)),
        )
    }
}

fn apply_two(fake: &mut Fake) -> xyn_trace::patch_apply::Report {
    let base = fake.1.snapshot().unwrap().graph.clone();
    let edits = ["b", "c"].map(|target| Edit::Add {
        link: route(target),
        options: LinkOptions::default(),
    });
    let plan = base.plan_patch(&edits).unwrap();
    fake.2.apply(
        &plan,
        &mut fake.1,
        Transport::Idle,
        &mut DevicePolicy::default(),
    )
}

fn commands(fake: &Fake) -> String {
    fs::read_to_string(fake.0.path().join("log")).unwrap()
}

#[test]
fn dry_run_and_ordered_apply_use_only_named_links() {
    let mut fake = Fake::new(false);
    let base = fake.1.snapshot().unwrap().graph.clone();
    let edits = ["b", "c"].map(|target| Edit::Add {
        link: route(target),
        options: LinkOptions::default(),
    });
    let plan = base.plan_patch(&edits).unwrap();
    let preview = fake.2.dry_run(&plan, &fake.1, Transport::Idle).unwrap();
    assert_eq!(preview.expected.links().len(), 2);
    assert_eq!(preview.commands[0].args, ["--linger", "101", "102"]);
    assert_eq!(fs::read(fake.0.path().join("log")).unwrap(), b"");
    let report = fake.2.apply(
        &plan,
        &mut fake.1,
        Transport::Idle,
        &mut DevicePolicy::default(),
    );
    assert_eq!(report.failure, None);
    assert_eq!(report.snapshot.unwrap().graph.links().len(), 2);
    assert_eq!(
        fs::read_to_string(fake.0.path().join("log")).unwrap(),
        "--linger 101 102\n--linger 101 103\n"
    );
}

#[test]
fn mid_plan_failure_rolls_back_only_the_observed_addition() {
    let mut fake = Fake::new(true);
    let base = fake.1.snapshot().unwrap().graph.clone();
    let edits = ["b", "c"].map(|target| Edit::Add {
        link: route(target),
        options: LinkOptions::default(),
    });
    let plan = base.plan_patch(&edits).unwrap();
    let report = fake.2.apply(
        &plan,
        &mut fake.1,
        Transport::Idle,
        &mut DevicePolicy::default(),
    );
    assert_eq!(report.failure, Some(Error::CommandFailed(Some(7))));
    assert!(report.rollback_failures.is_empty());
    assert_eq!(report.snapshot.unwrap().graph, base);
    assert_eq!(
        fs::read_to_string(fake.0.path().join("log")).unwrap(),
        "--linger 101 102\n--linger 101 103\n--disconnect 201\n"
    );
}

#[test]
fn refuses_a_plan_validated_against_another_graph_and_recording_edits() {
    let mut fake = Fake::new(false);
    let graph = Graph::default();
    let unrelated = graph.plan_patch(&[]).unwrap();
    let report = fake.2.apply(
        &unrelated,
        &mut fake.1,
        Transport::Idle,
        &mut DevicePolicy::default(),
    );
    assert_eq!(report.failure, Some(Error::SnapshotChanged));
    let base = fake.1.snapshot().unwrap().graph.clone();
    let plan = base
        .plan_patch(&[Edit::Add {
            link: route("b"),
            options: LinkOptions::default(),
        }])
        .unwrap();
    let report = fake.2.apply(
        &plan,
        &mut fake.1,
        Transport::Recording,
        &mut DevicePolicy::default(),
    );
    assert_eq!(report.failure, Some(Error::Recording));
    assert_eq!(fs::read(fake.0.path().join("log")).unwrap(), b"");
}

#[test]
fn queued_conflicting_batch_is_drained_before_the_next_command() {
    let mut fake = Fake::scenario(Scenario::QueuedConflict);
    let report = apply_two(&mut fake);
    assert_eq!(report.failure, Some(Error::SnapshotChanged));
    assert_eq!(commands(&fake), "--linger 101 102\n--disconnect 201\n");
    assert!(
        report
            .snapshot
            .unwrap()
            .graph
            .links()
            .contains_key(&route("c"))
    );
}

#[test]
fn incomplete_batch_prevents_dispatch_when_the_budget_expires() {
    let mut fake = Fake::scenario(Scenario::IncompleteBatch);
    let report = apply_two(&mut fake);
    assert_eq!(report.failure, Some(Error::MonitorBusy));
    assert_eq!(commands(&fake), "--linger 101 102\n");
}

#[test]
fn active_format_update_allows_remaining_commands() {
    let mut fake = Fake::scenario(Scenario::RateChange);
    let report = apply_two(&mut fake);
    assert_eq!(report.failure, None);
    assert_eq!(commands(&fake), "--linger 101 102\n--linger 101 103\n");
    assert_eq!(
        report.snapshot.unwrap().graph.ports()[&route("b").output].sample_rate,
        Some(48000)
    );
}

#[test]
fn confirmed_removal_allows_readd_with_a_new_link_identity() {
    let mut fake = Fake::scenario(Scenario::Replace);
    let base = fake.1.snapshot().unwrap().graph.clone();
    let key = route("b");
    let plan = base
        .plan_patch(&[
            Edit::Remove(key.clone()),
            Edit::Add {
                link: key.clone(),
                options: LinkOptions::default(),
            },
        ])
        .unwrap();
    let report = fake.2.apply(
        &plan,
        &mut fake.1,
        Transport::Idle,
        &mut DevicePolicy::default(),
    );
    assert_eq!(report.failure, None);
    assert_eq!(commands(&fake), "--disconnect 201\n--linger 101 102\n");
    let registry = fake.1.registry().unwrap();
    assert!(registry.object(201).is_none());
    assert!(registry.object(211).is_some());
    assert!(report.snapshot.unwrap().graph.links().contains_key(&key));
}
