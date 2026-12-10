use proptest::prelude::*;
use xyn_trace::{
    DumpError, Graph, MAX_DUMP_BYTES,
    events::{EventError, Registry},
};

fn input() -> impl Strategy<Value = Vec<u8>> {
    prop_oneof![
        prop::collection::vec(any::<u8>(), 0..2048),
        prop::collection::vec(any::<u8>(), 0..512).prop_map(|raw| {
            let value = String::from_utf8_lossy(&raw);
            serde_json::to_vec(
                &serde_json::json!([{"id":0,"type":"PipeWire:Interface:Node",
                "info":{"props":{"node.name":value}}}]),
            )
            .unwrap()
        }),
    ]
}

fn cases() -> ProptestConfig {
    let mut config = ProptestConfig::with_source_file(file!());
    if std::env::var_os("PROPTEST_CASES").is_none() {
        config.cases = 32;
    }
    config
}

proptest! {
    #![proptest_config(cases())]
    #[test]
    fn dump_is_bounded_and_rejects_with_structured_errors(bytes in input()) {
        let measured = allocation_counter::measure(|| {
            match Graph::parse(&bytes) {
                Ok(graph) => assert!(graph.nodes().len() <= bytes.len()),
                Err(DumpError::Json { .. } | DumpError::Object { .. }) => {}
                Err(DumpError::TooLarge { .. }) => panic!("short input rejected as oversized"),
            }
        });
        prop_assert!(measured.bytes_max < 4 * 1024 * 1024);
    }

    #[test]
    fn event_log_is_bounded_and_reports_position(bytes in prop::collection::vec(any::<u8>(), 0..2048)) {
        let mut log = br#"{"event":"add","object":{"id":0,"type":"PipeWire:Interface:Node","info":{"props":{"node.name":"fixture"}}}}"#.to_vec();
        log.push(b'\n');
        log.extend(bytes);
        let measured = allocation_counter::measure(|| {
            match Registry::replay(&log, 4) {
                Ok(graph) => assert!(graph.pending() <= 4),
                Err(EventError::Json { line, .. } | EventError::Shape { line }) => assert!(line >= 2),
                Err(EventError::Duplicate(_) | EventError::Missing(_) | EventError::Graph(_)) => {}
                Err(EventError::TooLarge) => panic!("short log rejected as oversized"),
            }
        });
        prop_assert!(measured.bytes_max < 4 * 1024 * 1024);
    }
}

#[test]
fn oversized_trace_inputs_are_rejected_before_parsing() {
    let bytes = vec![b' '; MAX_DUMP_BYTES + 1];
    let memory = allocation_counter::measure(|| {
        assert_eq!(
            Graph::parse(&bytes),
            Err(DumpError::TooLarge {
                limit: MAX_DUMP_BYTES
            })
        );
        assert!(matches!(
            Registry::replay(&bytes, 4),
            Err(EventError::TooLarge)
        ));
    });
    assert_eq!(memory.count_total, 0);
}
