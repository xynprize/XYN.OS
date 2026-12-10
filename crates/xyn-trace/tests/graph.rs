use serde_json::{Value, json};
use xyn_trace::{
    Direction, DumpError, Graph, LinkError, LinkKey, MAX_DUMP_BYTES, Media, NodeKey, ObjectError,
    PortKey,
};

const INTERFACE: &[u8] = include_bytes!("fixtures/interface.json");
const BROWSER: &[u8] = include_bytes!("fixtures/browser.json");
const MIDI: &[u8] = include_bytes!("fixtures/midi.json");
const ENGINE: &[u8] = include_bytes!("fixtures/engine.json");

fn node_key(node: &str) -> NodeKey {
    match node {
        "fixture:midi" => NodeKey::at_path(node),
        "browser.stream" => NodeKey {
            application_name: Some("Browser fixture".into()),
            ..NodeKey::named(node)
        },
        "engine" | "engine.plugin" => NodeKey {
            application_name: Some("Engine fixture".into()),
            ..NodeKey::named(node)
        },
        _ => NodeKey::named(node),
    }
}

fn key(node: &str, direction: Direction, name: &str) -> PortKey {
    PortKey {
        node: node_key(node),
        direction,
        name: name.into(),
    }
}

fn output(node: &str, name: &str) -> PortKey {
    key(node, Direction::Output, name)
}
fn input(node: &str, name: &str) -> PortKey {
    key(node, Direction::Input, name)
}
fn proposal(output: PortKey, input: PortKey) -> LinkKey {
    LinkKey { output, input }
}

fn combine(fixtures: &[&[u8]]) -> Vec<Value> {
    fixtures
        .iter()
        .flat_map(|bytes| serde_json::from_slice::<Vec<Value>>(bytes).unwrap())
        .collect()
}
fn parse(values: &[Value]) -> Graph {
    Graph::parse(&serde_json::to_vec(values).unwrap()).unwrap()
}

#[test]
fn golden_interface_and_browser() {
    let graph = Graph::parse(INTERFACE).unwrap();
    assert_eq!(
        (
            graph.nodes().len(),
            graph.ports().len(),
            graph.links().len()
        ),
        (2, 2, 0)
    );
    assert_eq!(
        graph.nodes()[&node_key("interface.source")]
            .media_class
            .as_deref(),
        Some("Audio/Source")
    );
    for port in [
        output("interface.source", "capture-left"),
        input("interface.sink", "playback-left"),
    ] {
        let port = &graph.ports()[&port];
        assert_eq!(
            (port.media, port.channel.as_deref(), port.sample_rate),
            (Media::Audio, Some("FL"), Some(48000))
        );
    }

    let graph = Graph::parse(BROWSER).unwrap();
    assert_eq!(
        (
            graph.nodes().len(),
            graph.ports().len(),
            graph.links().len()
        ),
        (1, 3, 0)
    );
    assert_eq!(
        graph.nodes()[&node_key("browser.stream")].owner.as_deref(),
        Some("Browser fixture")
    );
    assert_eq!(
        graph.ports()[&output("browser.stream", "audio-out")].media,
        Media::Audio
    );
    assert_eq!(
        graph.ports()[&output("browser.stream", "opaque")].media,
        Media::Unknown
    );
}

#[test]
fn golden_midi_and_internal_engine_link() {
    let graph = Graph::parse(MIDI).unwrap();
    assert_eq!(
        (
            graph.nodes().len(),
            graph.ports().len(),
            graph.links().len()
        ),
        (1, 2, 0)
    );
    assert_eq!(
        graph.ports()[&output("fixture:midi", "notes")].media,
        Media::Midi
    );
    assert_eq!(
        graph.ports()[&input("fixture:midi", "controls")].media,
        Media::Control
    );

    let graph = Graph::parse(ENGINE).unwrap();
    assert_eq!(
        (
            graph.nodes().len(),
            graph.ports().len(),
            graph.links().len()
        ),
        (2, 4, 1)
    );
    assert_eq!(
        graph.links()[&proposal(
            output("engine", "send"),
            input("engine.plugin", "plugin-in")
        )]
            .state
            .as_deref(),
        Some("active")
    );
}

fn renumber_and_reverse(dump: &mut [Value]) {
    fn renumber(value: &mut Value) {
        let id = value
            .as_u64()
            .or_else(|| value.as_str()?.parse().ok())
            .unwrap();
        *value = json!(id + 1000);
    }
    for item in &mut *dump {
        renumber(&mut item["id"]);
        for field in ["output-port-id", "input-port-id"] {
            if let Some(value) = item["info"].get_mut(field) {
                renumber(value);
            }
        }
        for field in ["node.id", "client.id"] {
            if let Some(value) = item["info"]["props"].get_mut(field) {
                renumber(value);
            }
        }
    }
    dump.reverse();
}

#[test]
fn renumbered_and_reordered_dumps_are_equal() {
    let mut dump = combine(&[INTERFACE, BROWSER, MIDI, ENGINE]);
    let original = parse(&dump);
    renumber_and_reverse(&mut dump);
    let next = parse(&dump);
    assert_eq!(next, original);
    assert_eq!(
        original.diff(&next),
        Graph::default().diff(&Graph::default())
    );
}

#[test]
fn diff_reports_add_remove_and_change() {
    let from = parse(&combine(&[INTERFACE, BROWSER, ENGINE]));
    let mut dump = combine(&[INTERFACE, MIDI, ENGINE]);
    dump[0]["info"]["props"]["audio.rate"] = json!(44100);
    dump.last_mut().unwrap()["info"]["state"] = json!("paused");
    let to = parse(&dump);
    let diff = from.diff(&to);
    assert_eq!(diff.nodes.added, [node_key("fixture:midi")]);
    assert_eq!(diff.nodes.removed, [node_key("browser.stream")]);
    assert_eq!(diff.nodes.changed, [node_key("interface.sink")]);
    assert_eq!(
        diff.ports.changed,
        [input("interface.sink", "playback-left")]
    );
    assert_eq!(
        diff.links.changed,
        [proposal(
            output("engine", "send"),
            input("engine.plugin", "plugin-in")
        )]
    );

    let without_engine = parse(&combine(&[INTERFACE, MIDI]));
    assert_eq!(to.diff(&without_engine).links.removed, diff.links.changed);
    assert_eq!(without_engine.diff(&to).links.added, diff.links.changed);
    assert_eq!(diff.ports.added.len(), 2);
    assert_eq!(diff.ports.removed.len(), 3);
}

#[test]
fn validates_routes_and_all_link_rejections() {
    let graph = parse(&combine(&[INTERFACE, BROWSER, MIDI, ENGINE]));
    let sink = input("interface.sink", "playback-left");
    let browser = output("browser.stream", "audio-out");
    assert_eq!(
        graph.validate_link(&proposal(browser.clone(), sink.clone())),
        Ok(())
    );
    for (link, expected) in [
        (
            proposal(browser.clone(), input("missing", "in")),
            LinkError::UnknownPort,
        ),
        (
            proposal(sink.clone(), browser.clone()),
            LinkError::WrongDirection,
        ),
        (
            proposal(output("browser.stream", "opaque"), sink.clone()),
            LinkError::UnknownMedia,
        ),
        (
            proposal(output("fixture:midi", "notes"), sink),
            LinkError::MediaMismatch,
        ),
        (
            proposal(
                output("engine", "send"),
                input("engine.plugin", "plugin-in"),
            ),
            LinkError::AlreadyLinked,
        ),
        (
            proposal(
                output("engine.plugin", "plugin-out"),
                input("engine", "return"),
            ),
            LinkError::FeedbackCycle,
        ),
        (
            proposal(browser, input("browser.stream", "monitor-in")),
            LinkError::FeedbackCycle,
        ),
    ] {
        assert_eq!(graph.validate_link(&link), Err(expected));
    }
}

#[test]
fn invalid_input_has_a_position_and_a_size_limit() {
    assert!(matches!(
        Graph::parse(b"[\n false, !]"),
        Err(DumpError::Json {
            line: 2,
            column: 9,
            ..
        })
    ));
    assert_eq!(
        Graph::parse(b"[null]"),
        Err(DumpError::Object {
            index: 0,
            field: "type",
            reason: ObjectError::Invalid
        })
    );
    assert_eq!(
        Graph::parse(&vec![b' '; MAX_DUMP_BYTES + 1]),
        Err(DumpError::TooLarge {
            limit: MAX_DUMP_BYTES
        })
    );

    let mut dump = combine(&[INTERFACE]);
    dump[2]["info"]["props"]["node.id"] = json!(9000);
    assert_eq!(
        Graph::parse(&serde_json::to_vec(&dump).unwrap()),
        Err(DumpError::Object {
            index: 2,
            field: "node.id",
            reason: ObjectError::MissingReference
        })
    );
    dump[0]["info"]["props"]["node.name"] = json!("a".repeat(513));
    assert_eq!(
        Graph::parse(&serde_json::to_vec(&dump).unwrap()),
        Err(DumpError::Object {
            index: 0,
            field: "node.name",
            reason: ObjectError::Invalid
        })
    );
}

const SHARED_PLAYER: &[u8] = include_bytes!("fixtures/shared-player.json");

fn player(path: &str) -> NodeKey {
    NodeKey {
        object_path: Some(path.into()),
        ..NodeKey::named("player")
    }
}

#[test]
fn shared_stream_names_resolve_ports_and_links_independent_of_dump_ids() {
    let mut dump = combine(&[SHARED_PLAYER]);
    let original = parse(&dump);
    let a = player("fixture/player-a");
    let b = player("fixture/player-b");
    assert!(original.nodes().contains_key(&a));
    assert!(original.nodes().contains_key(&b));
    assert_eq!(original.links().len(), 2);
    assert!(original.links().keys().any(|link| link.output.node == a));
    assert!(original.links().keys().any(|link| link.output.node == b));
    renumber_and_reverse(&mut dump);
    assert_eq!(original, parse(&dump));

    // Secondary properties distinguish otherwise identical name/path tuples.
    let mut dump = combine(&[SHARED_PLAYER]);
    dump[1]["info"]["props"]["object.path"] = json!("fixture/player-a");
    dump[1]["info"]["props"]["application.name"] = json!("Another stream");
    let graph = parse(&dump);
    assert_eq!(graph.nodes().len(), 3);
    assert_eq!(graph.links().len(), 2);
    assert!(graph.ambiguous_nodes().is_empty());
}

#[test]
fn truly_ambiguous_nodes_and_their_links_remain_in_the_snapshot() {
    let mut dump = combine(&[SHARED_PLAYER]);
    dump[1]["info"]["props"]["object.path"] = json!("fixture/player-a");
    let original = parse(&dump);
    let a = player("fixture/player-a");
    let members = &original.ambiguous_nodes()[&a];
    assert_eq!(members.len(), 2);
    assert!(members.iter().all(|member| member.ports.len() == 1));
    assert!(original.nodes().contains_key(&node_key("sink")));
    assert!(!original.nodes().contains_key(&a));
    let mut link = proposal(output("player", "out"), input("sink", "in"));
    link.output.node = a;
    assert_eq!(original.ambiguous_links()[&link].len(), 2);
    assert_eq!(original.validate_link(&link), Err(LinkError::AmbiguousNode));
    renumber_and_reverse(&mut dump);
    assert_eq!(original, parse(&dump));
}

#[test]
fn active_format_rate_changes_and_client_owner_resolves_after_node() {
    let mut dump = combine(&[SHARED_PLAYER]);
    let original = parse(&dump);
    let a = player("fixture/player-a");
    let b = player("fixture/player-b");
    let port = PortKey {
        node: a.clone(),
        ..output("player", "out")
    };
    assert_eq!(original.nodes()[&a].sample_rate, Some(48000));
    assert_eq!(
        original.nodes()[&a].owner.as_deref(),
        Some("Fixture player")
    );
    assert_eq!(original.nodes()[&b].owner, None);
    assert_eq!(original.ports()[&port].sample_rate, Some(48000));

    dump[0]["info"]["params"]["Format"][0]["rate"] = json!(44100);
    dump[3]["info"]["params"]["Format"][0]["rate"] = json!(44100);
    let next = parse(&dump);
    assert_eq!(next.nodes()[&a].sample_rate, Some(44100));
    assert_eq!(next.ports()[&port].sample_rate, Some(44100));
    let diff = original.diff(&next);
    assert_eq!(diff.nodes.changed.as_slice(), std::slice::from_ref(&a));
    assert_eq!(diff.ports.changed.as_slice(), std::slice::from_ref(&port));
    assert!(diff.nodes.added.is_empty() && diff.nodes.removed.is_empty());

    dump[0]["info"]["params"]["Format"][0]["rate"] = json!(0);
    dump[3]["info"]["params"]["Format"][0]["rate"] = json!(0);
    let fallback = parse(&dump);
    assert_eq!(fallback.nodes()[&a].sample_rate, Some(96000));
    assert_eq!(fallback.ports()[&port].sample_rate, Some(96000));
    dump[3]["info"]["props"]["audio.rate"] = Value::Null;
    assert_eq!(parse(&dump).ports()[&port].sample_rate, Some(96000));
}

#[test]
fn ambiguous_members_cannot_splice_paths_and_rewiring_changes_the_diff() {
    use xyn_trace::patch::{DestinationRefusal, DestinationStatus, Edit, LinkOptions};
    let mut dump = combine(&[ENGINE]);
    let mut left = dump[1].clone();
    left["info"]["props"]["node.name"] = json!("member");
    left["info"]["props"]["node.description"] = json!("Left");
    dump[1] = left.clone();
    left["id"] = json!(99);
    left["info"]["props"]["node.description"] = json!("Right");
    dump.push(left);
    dump[4]["info"]["props"]["node.id"] = json!(99); // plugin-out leaves the other member.
    for port in &mut dump[2..=5] {
        port["info"]["props"]["audio.channel"] = json!("MONO");
    }
    // Use a second unambiguous node B as the sink of the right member.
    dump.push(json!({"id":90,"type":"PipeWire:Interface:Node","info":{"props":{"node.name":"b"}}}));
    dump.push(json!({"id":91,"type":"PipeWire:Interface:Port","info":{"direction":"input","props":{"node.id":90,"port.name":"in","media.type":"Audio","audio.channel":"MONO"}}}));
    dump.push(json!({"id":92,"type":"PipeWire:Interface:Port","info":{"direction":"output","props":{"node.id":90,"port.name":"out","media.type":"Audio","audio.channel":"MONO"}}}));
    dump.push(json!({"id":93,"type":"PipeWire:Interface:Link","info":{"output-port-id":44,"input-port-id":91}}));
    let original = parse(&dump);
    let close = proposal(output("b", "out"), input("engine", "return"));
    let classify = |graph: &Graph, port: &PortKey| {
        graph
            .patch_destinations(&close.output, &LinkOptions::default())
            .unwrap()
            .into_iter()
            .find(|item| &item.port == port)
            .unwrap()
            .status
    };
    assert_eq!(
        classify(&original, &close.input),
        DestinationStatus::Allowed
    );
    let ambiguous_port = PortKey {
        node: original.ambiguous_nodes().keys().next().unwrap().clone(),
        ..input("member", "plugin-in")
    };
    assert_eq!(
        classify(&original, &ambiguous_port),
        DestinationStatus::Refused(DestinationRefusal::Route(LinkError::AmbiguousNode))
    );
    assert!(original.validate_link(&close).is_ok());
    assert!(
        original
            .plan_patch(&[Edit::Add {
                link: close.clone(),
                options: LinkOptions::default()
            }])
            .is_ok()
    );
    dump[3]["info"]["props"]["node.id"] = json!(99);
    let rewired = parse(&dump);
    assert_eq!(
        classify(&rewired, &close.input),
        DestinationStatus::NeedsDelay
    );
    assert_eq!(original.diff(&rewired).ambiguous_links.changed.len(), 1);
    assert!(
        rewired
            .plan_patch(&[Edit::Add {
                link: close.clone(),
                options: LinkOptions::default()
            }])
            .is_err()
    );
    renumber_and_reverse(&mut dump);
    assert_eq!(rewired, parse(&dump));
}

#[test]
fn media_title_changes_only_the_node_observation_in_dumps_and_events() {
    let mut dump = combine(&[ENGINE]);
    let mut registry = xyn_trace::events::Registry::new(8);
    for row in &dump {
        registry
            .apply(xyn_trace::events::Event::Add(row.clone()))
            .unwrap();
    }
    let before = parse(&dump);
    dump[0]["info"]["props"]["media.name"] = json!("New song title");
    let after = parse(&dump);
    let diff = before.diff(&after);
    assert_eq!(diff.nodes.changed, [node_key("engine")]);
    assert!(diff.nodes.added.is_empty() && diff.nodes.removed.is_empty());
    assert!(diff.ports.added.is_empty() && diff.links.removed.is_empty());
    let (_, event_diff) = registry
        .apply_with_diff(xyn_trace::events::Event::Info {
            id: 40,
            info: dump[0]["info"].clone(),
        })
        .unwrap();
    assert_eq!(event_diff, diff);
    assert_eq!(registry.snapshot().unwrap(), after);
}

#[test]
fn equal_member_observations_cannot_apply_an_unsafe_plan() {
    use serde_json::json;
    use xyn_trace::patch::{Edit, LinkOptions, StaleSnapshot};

    let snapshot = |rewired: bool| {
        let mut rows = Vec::new();
        for (id, name) in ["a", "x", "x", "middle", "middle", "y", "y", "b"]
            .into_iter()
            .enumerate()
        {
            rows.push(json!({"id":id,"type":"PipeWire:Interface:Node","info":{"props":{"node.name":name}}}));
            for (offset, direction) in [(10, "input"), (20, "output")] {
                rows.push(json!({"id":id+offset,"type":"PipeWire:Interface:Port","info":{
                    "direction":direction,"props":{"node.id":id,"port.name":direction,"media.type":"Audio","audio.channel":"MONO"}
                }}));
            }
        }
        let (left, right) = if rewired { (6, 5) } else { (5, 6) };
        for (i, (out, input)) in [(0, 1), (1, 3), (2, 4), (3, left), (4, right), (6, 7)]
            .into_iter()
            .enumerate()
        {
            rows.push(json!({"id":i+30,"type":"PipeWire:Interface:Link","info":{"output-port-id":out+20,"input-port-id":input+10}}));
        }
        parse(&rows)
    };
    let original = snapshot(false);
    let mut rewired = snapshot(true);
    assert_eq!(original, rewired);
    let route = proposal(output("b", "output"), input("a", "input"));
    let edits = [Edit::Add {
        link: route.clone(),
        options: LinkOptions::default(),
    }];
    let plan = original.plan_patch(&edits).unwrap();
    assert!(rewired.plan_patch(&edits).is_err());
    assert_eq!(plan.apply_to(&mut rewired), Err(StaleSnapshot));
    assert!(!rewired.links().contains_key(&route));
}
