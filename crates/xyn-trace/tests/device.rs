use serde_json::{Value, json};
use xyn_trace::{
    device::{Decision, DeviceKey, DevicePolicy, DisruptiveChange, HardwareId, Reason, Transport},
    events::{Event, Registry},
};

fn device(id: u32, serial: Option<&str>, bus: &str) -> Event {
    Event::Add(
        json!({"id":id,"type":"PipeWire:Interface:Device","info":{"props":{
            "device.name":"fixture-interface","device.serial":serial,"device.bus-path":bus,
            "device.vendor.id":"synthetic","device.product.id":"stereo","device.profile.name":"duplex"
        }}}),
    )
}

fn setup() -> Registry {
    let mut live = Registry::new(8);
    live.apply(device(50, Some("unit-A"), "usb:A")).unwrap();
    let mut rows: Vec<Value> =
        serde_json::from_slice(include_bytes!("fixtures/engine.json")).unwrap();
    rows[1]["info"]["props"]["device.id"] = json!(50);
    for row in rows {
        live.apply(Event::Add(row)).unwrap();
    }
    live
}

fn bind_returning_device(live: &mut Registry, id: u32) {
    let mut info = live.object(41).unwrap()["info"].clone();
    info["props"]["device.id"] = json!(id);
    live.apply(Event::Info { id: 41, info }).unwrap();
}

fn key(hardware: HardwareId) -> DeviceKey {
    DeviceKey {
        hardware,
        vendor: Some("synthetic".into()),
        product: Some("stereo".into()),
        profile: Some("duplex".into()),
    }
}

fn observe(policy: &mut DevicePolicy, live: &Registry, transport: Transport) -> Vec<Decision> {
    policy.observe(live, &live.snapshot().unwrap(), transport)
}

#[test]
fn unplug_holds_output_even_during_recording_and_defers_disruption() {
    for transport in [Transport::Playing, Transport::Recording] {
        let mut live = setup();
        let mut policy = DevicePolicy::default();
        assert!(observe(&mut policy, &live, transport).is_empty());
        live.apply(Event::Remove(50)).unwrap();
        let decisions = observe(&mut policy, &live, transport);
        assert!(
            matches!(&decisions[0], Decision::HoldOutput { outputs, streams, .. } if outputs.len()==1 && streams.len()==2)
        );
        assert_eq!(
            decisions.len(),
            if transport == Transport::Recording {
                2
            } else {
                1
            }
        );
        if transport == Transport::Recording {
            assert!(matches!(
                decisions[1],
                Decision::Deferred {
                    change: DisruptiveChange::ReconfigureRoutes,
                    reason: Reason::Recording,
                    ..
                }
            ));
        }
    }
}

#[test]
fn same_device_returns_with_opt_in_restore_or_consent_and_flapping_is_idempotent() {
    for auto in [false, true] {
        let mut live = setup();
        let mut policy = DevicePolicy::default();
        policy.set_auto_restore(key(HardwareId::Serial("unit-A".into())), auto);
        observe(&mut policy, &live, Transport::Playing);
        live.apply(Event::Remove(50)).unwrap();
        observe(&mut policy, &live, Transport::Playing);
        live.apply(Event::Remove(46)).unwrap();
        for id in [51, 52] {
            live.apply(device(id, Some("unit-A"), "usb:moved")).unwrap();
            assert!(observe(&mut policy, &live, Transport::Playing).is_empty());
            bind_returning_device(&mut live, id);
            let decisions = observe(&mut policy, &live, Transport::Playing);
            assert!(
                matches!(decisions.as_slice(), [Decision::Restore { routes, .. }] if auto && routes.len()==1)
                    || matches!(decisions.as_slice(), [Decision::ConsentRequired { routes, device, previous }] if !auto && routes.len()==1 && device==previous)
            );
            assert!(observe(&mut policy, &live, Transport::Playing).is_empty());
            live.apply(Event::Remove(id)).unwrap();
            observe(&mut policy, &live, Transport::Playing);
        }
    }
}

#[test]
fn look_alikes_on_other_buses_never_inherit_auto_restore() {
    let mut live = setup();
    let mut policy = DevicePolicy::default();
    policy.set_auto_restore(key(HardwareId::Serial("unit-A".into())), true);
    observe(&mut policy, &live, Transport::Idle);
    live.apply(Event::Remove(50)).unwrap();
    observe(&mut policy, &live, Transport::Idle);
    for (id, bus) in [(51, "usb:B"), (52, "usb:C")] {
        live.apply(device(id, None, bus)).unwrap();
        assert!(observe(&mut policy, &live, Transport::Idle).is_empty());
        bind_returning_device(&mut live, id);
        live.apply(Event::Remove(46)).unwrap();
        assert!(
            matches!(observe(&mut policy, &live, Transport::Idle).as_slice(),
            [Decision::ConsentRequired { device, previous, routes }] if device.hardware == HardwareId::BusPath(bus.into())
                && previous.hardware == HardwareId::Serial("unit-A".into()) && routes.len() == 1)
        );
    }
    let original = key(HardwareId::Serial("unit-A".into()));
    assert!(matches!(
        DevicePolicy::configure(
            original.clone(),
            DisruptiveChange::SampleRate(44100),
            Transport::Recording
        ),
        Decision::Deferred {
            reason: Reason::Recording,
            ..
        }
    ));
    assert!(matches!(
        DevicePolicy::configure(
            original,
            DisruptiveChange::BufferFrames(256),
            Transport::Playing
        ),
        Decision::Configure { .. }
    ));
}

#[test]
fn teardown_order_preserves_routes_and_restore_waits_for_ports() {
    for order in [[46, 41], [41, 46]] {
        let mut live = setup();
        let mut policy = DevicePolicy::default();
        policy.set_auto_restore(key(HardwareId::Serial("unit-A".into())), true);
        observe(&mut policy, &live, Transport::Idle);
        for id in order {
            live.apply(Event::Remove(id)).unwrap();
            observe(&mut policy, &live, Transport::Idle);
        }
        live.apply(Event::Remove(50)).unwrap();
        assert!(
            matches!(observe(&mut policy,&live,Transport::Idle).as_slice(),
            [Decision::HoldOutput {outputs,..}] if outputs.len()==1)
        );
        live.apply(device(51, Some("unit-A"), "usb:A")).unwrap();
        assert!(observe(&mut policy, &live, Transport::Idle).is_empty());
        let rows: Vec<Value> =
            serde_json::from_slice(include_bytes!("fixtures/engine.json")).unwrap();
        let mut node = rows[1].clone();
        node["info"]["props"]["device.id"] = json!(51);
        live.apply(Event::Add(node)).unwrap();
        assert!(observe(&mut policy, &live, Transport::Idle).is_empty());
        live.apply(Event::Add(rows[3].clone())).unwrap();
        assert!(
            matches!(observe(&mut policy,&live,Transport::Idle).as_slice(),[Decision::Restore {routes,..}] if routes.len()==1)
        );
        assert!(observe(&mut policy, &live, Transport::Idle).is_empty());
    }
}

#[test]
fn explicit_user_patch_unlink_is_not_restored_after_unplug() {
    use xyn_trace::patch::Edit;
    let mut live = setup();
    let mut policy = DevicePolicy::default();
    policy.set_auto_restore(key(HardwareId::Serial("unit-A".into())), true);
    observe(&mut policy, &live, Transport::Idle);
    let before = live.snapshot().unwrap();
    let mut graph = before.clone();
    let link = before.links().keys().next().unwrap().clone();
    let plan = before.plan_patch(&[Edit::Remove(link)]).unwrap();
    policy.apply_user_patch(&plan, &mut graph).unwrap();
    live.apply(Event::Remove(46)).unwrap();
    observe(&mut policy, &live, Transport::Idle);
    live.apply(Event::Remove(50)).unwrap();
    observe(&mut policy, &live, Transport::Idle);
    live.apply(device(51, Some("unit-A"), "usb:A")).unwrap();
    bind_returning_device(&mut live, 51);
    assert!(observe(&mut policy, &live, Transport::Idle).is_empty());
}
