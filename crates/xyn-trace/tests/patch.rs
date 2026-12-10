use std::num::NonZeroU32;

use proptest::prelude::*;
use serde_json::json;
use xyn_trace::{
    Direction, Graph, LinkError, LinkKey, NodeKey, PortKey,
    patch::{
        ChannelError, ChannelMap, DestinationError, DestinationRefusal, DestinationStatus, Edit,
        LinkOptions, Operation, PlanError, SourceKind, StaleSnapshot,
    },
};

const PATCH: &[u8] = include_bytes!("fixtures/patch.json");

fn fixture() -> Graph {
    Graph::parse(PATCH).unwrap()
}

fn port(node: &str, name: &str, direction: Direction) -> PortKey {
    PortKey {
        node: NodeKey::named(node),
        direction,
        name: name.into(),
    }
}

fn route(output: &str, input: &str) -> LinkKey {
    LinkKey {
        output: port(output, "out", Direction::Output),
        input: port(input, "in", Direction::Input),
    }
}

fn add(link: LinkKey) -> Edit {
    add_with(link, LinkOptions::default())
}
fn add_with(link: LinkKey, options: LinkOptions) -> Edit {
    Edit::Add { link, options }
}

fn applied(graph: &Graph, edits: &[Edit]) -> Graph {
    let mut next = graph.clone();
    graph
        .plan_patch(edits)
        .unwrap()
        .apply_to(&mut next)
        .unwrap();
    next
}

#[test]
fn maps_channels_and_requires_explicit_downmix() {
    let graph = fixture();
    let mono_to_stereo = route("mono", "stereo");
    let stereo_to_mono = route("stereo", "mono");
    let reorder = route("surround", "stereo");
    for (key, options, map) in [
        (
            mono_to_stereo,
            LinkOptions::default(),
            ChannelMap::DuplicateMono,
        ),
        (
            stereo_to_mono.clone(),
            LinkOptions {
                allow_downmix: true,
                ..LinkOptions::default()
            },
            ChannelMap::AverageStereo,
        ),
        (
            reorder,
            LinkOptions::default(),
            ChannelMap::Direct(vec![1, 0]),
        ),
    ] {
        let next = applied(&graph, &[add_with(key.clone(), options)]);
        assert_eq!(next.links()[&key].channel_map, Some(map));
    }
    assert_eq!(
        graph.plan_patch(&[add(stereo_to_mono.clone())]),
        Err(PlanError::Channels {
            link: Box::new(stereo_to_mono),
            reason: ChannelError::DownmixRequired
        }),
    );
}

#[test]
fn errors_name_ports_and_channel_mismatches() {
    let graph = fixture();
    let target = |name| port("stereo", name, Direction::Input);
    let mut wrong_type = route("mono", "stereo");
    wrong_type.input = target("notes");
    let mut unknown_port = wrong_type.clone();
    unknown_port.input.name = "missing".into();
    let wrong_direction = LinkKey {
        output: route("mono", "stereo").input,
        input: route("stereo", "mono").output,
    };
    for (link, reason) in [
        (wrong_type, LinkError::MediaMismatch),
        (wrong_direction, LinkError::WrongDirection),
        (unknown_port, LinkError::UnknownPort),
    ] {
        assert_eq!(
            graph.plan_patch(&[add(link.clone())]),
            Err(PlanError::Route {
                link: Box::new(link),
                reason
            })
        );
    }
    let mut position = route("stereo", "surround");
    position.input.name = "different".into();
    let mut unknown_output = route("surround", "stereo");
    unknown_output.output.name = "opaque".into();
    let mut unknown_input = route("mono", "stereo");
    unknown_input.input = target("opaque");
    for (link, reason) in [
        (
            route("stereo", "surround"),
            ChannelError::CountMismatch {
                output: 2,
                input: 3,
            },
        ),
        (
            position,
            ChannelError::PositionMismatch {
                missing_at_output: "FC".into(),
            },
        ),
        (unknown_output, ChannelError::UnknownOutputLayout),
        (unknown_input, ChannelError::UnknownInputLayout),
    ] {
        assert_eq!(
            graph.plan_patch(&[add(link.clone())]),
            Err(PlanError::Channels {
                link: Box::new(link),
                reason
            })
        );
    }
}

#[test]
fn recall_consent_requires_the_same_full_stable_key() {
    let graph = fixture();
    let target = "xyn.recall.capture";
    for (name, kind) in [
        ("studio-mic", SourceKind::Microphone),
        ("call", SourceKind::Communication),
        ("stereo", SourceKind::Unknown),
    ] {
        let link = route(name, target);
        for consent in [
            None,
            Some(NodeKey::named("someone-else")),
            Some(NodeKey {
                object_path: Some("other-device".into()),
                ..NodeKey::named(name)
            }),
        ] {
            assert_eq!(
                graph.plan_patch(&[add_with(
                    link.clone(),
                    LinkOptions {
                        consent,
                        allow_downmix: true,
                        ..LinkOptions::default()
                    }
                )]),
                Err(PlanError::ConsentRequired {
                    link: Box::new(link.clone()),
                    source: kind
                }),
            );
        }
        let next = applied(
            &graph,
            &[add_with(
                link.clone(),
                LinkOptions {
                    consent: Some(link.output.node.clone()),
                    allow_downmix: true,
                    ..LinkOptions::default()
                },
            )],
        );
        assert!(next.links().contains_key(&link));
    }
    assert!(graph.plan_patch(&[add(route("mono", target))]).is_ok());
}

#[test]
fn rejects_feedback_with_an_ordered_path_unless_an_edge_has_delay() {
    let graph = fixture();
    let outbound = route("mono", "stereo");
    let returning = route("stereo", "mono");
    let downmix = LinkOptions {
        allow_downmix: true,
        ..LinkOptions::default()
    };
    let initial = applied(&graph, &[add(outbound.clone())]);
    assert_eq!(
        initial.plan_patch(&[add_with(returning.clone(), downmix.clone())]),
        Err(PlanError::InstantaneousCycle {
            path: vec![returning.clone(), outbound.clone()]
        }),
    );
    let options = LinkOptions {
        delay_frames: NonZeroU32::new(128),
        ..downmix.clone()
    };
    let delayed = applied(&initial, &[add_with(returning.clone(), options)]);
    assert_eq!(
        delayed.links()[&returning].delay_frames,
        NonZeroU32::new(128)
    );
    assert!(delayed.plan_patch(&[]).is_ok());

    let delayed_base = applied(
        &graph,
        &[add_with(
            outbound.clone(),
            LinkOptions {
                delay_frames: NonZeroU32::new(1),
                ..LinkOptions::default()
            },
        )],
    );
    assert!(
        delayed_base
            .plan_patch(&[add_with(returning, downmix)])
            .is_ok()
    );
    let self_link = route("mono", "mono");
    assert_eq!(
        graph.plan_patch(&[add(self_link.clone())]),
        Err(PlanError::InstantaneousCycle {
            path: vec![self_link]
        })
    );
}

#[test]
fn atomic_ordered_plan_matches_diff_and_ignores_existing_adds() {
    let empty = fixture();
    let previous = route("mono", "stereo");
    let next_link = route("stereo", "mono");
    let base = applied(&empty, &[add(previous.clone())]);
    let addition = add_with(
        next_link.clone(),
        LinkOptions {
            allow_downmix: true,
            ..LinkOptions::default()
        },
    );
    let removal = Edit::Remove(previous.clone());
    let batch = [addition.clone(), removal.clone()];
    let snapshot = base.clone();
    let plan = base.plan_patch(&batch).unwrap();
    assert_eq!(base.plan_patch(&[removal, addition]).unwrap(), plan);
    assert!(
        matches!(plan.operations(), [Operation::Remove(old), Operation::Add { link, .. }]
        if old == &previous && link == &next_link)
    );
    let mut edited = base.clone();
    plan.apply_to(&mut edited).unwrap();
    let diff = base.diff(&edited);
    assert_eq!(
        diff.links.removed.as_slice(),
        std::slice::from_ref(&previous)
    );
    assert_eq!(diff.links.added, [next_link]);
    assert!(diff.links.changed.is_empty());
    assert!(
        diff.nodes.added.is_empty()
            && diff.nodes.removed.is_empty()
            && diff.nodes.changed.is_empty()
    );
    assert!(
        diff.ports.added.is_empty()
            && diff.ports.removed.is_empty()
            && diff.ports.changed.is_empty()
    );
    assert_eq!(plan.apply_to(&mut edited), Err(StaleSnapshot));

    assert!(
        base.plan_patch(&[add(previous)])
            .unwrap()
            .operations()
            .is_empty()
    );
    let mut bad_batch = batch.to_vec();
    bad_batch.push(add(route("call", "xyn.recall.capture")));
    assert!(matches!(
        base.plan_patch(&bad_batch),
        Err(PlanError::ConsentRequired { .. })
    ));
    assert_eq!(base, snapshot);

    let conflicting = route("mono", "stereo");
    assert_eq!(
        empty.plan_patch(&[
            add(conflicting.clone()),
            add_with(
                conflicting.clone(),
                LinkOptions {
                    delay_frames: NonZeroU32::new(2),
                    ..LinkOptions::default()
                }
            )
        ]),
        Err(PlanError::ConflictingAdd {
            link: Box::new(conflicting)
        })
    );
}

const NAMES: [&str; 5] = ["a", "b", "c", "d", "e"];

fn mock_graph(initial: &[(usize, usize)]) -> Graph {
    let mut objects = Vec::new();
    for (i, name) in NAMES.iter().enumerate() {
        objects.push(
            json!({"id":i,"type":"PipeWire:Interface:Node","info":{"props":{"node.name":name}}}),
        );
        for (offset, direction, port_name) in [(10, "output", "out"), (20, "input", "in")] {
            objects.push(json!({"id":i+offset,"type":"PipeWire:Interface:Port","info":{
                "direction":direction,"props":{"port.name":port_name,"node.id":i,"media.type":"Audio","audio.channel":"MONO"}
            }}));
        }
    }
    for (i, &(a, b)) in initial.iter().enumerate() {
        objects.push(json!({"id":i+30,"type":"PipeWire:Interface:Link","info":{
            "output-port-id":a+10,"input-port-id":b+20
        }}));
    }
    Graph::parse(&serde_json::to_vec(&objects).unwrap()).unwrap()
}

fn acyclic<'a>(edges: impl Iterator<Item = (&'a LinkKey, Option<NonZeroU32>)>) -> bool {
    // Independent transitive closure over the instantaneous links.
    let mut paths = [[false; NAMES.len()]; NAMES.len()];
    let index = |key: &NodeKey| {
        NAMES
            .iter()
            .position(|&name| key.name.as_deref() == Some(name))
            .unwrap()
    };
    for (link, delay) in edges {
        if delay.is_none() {
            paths[index(&link.output.node)][index(&link.input.node)] = true;
        }
    }
    for via in 0..paths.len() {
        for from in 0..paths.len() {
            for to in 0..paths.len() {
                paths[from][to] |= paths[from][via] && paths[via][to];
            }
        }
    }
    !(0..paths.len()).any(|node| paths[node][node])
}

proptest! {
    #[test]
    fn accepted_plans_never_leave_instantaneous_cycles(
        initial in prop::collection::btree_set((0usize..5, 0usize..5), 0..12),
        remove in prop::collection::btree_set((0usize..5, 0usize..5), 0..12),
        additions in prop::collection::btree_map((0usize..5, 0usize..5), any::<bool>(), 0..12),
    ) {
        let initial = initial.into_iter().collect::<Vec<_>>();
        let base = mock_graph(&initial);
        let mut edits = remove.iter().map(|&(a,b)| Edit::Remove(route(NAMES[a],NAMES[b]))).collect::<Vec<_>>();
        edits.extend(additions.iter().map(|(&(a,b), &delay)| add_with(route(NAMES[a],NAMES[b]),
            LinkOptions { delay_frames: NonZeroU32::new(u32::from(delay)), ..LinkOptions::default() })));

        let mut expected = initial.into_iter().filter(|pair| !remove.contains(pair))
            .map(|(a,b)| (route(NAMES[a], NAMES[b]), None))
            .collect::<std::collections::BTreeMap<_,_>>();
        for ((a,b), delay) in additions {
            expected.entry(route(NAMES[a], NAMES[b])).or_insert(NonZeroU32::new(u32::from(delay)));
        }

        match base.plan_patch(&edits) {
            Ok(plan) => {
                let mut target = base.clone();
                plan.apply_to(&mut target).unwrap();
                prop_assert!(acyclic(target.links().iter().map(|(key, link)| (key, link.delay_frames))));
                let delays = |graph: &Graph| graph.links().iter().map(|(key, link)| (key.clone(), link.delay_frames))
                    .collect::<std::collections::BTreeMap<_, _>>();
                prop_assert_eq!(delays(&target), expected);
            }
            Err(PlanError::InstantaneousCycle { path }) => {
                prop_assert!(!acyclic(expected.iter().map(|(key, &delay)| (key, delay))));
                prop_assert!(!path.is_empty());
                for (edge, next) in path.iter().zip(path.iter().cycle().skip(1)) {
                    prop_assert_eq!(&edge.input.node, &next.output.node);
                    prop_assert_eq!(expected[edge], None);
                }
            }
            Err(other) => prop_assert!(false, "unexpected failure: {other:?}"),
        }
    }
}

#[test]
fn dump_metadata_cannot_claim_a_validated_feedback_delay() {
    let mut objects: Vec<serde_json::Value> = serde_json::from_slice(PATCH).unwrap();
    objects.push(json!({
        "id": 50,
        "type": "PipeWire:Interface:Link",
        "info": {"output-port-id": 10, "input-port-id": 11, "props": {"xyn.delay.frames": 128}}
    }));
    let graph = Graph::parse(&serde_json::to_vec(&objects).unwrap()).unwrap();
    let key = route("mono", "mono");
    assert_eq!(graph.links()[&key].delay_frames, None);
    assert_eq!(
        graph.plan_patch(&[]),
        Err(PlanError::InstantaneousCycle { path: vec![key] })
    );
}

#[test]
fn negotiated_positions_ignore_stale_declared_channel_count() {
    let mut values: Vec<serde_json::Value> = serde_json::from_slice(PATCH).unwrap();
    let port = values.iter_mut().find(|row| row["id"] == 22).unwrap();
    port["info"]["props"]["audio.channels"] = json!(1);
    port["info"]["params"]["Format"] = json!([{"position":["FL","FR"]},{"channels":1}]);
    let graph = Graph::parse(&serde_json::to_vec(&values).unwrap()).unwrap();
    let route = route("surround", "stereo");
    let result = applied(&graph, &[add(route.clone())]);
    assert_eq!(
        result.links()[&route].channel_map,
        Some(ChannelMap::Direct(vec![1, 0]))
    );
}

#[test]
fn destinations_show_route_and_consent_requirements() {
    let graph = fixture();
    let mono_out = port("mono", "out", Direction::Output);
    let stereo_out = port("stereo", "out", Direction::Output);
    let stereo_in = port("stereo", "in", Direction::Input);
    let mono_in = port("mono", "in", Direction::Input);
    let recall = port("xyn.recall.capture", "in", Direction::Input);
    let graph = applied(&graph, &[add(route("mono", "stereo"))]);
    let destinations = |source: &PortKey, options| {
        graph
            .patch_destinations(source, &options)
            .unwrap()
            .into_iter()
            .map(|candidate| (candidate.port, candidate.status))
            .collect::<std::collections::BTreeMap<_, _>>()
    };
    let stereo = destinations(&stereo_out, LinkOptions::default());
    assert_eq!(stereo[&stereo_in], DestinationStatus::NeedsDelay);
    assert_eq!(
        stereo[&mono_in],
        DestinationStatus::Refused(DestinationRefusal::Channels(ChannelError::DownmixRequired))
    );
    assert_eq!(
        stereo[&recall],
        DestinationStatus::NeedsConsent(SourceKind::Unknown)
    );
    assert_eq!(
        stereo[&mono_out],
        DestinationStatus::Refused(DestinationRefusal::Route(LinkError::WrongDirection))
    );
    assert_eq!(
        stereo[&port("stereo", "notes", Direction::Input)],
        DestinationStatus::Refused(DestinationRefusal::Route(LinkError::MediaMismatch))
    );
    let mono = destinations(&mono_out, LinkOptions::default());
    assert_eq!(mono[&recall], DestinationStatus::Allowed);
    assert_eq!(
        mono[&stereo_in],
        DestinationStatus::Refused(DestinationRefusal::Route(LinkError::AlreadyLinked))
    );

    let downmix = LinkOptions {
        allow_downmix: true,
        consent: Some(stereo_out.node.clone()),
        ..LinkOptions::default()
    };
    let immediate = destinations(&stereo_out, downmix.clone());
    assert_eq!(immediate[&recall], DestinationStatus::Allowed);
    assert_eq!(immediate[&mono_in], DestinationStatus::NeedsDelay);
    let delayed = destinations(
        &stereo_out,
        LinkOptions {
            delay_frames: NonZeroU32::new(16),
            ..downmix
        },
    );
    assert_eq!(delayed[&mono_in], DestinationStatus::Allowed);
    assert_eq!(delayed[&stereo_in], DestinationStatus::Allowed);
    assert_eq!(
        mock_graph(&[(0, 1), (1, 0)]).patch_destinations(
            &port("e", "out", Direction::Output),
            &LinkOptions::default()
        ),
        Err(DestinationError::ExistingCycle {
            path: vec![route("b", "a"), route("a", "b")]
        })
    );
}

proptest! {
    #[test]
    fn destinations_agree_with_the_single_edit_planner(
        initial in prop::collection::btree_set((0usize..5, 0usize..5), 0..16),
        delay in any::<bool>(),
    ) {
        let links = initial.into_iter().filter(|&(a, b)| a < b).collect::<Vec<_>>();
        let graph = mock_graph(&links);
        let options = LinkOptions { delay_frames: NonZeroU32::new(u32::from(delay)), ..LinkOptions::default() };
        for name in NAMES {
            let output = port(name, "out", Direction::Output);
            let destinations = graph.patch_destinations(&output, &options).unwrap();
            prop_assert_eq!(destinations.len(), graph.ports().len());
            for destination in destinations {
                let link = LinkKey { output: output.clone(), input: destination.port };
                let result = graph.plan_patch(&[add_with(link, options.clone())]);
                let expected = match result {
                    Ok(plan) if plan.operations().is_empty() => DestinationStatus::Refused(DestinationRefusal::Route(LinkError::AlreadyLinked)),
                    Ok(_) => DestinationStatus::Allowed,
                    Err(PlanError::Route { reason, .. }) => DestinationStatus::Refused(DestinationRefusal::Route(reason)),
                    Err(PlanError::Channels { reason, .. }) => DestinationStatus::Refused(DestinationRefusal::Channels(reason)),
                    Err(PlanError::ConsentRequired { source, .. }) => DestinationStatus::NeedsConsent(source),
                    Err(PlanError::InstantaneousCycle { .. }) => DestinationStatus::NeedsDelay,
                    Err(other) => return Err(TestCaseError::fail(format!("unexpected planner result: {other:?}"))),
                };
                prop_assert_eq!(destination.status, expected);
            }
        }
    }
}
