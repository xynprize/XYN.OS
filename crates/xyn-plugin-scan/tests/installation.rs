use std::{ffi::OsString, fs, os::unix::fs::symlink, path::PathBuf};
use xyn_plugin_scan::{
    Format,
    discovery::{Limits, discover_installation},
    paths::{Environment, SearchPaths},
};

#[test]
fn ordered_roots_deduplicate_profiles_and_only_follow_store_entries() {
    let fixture = tempfile::tempdir().unwrap();
    let root = fixture.path();
    let store = root.join("store");
    let profile = store.join("env");
    let home = root.join("home");
    let explicit = root.join("overrides");
    for path in [
        profile.join("lib/clap"),
        profile.join("lib/lv2"),
        profile.join("lib/vst3"),
        home.join(".clap"),
        explicit.clone(),
    ] {
        fs::create_dir_all(path).unwrap();
    }
    let profile_link = root.join("profile");
    symlink(&profile, &profile_link).unwrap();
    let alias = root.join("override-alias");
    symlink(&explicit, &alias).unwrap();
    let real_clap = store.join("plugin/clap/real.clap");
    fs::create_dir_all(real_clap.parent().unwrap()).unwrap();
    fs::write(&real_clap, b"CLAP fixture").unwrap();
    symlink(&real_clap, profile.join("lib/clap/one.clap")).unwrap();
    symlink(&real_clap, profile.join("lib/clap/two.clap")).unwrap();
    let lv2 = store.join("bundle/fixture.lv2");
    fs::create_dir_all(&lv2).unwrap();
    fs::write(lv2.join("manifest.ttl"), b"# LV2 fixture").unwrap();
    fs::write(lv2.join("fixture.so"), b"fixture").unwrap();
    symlink(&lv2, profile.join("lib/lv2/fixture.lv2")).unwrap();
    let vst3 = store.join("bundle/test.vst3");
    let vst3_module = vst3.join("Contents/x86_64-linux/test.so");
    fs::create_dir_all(vst3_module.parent().unwrap()).unwrap();
    fs::write(&vst3_module, b"VST3 fixture").unwrap();
    symlink(&vst3, profile.join("lib/vst3/test.vst3")).unwrap();
    let outside = root.join("outside.clap");
    fs::write(&outside, b"not a store target").unwrap();
    symlink(&outside, profile.join("lib/clap/escape.clap")).unwrap();
    let override_module = explicit.join("override.clap");
    fs::write(&override_module, b"override").unwrap();
    let environment = Environment {
        home: Some(home.clone()),
        data_home: Some(PathBuf::from("relative-is-ignored")),
        nix_profiles: Some(OsString::from(format!(
            "{} {}",
            profile_link.display(),
            profile.display()
        ))),
        vst3_path: Some(
            std::env::join_paths([explicit.clone(), alias, PathBuf::from("relative")]).unwrap(),
        ),
        ..Default::default()
    };
    let paths = SearchPaths::resolve(&environment, &store).unwrap();
    assert_eq!(
        paths.roots(),
        [
            explicit,
            home.join(".clap"),
            profile.join("lib/vst3"),
            profile.join("lib/lv2"),
            profile.join("lib/clap")
        ]
    );
    let result = discover_installation(&paths, Limits::default()).unwrap();
    assert_eq!(
        result
            .candidates
            .into_iter()
            .map(|candidate| (candidate.path, candidate.format))
            .collect::<Vec<_>>(),
        [
            (override_module, Format::Clap),
            (vst3_module, Format::Vst3),
            (lv2, Format::Lv2),
            (real_clap, Format::Clap)
        ]
    );
    assert_eq!(
        environment.registry_file().unwrap(),
        home.join(".local/share/xyn/plugins.json")
    );
}

fn installation(root: &std::path::Path) -> SearchPaths {
    SearchPaths::resolve(
        &Environment {
            clap_path: Some(root.as_os_str().into()),
            ..Default::default()
        },
        &root.join("store"),
    )
    .unwrap()
}

#[test]
fn discovery_keeps_healthy_artifacts_beside_invalid_ones() {
    let fixture = tempfile::tempdir().unwrap();
    let root = fixture.path();
    fs::write(root.join("good.clap"), b"good").unwrap();
    let oversized = fs::File::create(root.join("oversized.clap")).unwrap();
    oversized.set_len(2048).unwrap();
    let missing_manifest = root.join("missing.lv2");
    fs::create_dir(&missing_manifest).unwrap();
    let unsafe_bundle = root.join("unsafe.lv2");
    fs::create_dir(&unsafe_bundle).unwrap();
    symlink(root.join("good.clap"), unsafe_bundle.join("manifest.ttl")).unwrap();
    let vst3 = root.join("invalid.vst3/Contents");
    fs::create_dir_all(vst3.join("x86_64-linux")).unwrap();
    fs::write(vst3.join("x86_64-linux/invalid.so"), b"module").unwrap();
    fs::write(vst3.join("moduleinfo.json"), b"not JSON").unwrap();
    fs::create_dir_all(root.join("empty.vst3/Contents/x86_64-linux")).unwrap();

    let report = discover_installation(
        &installation(root),
        Limits {
            max_file_bytes: 1024,
            ..Limits::default()
        },
    )
    .unwrap();
    use xyn_plugin_scan::discovery::ExclusionReason;
    assert_eq!(
        report
            .exclusions
            .iter()
            .map(|item| (
                item.path.file_name().unwrap().to_str().unwrap(),
                item.reason
            ))
            .collect::<Vec<_>>(),
        [
            ("empty.vst3", ExclusionReason::IncompleteBundle),
            ("invalid.vst3", ExclusionReason::InvalidModuleInfo),
            ("missing.lv2", ExclusionReason::IncompleteBundle),
            ("oversized.clap", ExclusionReason::TooLarge),
            ("unsafe.lv2", ExclusionReason::UnsafeBundleEntry),
        ]
    );
    assert_eq!(report.candidates.len(), 1);
    assert_eq!(report.candidates[0].path, root.join("good.clap"));
}

#[test]
fn lv2_members_count_toward_installation_entry_and_depth_limits() {
    use xyn_plugin_scan::discovery::Error;

    let fixture = tempfile::tempdir().unwrap();
    let root = fixture.path();
    for name in ["first.lv2", "second.lv2"] {
        fs::create_dir(root.join(name)).unwrap();
        fs::write(root.join(name).join("manifest.ttl"), b"manifest").unwrap();
    }
    let paths = installation(root);
    assert!(matches!(
        discover_installation(
            &paths,
            Limits {
                max_entries: 3,
                ..Limits::default()
            }
        ),
        Err(Error::Entries)
    ));
    assert!(matches!(
        discover_installation(
            &paths,
            Limits {
                max_depth: 1,
                ..Limits::default()
            }
        ),
        Err(Error::Depth(_))
    ));
    assert_eq!(
        discover_installation(
            &paths,
            Limits {
                max_entries: 4,
                max_depth: 2,
                ..Limits::default()
            }
        )
        .unwrap()
        .candidates
        .len(),
        2
    );
}
