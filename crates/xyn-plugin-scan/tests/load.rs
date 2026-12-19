use std::{fs, os::unix::fs::symlink, path::Path};

use xyn_plugin_scan::{
    Failure, Format, PortDirection, PortKind,
    discovery::{Limits, discover_installation},
    load::{
        LoadRefusal, LoadRegistry, MAX_PLUGIN_STATE_BYTES, SelectedPlugin, StateRefusal, load_plan,
        load_selected, validate_state,
    },
    paths::{Environment, SearchPaths},
    registry::{Entry, Registry},
    state::{Entry as SavedEntry, SavedStatus, Snapshot},
};

const PLUGIN: &str = "org.xyn.fixture";

fn roots(path: &Path, store: &Path) -> SearchPaths {
    SearchPaths::resolve(
        &Environment {
            clap_path: Some(path.as_os_str().into()),
            ..Default::default()
        },
        store,
    )
    .unwrap()
}

fn scanned_registry(paths: &SearchPaths) -> Registry {
    let result = discover_installation(paths, Limits::default()).unwrap();
    assert_eq!(result.candidates.len(), 1);
    let item = result.candidates.into_iter().next().unwrap();
    Registry { entries: vec![Entry {
        path: item.path,
        hash: item.hash,
        manifest: serde_json::from_str(r#"{
            "vendor":"Xyn","name":"Fixture","format":"CLAP","uid":"org.xyn.fixture","version":"1",
            "parameters":[],
            "ports":[{"id":"1","name":"Output","direction":"output","kind":{"type":"audio","channels":2}}]
        }"#).unwrap(),
    }] }
}

struct Fixture {
    _root: tempfile::TempDir,
    paths: SearchPaths,
    registry: Registry,
    state: Snapshot,
}

impl Fixture {
    fn new() -> Self {
        let root = tempfile::tempdir().unwrap();
        let scan = root.path().join("scan");
        fs::create_dir(&scan).unwrap();
        fs::write(scan.join("fixture.clap"), b"synthetic CLAP module").unwrap();
        let paths = roots(&scan, &root.path().join("store"));
        let registry = scanned_registry(&paths);
        Self {
            _root: root,
            paths,
            registry,
            state: Snapshot::default(),
        }
    }

    fn view(&self) -> LoadRegistry<'_> {
        LoadRegistry::new(&self.registry, &self.paths, &self.state)
    }
}

#[test]
fn verified_load_plan_keeps_the_class_path_and_declared_ports() {
    let fixture = Fixture::new();
    let plan = load_plan(&fixture.view(), PLUGIN).unwrap();
    assert_eq!(
        plan.path().file_name(),
        Some(std::ffi::OsStr::new("fixture.clap"))
    );
    assert_ne!(plan.path(), fixture.registry.entries[0].path);
    assert_eq!(fs::read(plan.path()).unwrap(), b"synthetic CLAP module");
    assert_eq!(plan.format(), Format::Clap);
    assert_eq!(plan.class_id(), PLUGIN);
    assert_eq!(plan.ports().len(), 1);
    assert_eq!(plan.ports()[0].direction, PortDirection::Output);
    assert_eq!(plan.ports()[0].kind, PortKind::Audio { channels: 2 });
}

#[test]
fn staged_module_survives_replacement_of_the_installed_file() {
    let fixture = Fixture::new();
    let installed = &fixture.registry.entries[0].path;
    let plan = load_plan(&fixture.view(), PLUGIN).unwrap();
    let staged = plan.path().to_owned();
    let replacement = installed.with_extension("update");
    fs::write(&replacement, b"new installation").unwrap();
    fs::rename(&replacement, installed).unwrap();

    assert_eq!(fs::read(&staged).unwrap(), b"synthetic CLAP module");
    assert_eq!(fs::read(installed).unwrap(), b"new installation");
    drop(plan);
    assert!(!staged.exists());
}

#[test]
fn exact_selection_resolves_duplicate_classes_and_refuses_stale_locations() {
    let mut fixture = Fixture::new();
    let mut second = fixture.registry.entries[0].clone();
    second.path.set_file_name("second.clap");
    fs::copy(&fixture.registry.entries[0].path, &second.path).unwrap();
    fixture.registry.entries.push(second.clone());
    let path = second.path.clone();
    let selected = SelectedPlugin {
        plugin_id: PLUGIN,
        format: Format::Clap,
        path: &path,
        sha256: second.hash,
        quarantined: false,
    };

    let plan = load_selected(&fixture.view(), selected).unwrap();
    assert_eq!(plan.path().file_name(), path.file_name());
    assert_eq!(
        load_selected(
            &fixture.view(),
            SelectedPlugin {
                quarantined: true,
                ..selected
            }
        )
        .unwrap_err(),
        LoadRefusal::Quarantined
    );
    for stale in [
        SelectedPlugin {
            path: Path::new("/missing.clap"),
            ..selected
        },
        SelectedPlugin {
            sha256: [0; 32],
            ..selected
        },
        SelectedPlugin {
            format: Format::Lv2,
            ..selected
        },
        SelectedPlugin {
            plugin_id: "other.class",
            ..selected
        },
    ] {
        assert_eq!(
            load_selected(&fixture.view(), stale).unwrap_err(),
            LoadRefusal::SelectionChanged
        );
    }
    fixture.registry.entries.pop();
    assert_eq!(
        load_selected(&fixture.view(), selected).unwrap_err(),
        LoadRefusal::SelectionChanged
    );
}

#[test]
fn load_uses_the_configured_discovery_file_limit() {
    let fixture = Fixture::new();
    let mut limits = Limits {
        max_file_bytes: 21,
        ..Limits::default()
    };
    let discovered = discover_installation(&fixture.paths, limits).unwrap();
    assert_eq!(discovered.candidates.len(), 1);
    assert!(load_plan(&fixture.view().with_inspection_limits(limits), PLUGIN).is_ok());

    limits.max_file_bytes -= 1;
    let discovered = discover_installation(&fixture.paths, limits).unwrap();
    assert!(discovered.candidates.is_empty());
    assert_eq!(
        load_plan(&fixture.view().with_inspection_limits(limits), PLUGIN).unwrap_err(),
        LoadRefusal::TooLarge
    );
}

#[test]
fn rejects_changed_oversized_and_unsupported_modules() {
    let mut fixture = Fixture::new();
    let module = &fixture.registry.entries[0].path;
    fs::write(module, b"replaced").unwrap();
    assert_eq!(
        load_plan(&fixture.view(), PLUGIN).unwrap_err(),
        LoadRefusal::Changed
    );
    fs::File::options()
        .write(true)
        .open(module)
        .unwrap()
        .set_len(Limits::default().max_file_bytes + 1)
        .unwrap();
    assert_eq!(
        load_plan(&fixture.view(), PLUGIN).unwrap_err(),
        LoadRefusal::TooLarge
    );
    fixture.registry.entries[0].manifest.format = Format::Lv2;
    assert_eq!(
        load_plan(&fixture.view(), PLUGIN).unwrap_err(),
        LoadRefusal::UnsupportedFormat(Format::Lv2)
    );
    assert_eq!(
        load_plan(&fixture.view(), "missing").unwrap_err(),
        LoadRefusal::UnknownPlugin
    );
}

#[test]
fn rejects_quarantine_for_the_scanned_identity() {
    let mut fixture = Fixture::new();
    let entry = &fixture.registry.entries[0];
    fixture.state.entries.push(SavedEntry {
        path: entry.path.clone(),
        hash: entry.hash,
        state: SavedStatus::Quarantined {
            attempts: 1,
            reason: Failure::Timeout,
        },
    });
    assert_eq!(
        load_plan(&fixture.view(), PLUGIN).unwrap_err(),
        LoadRefusal::Quarantined
    );
    fixture.state.entries[0].hash = [0; 32];
    assert!(load_plan(&fixture.view(), PLUGIN).is_ok());
}

#[test]
fn rejects_symlink_escaping_scanned_roots_even_if_bytes_match() {
    let fixture = Fixture::new();
    let module = &fixture.registry.entries[0].path;
    let outside = fixture._root.path().join("outside.clap");
    fs::rename(module, &outside).unwrap();
    symlink(outside, module).unwrap();
    assert_eq!(
        load_plan(&fixture.view(), PLUGIN).unwrap_err(),
        LoadRefusal::OutsideSearchRoots
    );
}

#[test]
fn admits_only_store_targets_found_during_discovery() {
    let root = tempfile::tempdir().unwrap();
    let scan = root.path().join("profile");
    let store = root.path().join("store");
    fs::create_dir(&scan).unwrap();
    fs::create_dir(&store).unwrap();
    let module = store.join("fixture.clap");
    fs::write(&module, b"synthetic CLAP module").unwrap();
    let alias = scan.join("fixture.clap");
    symlink(&module, &alias).unwrap();
    let paths = roots(&scan, &store);
    let registry = scanned_registry(&paths);
    let state = Snapshot::default();
    let view = || LoadRegistry::new(&registry, &paths, &state);
    assert_eq!(
        load_plan(&view(), PLUGIN).unwrap_err(),
        LoadRefusal::OutsideSearchRoots
    );
    let discovered = discover_installation(&paths, Limits::default()).unwrap();
    let plan = load_plan(&view().with_discovery(&discovered), PLUGIN).unwrap();
    assert_eq!(fs::read(plan.path()).unwrap(), fs::read(&module).unwrap());
    let other_profile = root.path().join("other-profile");
    fs::create_dir(&other_profile).unwrap();
    let other_paths = roots(&other_profile, &store);
    let other_view = LoadRegistry::new(&registry, &other_paths, &state);
    assert_eq!(
        load_plan(&other_view.with_discovery(&discovered), PLUGIN).unwrap_err(),
        LoadRefusal::OutsideSearchRoots
    );
    fs::remove_file(&alias).unwrap();
    let mut refreshed = discover_installation(&paths, Limits::default()).unwrap();
    refreshed.candidates.extend(discovered.candidates);
    assert_eq!(
        load_plan(&view().with_discovery(&refreshed), PLUGIN).unwrap_err(),
        LoadRefusal::OutsideSearchRoots
    );
}

fn blob(id: &str) -> Vec<u8> {
    let mut blob = b"XYNSTATE\x01".to_vec();
    blob.extend_from_slice(&u16::try_from(id.len()).unwrap().to_le_bytes());
    blob.extend_from_slice(id.as_bytes());
    blob.extend_from_slice(b"opaque payload");
    blob
}

#[test]
fn rejects_oversized_wrong_plugin_and_truncated_state() {
    let fixture = Fixture::new();
    let plan = load_plan(&fixture.view(), PLUGIN).unwrap();
    let mut valid = blob(PLUGIN);
    assert_eq!(validate_state(&plan, &valid), Ok(()));
    assert_eq!(
        validate_state(&plan, &blob("org.xyn.other")),
        Err(StateRefusal::WrongPlugin)
    );
    assert_eq!(
        validate_state(&plan, &valid[..12]),
        Err(StateRefusal::Malformed)
    );
    valid[8] = 2;
    assert_eq!(
        validate_state(&plan, &valid),
        Err(StateRefusal::UnsupportedVersion(2))
    );
    valid.resize(MAX_PLUGIN_STATE_BYTES + 1, 0);
    assert_eq!(validate_state(&plan, &valid), Err(StateRefusal::TooLarge));
}

#[test]
fn legacy_manifest_stays_loadable_and_duplicate_ids_require_disambiguation() {
    let mut fixture = Fixture::new();
    fixture.registry.entries[0].manifest = serde_json::from_str(
        r#"{"vendor":"Xyn","name":"Fixture","format":"CLAP","uid":"org.xyn.fixture","version":"1","parameters":[]}"#,
    ).unwrap();
    assert!(
        load_plan(&fixture.view(), PLUGIN)
            .unwrap()
            .ports()
            .is_empty()
    );
    let mut duplicate = fixture.registry.entries[0].clone();
    duplicate.path.set_file_name("another.clap");
    fixture.registry.entries.push(duplicate);
    assert_eq!(
        load_plan(&fixture.view(), PLUGIN).unwrap_err(),
        LoadRefusal::AmbiguousPlugin
    );
}
