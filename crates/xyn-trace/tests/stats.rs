use serde_json::json;
use xyn_trace::{
    Graph, MAX_DUMP_BYTES, NodeKey,
    stats::{self, Error, HISTORY_SAMPLES, History},
};

fn graph(id: u32, duplicate: bool) -> Graph {
    let node = |id, name| {
        json!({
            "id": id, "type": "PipeWire:Interface:Node", "info": { "props": { "node.name": name }}
        })
    };
    let mut nodes = vec![
        node(id, "Driver"),
        node(id + 1, "Playback Node"),
        node(id + 2, "Idle"),
    ];
    if duplicate {
        nodes.push(node(id + 3, "Playback Node"));
    }
    Graph::parse(&serde_json::to_vec(&nodes).unwrap()).unwrap()
}

#[test]
fn top_joins_renumbered_graph_and_leaves_missing_fields_unknown() {
    let mut history = History::default();
    let samples = stats::parse_top(include_bytes!("fixtures/top-batch.txt")).unwrap();
    assert_eq!(samples.len(), 2);
    for (i, sample) in samples.iter().enumerate() {
        assert_eq!(history.record(&graph(i as u32 * 100, false), sample), None);
    }
    let driver = NodeKey::named("Driver");
    let results: Vec<_> = history.readings(&driver).collect();
    assert_eq!(results[0].xrun_delta, None);
    assert_eq!(results[1].xrun_delta, Some(2));
    assert_eq!(results[1].quantum_frames, Some(128));
    assert_eq!(results[1].sample_rate_hz, Some(48_000));
    assert_eq!(results[1].wait_ns, Some(2_500));
    assert_eq!(results[1].busy_ns, Some(200_000));
    assert_eq!(results[1].latency_seconds, None);
    let player = NodeKey::named("Playback Node");
    let row = history.readings(&player).next_back().unwrap();
    assert_eq!(row.driver.as_ref(), Some(&driver));
    assert_eq!(row.wait_ns, None);
    assert_eq!(row.busy_ns, Some(1_100_000));
    assert_eq!(row.latency_seconds, Some(64.0 / 48_000.0));
    let idle = NodeKey::named("Idle");
    let row = history.readings(&idle).next_back().unwrap();
    assert_eq!(
        (row.wait_ns, row.busy_ns, row.xrun_delta),
        (None, None, None)
    );
    assert_eq!((row.quantum_frames, row.sample_rate_hz), (None, None));
}

#[test]
fn profiler_attributes_only_observed_driver_cycles_and_handles_resets() {
    let samples = stats::parse_profiler(include_bytes!("fixtures/profiler.json-stream")).unwrap();
    assert_eq!(samples.len(), 4);
    let graph = graph(42, false);
    let mut history = History::default();
    let driver = NodeKey::named("Driver");
    let player = NodeKey::named("Playback Node");
    assert_eq!(history.record(&graph, &samples[0]), None);
    let attribution = history.record(&graph, &samples[1]).unwrap();
    assert_eq!(attribution.driver, driver);
    assert_eq!(attribution.cycle, 72);
    assert_eq!(attribution.xrun_delta, 1);
    assert_eq!(
        attribution.nodes_in_same_cycle,
        [driver.clone(), player.clone()]
    );
    let row = history.readings(&player).next_back().unwrap();
    assert_eq!((row.wait_ns, row.busy_ns), (Some(200), Some(600)));
    let row = history.readings(&driver).next_back().unwrap();
    assert_eq!(
        (row.quantum_frames, row.sample_rate_hz),
        (Some(128), Some(48_000))
    );
    assert_eq!(history.record(&graph, &samples[2]), None);
    let row = history.readings(&driver).next_back().unwrap();
    assert!(row.counter_reset);
    assert_eq!(
        (row.xrun_delta, row.wait_ns, row.sample_rate_hz),
        (None, None, None)
    );
    assert_eq!(history.record(&graph, &samples[3]), None);
    assert_eq!(
        history.readings(&driver).next_back().unwrap().xrun_delta,
        Some(2)
    );
}

#[test]
fn history_is_bounded_and_ambiguous_nodes_are_omitted() {
    let samples = stats::parse_top(include_bytes!("fixtures/top-batch.txt")).unwrap();
    let unambiguous = graph(42, false);
    let ambiguous = graph(42, true);
    let mut history = History::default();
    history.record(&unambiguous, &samples[0]);
    for _ in 0..HISTORY_SAMPLES {
        history.record(&ambiguous, &samples[1]);
    }
    let driver = NodeKey::named("Driver");
    assert_eq!(history.readings(&driver).count(), HISTORY_SAMPLES);
    assert_eq!(
        history.readings(&driver).next().unwrap().xrun_delta,
        Some(2)
    );
    assert_eq!(
        history.readings(&NodeKey::named("Playback Node")).count(),
        0
    );
}

#[test]
fn size_limit_matches_graph_parser() {
    let oversized = vec![b' '; MAX_DUMP_BYTES + 1];
    assert_eq!(
        stats::parse_profiler(&oversized).unwrap_err(),
        Error::TooLarge
    );
    assert_eq!(stats::parse_top(&oversized).unwrap_err(), Error::TooLarge);
}

#[test]
fn profiler_accepts_escaped_names_and_explains_invalid_json() {
    let name = r#"Driver "A" \ monitor"#;
    let graph = Graph::parse(
        &serde_json::to_vec(&json!([
            {"id":20,"type":"PipeWire:Interface:Node","info":{"props":{"node.name":name}}}
        ]))
        .unwrap(),
    )
    .unwrap();
    let escaped =
        stats::parse_profiler(include_bytes!("fixtures/profiler-escaped.json-stream")).unwrap();
    let mut history = History::default();
    history.record(&graph, &escaped[0]);
    assert_eq!(history.readings(&NodeKey::named(name)).count(), 1);
    let error = stats::parse_profiler(include_bytes!("fixtures/profiler-unescaped.json-stream"))
        .unwrap_err();
    assert!(error.to_string().contains("JSON-escape node names"));
}

#[test]
fn profiler_ignores_timestamps_from_a_previous_activation() {
    let samples =
        stats::parse_profiler(include_bytes!("fixtures/profiler-triggered.json-stream")).unwrap();
    let graph = graph(42, false);
    let mut history = History::default();
    history.record(&graph, &samples[0]);
    let player = NodeKey::named("Playback Node");
    let row = history.readings(&player).next_back().unwrap();
    assert_eq!((row.wait_ns, row.busy_ns), (None, None));
    let idle = NodeKey::named("Idle");
    let row = history.readings(&idle).next_back().unwrap();
    assert_eq!((row.wait_ns, row.busy_ns), (Some(100), None));
}

#[test]
fn top_timing_uses_the_recording_decimal_separator() {
    let input = std::str::from_utf8(include_bytes!("fixtures/top-batch.txt")).unwrap();
    let comma = input.replace("2.5us", "2,5us").replace("0.2ms", "0,2ms");
    let samples = stats::parse_top(comma.as_bytes()).unwrap();
    let mut history = History::default();
    history.record(&graph(42, false), &samples[0]);
    let driver = NodeKey::named("Driver");
    let row = history.readings(&driver).next_back().unwrap();
    assert_eq!((row.wait_ns, row.busy_ns), (Some(2500), Some(200_000)));
}

#[test]
fn profiler_keeps_driver_latency_separate_from_missing_clock_geometry() {
    let samples = stats::parse_profiler(include_bytes!(
        "fixtures/profiler-partial-clock.json-stream"
    ))
    .unwrap();
    let mut history = History::default();
    history.record(&graph(42, false), &samples[0]);
    let driver = NodeKey::named("Driver");
    let row = history.readings(&driver).next_back().unwrap();
    assert_eq!(row.latency_seconds, Some(64.0 / 48_000.0));
    assert_eq!(
        (row.quantum_frames, row.sample_rate_hz),
        (None, Some(48_000))
    );
    assert_eq!(row.cycle, Some(18));
}
