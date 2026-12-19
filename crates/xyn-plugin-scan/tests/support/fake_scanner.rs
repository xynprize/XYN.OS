use std::{env, fs, io::{self, BufRead, BufReader, Write}, path::PathBuf, process, thread, time::Duration};

const MANIFEST: &str = r#"{"vendor":"Fixture Audio","name":"Gain fixture","format":"VST3","uid":"fixture.gain","version":"1.2","parameters":[{"id":"gain","name":"Gain","min":0,"max":1,"default":0.5}]}"#;

fn flood(mut stream: impl Write) {
    loop {
        stream.write_all(&[b'x'; 8192]).expect("write synthetic overflow");
        stream.flush().expect("flush synthetic overflow");
    }
}


// A crash fixture must not wait for the host's core-dump handler: on NixOS that
// is systemd-coredump, which can take seconds on a loaded VM and trip the
// caller's timeout before the signal is seen. A non-dumpable process skips it.
fn abort_without_core_dump() -> ! {
    unsafe extern "C" {
        fn prctl(option: i32, ...) -> i32;
    }
    const PR_SET_DUMPABLE: i32 = 4;
    // SAFETY: PR_SET_DUMPABLE takes one integer argument and touches no memory.
    unsafe { prctl(PR_SET_DUMPABLE, 0u64) };
    process::abort()
}

fn main() {
    let path = PathBuf::from(env::args_os().nth(1).expect("fixture path"));
    if path == std::path::Path::new("--xyn-sandbox-v3") {
        report_failed_launch();
    }
    if path == std::path::Path::new("--sandbox-fixture-noop") {
        return;
    }
    if path == std::path::Path::new("--sandbox-fixture-marker") {
        println!("fixture ran");
        return;
    }
    if path == std::path::Path::new("--sandbox-fixture-hold") {
        let status = fs::read_to_string("/proc/self/status").unwrap();
        let pid = status.lines().find_map(|line| line.strip_prefix("NSpid:")).unwrap();
        println!("{}", pid.split_whitespace().next().unwrap());
        io::stdout().flush().unwrap();
        thread::sleep(Duration::from_secs(15));
        return;
    }
    if path == std::path::Path::new("--sandbox-fixture-lifecycle") {
        let supervisor = env::args_os().nth(2).unwrap();
        let kill = env::args_os().nth(3).unwrap();
        // Landlock leaves /dev/null closed to the worker, so take kill's complaint in a pipe.
        let visible = process::Command::new(kill).arg("-0").arg(supervisor)
            .stderr(process::Stdio::piped()).spawn().unwrap()
            .wait_with_output().unwrap().status.success();
        let mut child = process::Command::new(env::current_exe().unwrap())
            .arg("--sandbox-fixture-hold").stdout(process::Stdio::piped()).spawn().unwrap();
        let mut host_pid = String::new();
        BufReader::new(child.stdout.take().unwrap()).read_line(&mut host_pid).unwrap();
        assert!(child.try_wait().unwrap().is_none());
        let status = fs::read_to_string("/proc/self/status").unwrap();
        let group = status.lines().find_map(|line| line.strip_prefix("NSpgid:")).unwrap();
        let group = group.split_whitespace().last().unwrap();
        println!("{} {visible} {}", host_pid.trim(), group == process::id().to_string());
        return;
    }
    let mode = fs::read_to_string(&path).expect("fixture mode");
    match mode.lines().next().expect("fixture mode").trim() {
        "success" => println!("{MANIFEST}"),
        "hang" => {

            loop { thread::sleep(Duration::from_secs(60)); }
        }
        "sandbox-filesystem" => {
            let external = PathBuf::from(mode.lines().nth(1).expect("external fixture"));
            let written = path.with_extension("outside-write");
            let readable = fs::read(&external).is_ok();
            let writable = fs::write(written, b"outside probe").is_ok();
            assert!(fs::write("inside", b"test").is_ok());
            report_probes(&[("outside_read",readable),("outside_write",writable)]);
        }
        "sandbox-env-network" => {
            let leaked = env::vars_os().any(|(key,_)| key != "LANG" && key != "LC_ALL" && key != "TMPDIR");
            let udp = std::net::UdpSocket::bind(("127.0.0.1",0)).is_ok();
            let unix = std::os::unix::net::UnixDatagram::pair().is_ok();
            report_probes(&[("environment_leak",leaked),("udp_socket",udp),("unix_socket",unix)]);
        }
        "sandbox-memory" => {
            let mut bytes=Vec::<u8>::new();
            let acquired = bytes.try_reserve_exact(512 * 1024 * 1024).is_ok();
            report_probes(&[("oversized_reserve",acquired)]);
        }
        "sandbox-process" => {
            // One bounded spawn probe. If it unexpectedly succeeds it immediately exits.
            let result = process::Command::new(env::current_exe().unwrap()).arg("--sandbox-fixture-noop").status();
            report_probes(&[("child_started",result.is_ok()),("process_limit",result.err().is_some_and(|e|e.kind() == io::ErrorKind::WouldBlock))]);
        }
        "sandbox-descriptor" => {
            let fd = mode.lines().nth(1).unwrap().parse::<i32>().unwrap();
            let inherited = fs::read_link(format!("/proc/self/fd/{fd}")).is_ok();
            report_probes(&[("descriptor_inherited", inherited)]);
        }
        "crash" => abort_without_core_dump(),
        "bad-exit" => process::exit(17),
        "exit-126" => process::exit(126),
        "exit-127" => process::exit(127),
        "garbage" => println!("scanner did not return a manifest"),
        "flood-stdout" => flood(io::stdout().lock()),
        "flood-stderr" => flood(io::stderr().lock()),
        "trailing-json" => println!("{MANIFEST} {{}}"),
        "unknown-field" => println!("{{\"unexpected\":true,{}", &MANIFEST[1..]),
        "bad-range" => println!("{}", MANIFEST.replace("\"default\":0.5", "\"default\":2")),
        "duplicate-parameter" => println!("{}", MANIFEST.replace("}]", "},{\"id\":\"gain\",\"name\":\"Other\",\"min\":0,\"max\":1,\"default\":0}]")),
        "array-parameter" => println!("{}", MANIFEST.replace("{\"id\":\"gain\",\"name\":\"Gain\",\"min\":0,\"max\":1,\"default\":0.5}", "[\"gain\",\"Gain\",0,1,0.5]")),
        _ => panic!("unknown fixture mode"),
    }
}

fn report_failed_launch() -> ! {
    use std::{ffi::OsStr, net::Shutdown, os::fd::AsFd, os::unix::net::UnixStream};

    let mut args = env::args_os().skip_while(|arg| arg != "--").skip(1);
    assert_eq!(
        args.next().as_deref(),
        Some(OsStr::new("--fixture-path-setup-failure"))
    );
    let report = args.next().expect("fixture setup report");

    // Deliver EOF on the control socket while the launcher remains alive.
    let control = UnixStream::from(io::stdin().as_fd().try_clone_to_owned().unwrap());
    control.shutdown(Shutdown::Write).unwrap();
    thread::sleep(Duration::from_millis(40));
    eprintln!("xyn-sandbox-v3 {}", report.to_str().unwrap());
    process::exit(125);
}

fn report_probes(values: &[(&str,bool)]) {
    let params=values.iter().map(|(id,value)| format!(
        r#"{{"id":"{id}","name":"{id}","min":0,"max":1,"default":{}}}"#, u32::from(*value)
    )).collect::<Vec<_>>().join(",");
    println!(r#"{{"vendor":"Fixture Audio","name":"Sandbox checks","format":"VST3","uid":"fixture.check","version":"1","parameters":[{params}]}}"#);
}
