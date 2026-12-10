//! Real PipeWire 1.6.11 output recorded by the `daos-smoke` VM test while `xynd` played a
//! tone through Maolan into the test's null sink. Provenance: tests/fixtures/pipewire/README.md.
use serde_json::{Deserializer, Value, json};
use xyn_trace::{
    Graph, NodeKey,
    stats::{self, HISTORY_SAMPLES, History},
};

const MONITOR: &[u8] = include_bytes!("fixtures/monitor-daos-smoke.json-stream");
const TOP: &[u8] = include_bytes!("fixtures/top-daos-smoke.txt");
const PROFILER: &[u8] = include_bytes!("fixtures/profiler-daos-smoke.json-stream");

const SINK: &str = "xyn-test-sink";
const XYND: &str = "alsa_playback.xynd-maolan";
const RECORDER: &str = "pw-record";

/// The nodes `pw-top` and `pw-profiler` saw, by name, as the stats join them.
fn graph() -> Graph {
    let names = [
        "Dummy-Driver",
        "Freewheel-Driver",
        SINK,
        XYND,
        "Midi-Bridge",
        RECORDER,
    ];
    let nodes: Vec<_> = names
        .iter()
        .enumerate()
        .map(|(id, name)| {
            json!({
                "id": id, "type": "PipeWire:Interface:Node",
                "info": { "props": { "node.name": name }}
            })
        })
        .collect();
    Graph::parse(&serde_json::to_vec(&nodes).unwrap()).unwrap()
}

#[test]
fn recorded_monitor_stream_starts_with_a_dump_of_the_playing_graph() {
    let batches: Vec<Vec<Value>> = Deserializer::from_slice(MONITOR)
        .into_iter()
        .collect::<Result<_, _>>()
        .unwrap();
    assert_eq!(batches.len(), 126);
    let first = Graph::parse(&serde_json::to_vec(&batches[0]).unwrap()).unwrap();
    let names: Vec<_> = first
        .nodes()
        .keys()
        .filter_map(|key| key.name.as_deref())
        .collect();
    assert_eq!(
        names,
        [
            "Dummy-Driver",
            "Freewheel-Driver",
            "Midi-Bridge",
            XYND,
            SINK
        ]
    );
    let removals = batches
        .iter()
        .flatten()
        .filter(|object| object["info"].is_null())
        .count();
    assert_eq!(removals, 65);
}

#[test]
fn recorded_top_puts_xynd_and_the_recorder_under_the_sink_driver() {
    let samples = stats::parse_top(TOP).unwrap();
    assert_eq!(samples.len(), 4);
    let graph = graph();
    let mut history = History::default();
    for sample in &samples {
        assert_eq!(history.record(&graph, sample), None);
    }
    let sink = NodeKey::named(SINK);
    let readings: Vec<_> = history.readings(&sink).collect();
    assert_eq!(readings.len(), 4);
    // pw-top's first batch comes before it has measured a cycle.
    assert_eq!(
        (readings[0].quantum_frames, readings[0].wait_ns),
        (None, None)
    );
    let last = readings[3];
    assert_eq!(last.driver.as_ref(), Some(&sink));
    assert_eq!(
        (last.quantum_frames, last.sample_rate_hz),
        (Some(1024), Some(48_000))
    );
    assert_eq!((last.wait_ns, last.busy_ns), (Some(125_200), Some(23_700)));
    assert_eq!(last.xrun_delta, Some(0));

    let xynd = history.readings(&NodeKey::named(XYND)).next_back().unwrap();
    assert_eq!(xynd.driver.as_ref(), Some(&sink));
    assert_eq!((xynd.wait_ns, xynd.busy_ns), (Some(43_000), Some(45_000)));
    assert_eq!(xynd.latency_seconds, Some(1024.0 / 48_000.0));

    // An async follower is marked " = " rather than " + ".
    let recorder = history
        .readings(&NodeKey::named(RECORDER))
        .next_back()
        .unwrap();
    assert_eq!(recorder.driver.as_ref(), Some(&sink));
    assert_eq!(
        (recorder.quantum_frames, recorder.sample_rate_hz),
        (None, Some(48_000))
    );
    assert_eq!(
        (recorder.wait_ns, recorder.busy_ns),
        (Some(84_100), Some(105_600))
    );
}

#[test]
fn recorded_profiler_follows_xynd_through_the_sink_driver_without_xruns() {
    let samples = stats::parse_profiler(PROFILER).unwrap();
    assert_eq!(samples.len(), 233);
    let graph = graph();
    let mut history = History::default();
    for sample in &samples {
        assert_eq!(history.record(&graph, sample), None);
    }
    let sink = NodeKey::named(SINK);
    assert_eq!(history.readings(&sink).count(), HISTORY_SAMPLES);
    let last = history.readings(&sink).next_back().unwrap();
    assert_eq!(last.cycle, Some(805));
    assert_eq!(
        (last.quantum_frames, last.sample_rate_hz),
        (Some(1024), Some(48_000))
    );
    assert_eq!((last.wait_ns, last.busy_ns), (Some(234_108), Some(28_495)));
    assert_eq!(last.xrun_delta, Some(0));

    let xynd = history.readings(&NodeKey::named(XYND)).next_back().unwrap();
    assert_eq!(xynd.driver.as_ref(), Some(&sink));
    assert_eq!(xynd.cycle, Some(805));
    assert_eq!((xynd.wait_ns, xynd.busy_ns), (Some(142_196), Some(33_524)));
    assert_eq!(xynd.latency_seconds, Some(1024.0 / 48_000.0));
    assert_eq!(xynd.xrun_delta, Some(0));
}
