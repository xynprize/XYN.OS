use serde_json::{Value, json};
use xyn_trace::{
    Graph,
    input::{InputSourceId, RecallConsent, input_sources},
    live::Replay,
};

const INTERFACE: &[u8] = include_bytes!("fixtures/interface.json");
const VM: &[u8] = include_bytes!("fixtures/monitor-daos-smoke.json-stream");

#[test]
fn one_interface_offers_its_capture_port_as_mono() {
    let sources = input_sources(&Graph::parse(INTERFACE).unwrap());
    assert_eq!(sources.len(), 1);
    let source = &sources[0];
    assert_eq!(source.device_name, "interface.source");
    assert_eq!(source.recall_consent, RecallConsent::ExplicitGrant);
    assert!(matches!(&source.id, InputSourceId::Mono(port) if port.name == "capture-left"));
}

fn two_interfaces() -> Vec<Value> {
    let mut dump: Vec<Value> = serde_json::from_slice(INTERFACE).unwrap();
    dump[1]["info"]["props"]["node.description"] = json!("USB interface");
    dump[1]["info"]["props"]["xyn.source.kind"] = json!("Instrument");
    dump.extend([
        json!({"id":14,"type":"PipeWire:Interface:Port","info":{"direction":"output","props":{"node.id":11,"port.name":"capture-right","media.type":"Audio","audio.channel":"FR"}}}),
        json!({"id":15,"type":"PipeWire:Interface:Node","info":{"props":{"node.name":"usb.microphone","node.description":"Stereo microphone","media.class":"Audio/Source"}}}),
        json!({"id":16,"type":"PipeWire:Interface:Port","info":{"direction":"output","props":{"node.id":15,"port.name":"out","media.type":"Audio","audio.channels":2,"audio.position":["FL","FR"]}}}),
        json!({"id":17,"type":"PipeWire:Interface:Port","info":{"direction":"output","props":{"node.id":15,"port.name":"monitor","media.type":"Audio","port.monitor":true}}}),
        json!({"id":18,"type":"PipeWire:Interface:Port","info":{"direction":"output","props":{"node.id":10,"port.name":"speaker-monitor","media.type":"Audio","port.monitor":true}}}),
    ]);
    dump
}

#[test]
fn two_interfaces_offer_their_stereo_inputs_with_consent_rules() {
    let graph = Graph::parse(&serde_json::to_vec(&two_interfaces()).unwrap()).unwrap();
    let sources = input_sources(&graph);
    assert_eq!(sources.len(), 2);
    let interface = &sources[0];
    assert_eq!(interface.device_name, "USB interface");
    assert_eq!(interface.recall_consent, RecallConsent::OptIn);
    assert!(
        matches!(&interface.id, InputSourceId::StereoPair { left, right }
        if left.name == "capture-left" && right.name == "capture-right")
    );
    let mic = &sources[1];
    assert_eq!(mic.device_name, "Stereo microphone");
    assert_eq!(mic.recall_consent, RecallConsent::ExplicitGrant);
    assert!(matches!(&mic.id, InputSourceId::StereoPort(port) if port.name == "out"));
}

#[test]
fn replug_with_new_global_ids_keeps_stable_inputs() {
    let mut dump = two_interfaces();
    let original = Graph::parse(&serde_json::to_vec(&dump).unwrap()).unwrap();
    for object in &mut dump {
        object["id"] = json!(object["id"].as_u64().unwrap() + 100);
        if let Some(node) = object["info"]["props"].get_mut("node.id") {
            let id = node
                .as_u64()
                .or_else(|| node.as_str()?.parse().ok())
                .unwrap();
            *node = json!(id + 100);
        }
    }
    dump.reverse();
    let replugged = Graph::parse(&serde_json::to_vec(&dump).unwrap()).unwrap();
    assert_eq!(input_sources(&original), input_sources(&replugged));
}

#[test]
fn recorded_playback_and_sink_monitors_are_excluded_from_recording_inputs() {
    let mut replay = Replay::default();
    replay.push(VM).unwrap();
    let graph = &replay.snapshot().unwrap().graph;
    assert!(
        graph
            .nodes()
            .keys()
            .any(|key| key.name.as_deref() == Some("xyn-test-sink"))
    );
    assert!(graph.ports().values().any(|port| port.monitor));
    assert!(input_sources(graph).is_empty());
}

#[test]
fn virtual_and_duplex_sources_offer_capture_without_monitor_ports() {
    for class in ["Audio/Source/Virtual", "Audio/Duplex"] {
        let mut dump = two_interfaces();
        dump[5]["info"]["props"]["media.class"] = json!(class);
        let graph = Graph::parse(&serde_json::to_vec(&dump).unwrap()).unwrap();
        let sources = input_sources(&graph);
        assert_eq!(sources.len(), 2);
        assert!(matches!(&sources[1].id, InputSourceId::StereoPort(port) if port.name == "out"));
    }
}
