use proptest::prelude::*;
use serde_json::{Value, json};
use xyn_trace::{
    Graph, NodeKey,
    events::{Event, EventError, Registry, Warning},
};

const ENGINE: &[u8] = include_bytes!("fixtures/engine.json");
const ENGINE_EVENTS: &[u8] = include_bytes!("fixtures/engine-events.jsonl");
const SHARED: &[u8] = include_bytes!("fixtures/shared-player.json");
const SHARED_EVENTS: &[u8] = include_bytes!("fixtures/shared-player-events.jsonl");

fn records() -> Vec<Value> {
    serde_json::from_slice(ENGINE).unwrap()
}
fn id(value: &Value) -> u32 {
    value["id"].as_u64().unwrap() as u32
}

#[test]
fn logs_replay_to_the_same_graph_and_emit_matching_diffs() {
    for (dump, log) in [(ENGINE, ENGINE_EVENTS), (SHARED, SHARED_EVENTS)] {
        let expected = Graph::parse(dump).unwrap();
        let mut replay = Registry::replay(log, 16).unwrap();
        assert_eq!(replay.snapshot().unwrap(), expected);
        assert_eq!(replay.pending(), 0);
        assert_eq!(replay.dropped(), 0);
        let mut incremental = Registry::new(16);
        for raw in serde_json::from_slice::<Vec<Value>>(dump)
            .unwrap()
            .into_iter()
            .rev()
        {
            let before = incremental.snapshot().unwrap();
            let (_, diff) = incremental.apply_with_diff(Event::Add(raw)).unwrap();
            assert_eq!(diff, before.diff(&incremental.snapshot().unwrap()));
        }
        let mut info = replay
            .object(id(&serde_json::from_slice::<Vec<Value>>(dump).unwrap()[0]))
            .unwrap()
            .clone();
        let id = id(&info);
        info["info"]["props"]["node.description"] = json!("changed");
        let (_, diff) = replay
            .apply_with_diff(Event::Info {
                id,
                info: info["info"].clone(),
            })
            .unwrap();
        assert_eq!(diff, expected.diff(&replay.snapshot().unwrap()));
        assert_eq!(diff.nodes.changed.len(), 1);
    }
}

#[test]
fn removals_cascade_from_nodes_to_links_and_discard_pending_children() {
    let mut live = Registry::replay(ENGINE_EVENTS, 8).unwrap();
    let before = live.snapshot().unwrap();
    let (mut change, diff) = live.apply_with_diff(Event::Remove(40)).unwrap();
    change.removed.sort_unstable();
    assert_eq!(change.removed, [40, 42, 45, 46]);
    let after = live.snapshot().unwrap();
    assert!(after.links().is_empty());
    assert_eq!(before.diff(&after), diff);

    let mut pending = Registry::new(2);
    let values = records();
    for i in [6, 2] {
        pending.apply(Event::Add(values[i].clone())).unwrap();
    }
    let dropped = pending.apply(Event::Add(values[3].clone())).unwrap();
    assert_eq!(dropped.warnings, [Warning::PendingFull { id: 43 }]);
    let removed = pending.apply(Event::Remove(40)).unwrap();
    assert!(
        removed
            .warnings
            .contains(&Warning::ParentRemoved { id: 42 })
    );
    assert!(
        removed
            .warnings
            .contains(&Warning::ParentRemoved { id: 46 })
    );
    assert_eq!(pending.dropped(), 3);
    assert_eq!(pending.pending(), 0);
}

#[test]
fn format_changes_follow_through_to_ports_and_bad_logs_have_limits() {
    let mut live = Registry::replay(SHARED_EVENTS, 16).unwrap();
    let expected = live.snapshot().unwrap();
    let (_, diff) = live
        .apply_with_diff(Event::Param {
            id: 2,
            name: "Format".into(),
            values: json!([{"rate":44100}]),
        })
        .unwrap();
    assert_eq!(diff, expected.diff(&live.snapshot().unwrap()));
    assert_eq!(diff.ports.changed.len(), 1);
    assert_eq!(
        diff.ports.changed[0].node.name,
        NodeKey::named("player").name
    );
    assert!(matches!(
        Registry::replay(b"\n{!", 1),
        Err(EventError::Json { line: 2, .. })
    ));
    assert!(matches!(
        Registry::replay(&vec![b' '; xyn_trace::MAX_DUMP_BYTES + 1], 1),
        Err(EventError::TooLarge)
    ));
}

proptest! {
    #[test]
    fn permuted_additions_converge(priorities in prop::collection::vec(any::<u32>(), 7..=7)) {
        let mut rows: Vec<_> = priorities.into_iter().zip(records()).collect();
        rows.sort_by_key(|row| row.0);
        let mut live = Registry::new(7);
        for (_, row) in rows { live.apply(Event::Add(row)).unwrap(); }
        prop_assert_eq!(live.snapshot().unwrap(), Graph::parse(ENGINE).unwrap());
        prop_assert_eq!(live.dropped(), 0);
    }
}

#[test]
fn replay_ignores_updates_to_deliberately_discarded_objects() {
    let mut log = ENGINE_EVENTS.to_vec();
    // Reverse fixture order fills pending with the link and port 45, then drops port 44.
    log.extend_from_slice(br#"{"event":"info","id":44,"info":{}}"#);
    let mut registry = Registry::replay(&log, 2).unwrap();
    assert!(registry.overflowed() > 0);
    assert!(matches!(
        registry
            .apply(Event::Param {
                id: 44,
                name: "Format".into(),
                values: json!([])
            })
            .unwrap()
            .warnings
            .as_slice(),
        [Warning::DiscardedUpdate { id: 44 }]
    ));
    assert_eq!(
        registry.apply(Event::Info {
            id: 999,
            info: json!({})
        }),
        Err(EventError::Missing(999))
    );
}
