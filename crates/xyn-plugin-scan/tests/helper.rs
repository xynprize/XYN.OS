use std::{fs, os::unix::fs::PermissionsExt, path::Path, process::Command};
use xyn_plugin_scan::registry::Registry;

fn invoke(root: &Path, scanner: &Path, launcher: &Path) -> std::process::Output {
    invoke_with(
        Command::new(env!("CARGO_BIN_EXE_xyn-plugin-scan")),
        root,
        scanner,
        launcher,
    )
}

fn invoke_with(
    mut command: Command,
    root: &Path,
    scanner: &Path,
    launcher: &Path,
) -> std::process::Output {
    command
        .args(["--scanner"])
        .arg(scanner)
        .args(["--launcher"])
        .arg(launcher)
        .env("HOME", root)
        .env("XDG_DATA_HOME", root.join("data"))
        .env("CLAP_PATH", root.join("plug-ins"))
        .env_remove("VST3_PATH")
        .env_remove("LV2_PATH")
        .env_remove("NIX_PROFILES");
    if Path::new("/nix/store").is_dir() {
        command.args(["--library", "/nix/store"]);
    }
    command.output().unwrap()
}

#[test]
fn scanner_helper_publishes_complete_and_partial_results_and_preserves_refusals() {
    let helper = env!("CARGO_BIN_EXE_xyn-plugin-scan");
    let help = Command::new(helper).arg("--help").output().unwrap();
    assert!(help.status.success());
    assert!(
        String::from_utf8(help.stdout)
            .unwrap()
            .contains("--scanner")
    );

    let temp = tempfile::Builder::new()
        .permissions(fs::Permissions::from_mode(0o700))
        .tempdir()
        .unwrap();
    let root = temp.path();
    let scanner = root.join("fixture-scanner");
    let source = root.join("scanner.rs");
    fs::write(&source, r##"
        fn main() {
            let path = std::path::PathBuf::from(std::env::args_os().nth(1).unwrap());
            if path.file_name().unwrap() != "good.clap" { std::process::exit(17); }
            println!("{}", r#"__MANIFEST__"#);
        }
    "##.replace("__MANIFEST__", r#"{"vendor":"fixture","name":"Gain","format":"CLAP","uid":"org.xyn.test","version":"1","parameters":[]}"#)).unwrap();
    assert!(
        Command::new("rustc")
            .arg(&source)
            .arg("-o")
            .arg(&scanner)
            .status()
            .unwrap()
            .success()
    );

    let inputs = root.join("plug-ins");
    fs::create_dir(&inputs).unwrap();
    let installed = inputs.join("good.clap");
    fs::write(&installed, b"fixture plug-in bytes").unwrap();
    let launcher = Path::new(env!("CARGO_BIN_EXE_xyn-scan-sandbox"));
    let registry = root.join("data/xyn/plugins.json");
    let complete = invoke(root, &scanner, launcher);
    assert_eq!(complete.status.code(), Some(0), "{complete:?}");
    let complete = Registry::load(&registry).unwrap();
    assert_eq!(complete.entries.len(), 1);
    assert_eq!(complete.entries[0].path, installed);
    assert_eq!(complete.entries[0].manifest.uid, "org.xyn.test");

    fs::write(inputs.join("bad.clap"), b"bad fixture plug-in bytes").unwrap();
    let partial = invoke(root, &scanner, launcher);
    assert_eq!(partial.status.code(), Some(1), "{partial:?}");
    assert_eq!(Registry::load(&registry).unwrap(), complete);

    fs::remove_file(inputs.join("bad.clap")).unwrap();
    let unreadable = inputs.join("unreadable.clap");
    fs::write(&unreadable, b"unreadable fixture").unwrap();
    fs::set_permissions(&unreadable, fs::Permissions::from_mode(0o000)).unwrap();
    if !rustix::process::geteuid().is_root() {
        let result = invoke(root, &scanner, launcher);
        assert_eq!(result.status.code(), Some(1), "{result:?}");
        assert!(String::from_utf8_lossy(&result.stderr).contains("UnreadableArtifact"));
        assert_eq!(Registry::load(&registry).unwrap(), complete);
    }
    fs::remove_file(unreadable).unwrap();
    fs::create_dir(inputs.join("broken.lv2")).unwrap();
    let broken = invoke(root, &scanner, launcher);
    assert_eq!(broken.status.code(), Some(1), "{broken:?}");
    assert_eq!(Registry::load(&registry).unwrap(), complete);

    let previous = fs::read(&registry).unwrap();
    fs::write(&installed, [0; 64 * 1024]).unwrap();
    // Let the helper create its staging file, then make its first large write
    // fail. The previous registry is small enough to overwrite under this limit.
    let mut limited = Command::new("/bin/sh");
    limited.args([
        "-c",
        "ulimit -f 8 && trap '' XFSZ && exec \"$@\"",
        "xyn-scan-write-limit",
        helper,
    ]);
    let staging = invoke_with(limited, root, &scanner, launcher);
    assert_eq!(staging.status.code(), Some(2), "{staging:?}");
    assert!(String::from_utf8_lossy(&staging.stderr).contains("StagingDestinationIo"));
    assert_eq!(fs::read(&registry).unwrap(), previous);

    let refused = invoke(root, &scanner, &root.join("absent"));
    assert_eq!(refused.status.code(), Some(2));
    assert_eq!(fs::read(&registry).unwrap(), previous);
    assert_eq!(
        Command::new(helper)
            .arg("--scanner")
            .status()
            .unwrap()
            .code(),
        Some(2)
    );
}
