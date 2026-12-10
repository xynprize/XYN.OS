// SPDX-License-Identifier: CC0-1.0
use std::{io::{self, Write}, path::Path, process, thread, time::Duration};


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
    let args: Vec<_> = std::env::args().skip(1).collect();
    let exe = std::env::current_exe().unwrap();
    let old = exe.ends_with("old");
    match args.as_slice() {
        [arg] if arg == "--help" => {
            if exe.ends_with("sdk") {
                println!("Usage: vstvalidator [options] vst3module");
                process::exit(1);
            }
            if exe.ends_with("broken-help") {
                eprintln!("help unexpectedly failed");
                process::exit(1);
            }
            println!("--help --version --strictness-level --block-sizes");
            // An option with a common prefix is not the requested option.
            println!("{}", if old { "--sample-rates-extra" } else { "--sample-rates" });
            return;
        }
        [arg] if arg == "--version" => {
            println!("{}", if old { "fixture 1.0" } else { "fixture 2.0" });
            return;
        }
        _ => {}
    }
    assert!(args.last().unwrap().ends_with(".vst3"), "bundle arg lost its suffix");
    let bundle = Path::new(args.last().unwrap());
    assert!(bundle.is_absolute());
    assert!(bundle.join("Contents/moduleinfo.json").is_file());
    let pairs = &args[..args.len() - 1];
    if !pairs.len().is_multiple_of(2) || pairs.chunks_exact(2).any(|pair| {
        !matches!(pair[0].as_str(), "--strictness-level" | "--sample-rates" | "--block-sizes")
            || !pair[1].split(',').all(|s| s.parse::<u32>().is_ok())
    }) || bundle.ends_with("unknown.vst3") || old {
        eprintln!("unknown option");
        process::exit(2);
    }
    match bundle.file_stem().unwrap().to_str().unwrap() {
        "pass" => {
            println!("Starting tests in: Fixture / pass...");
            println!("Completed tests in Fixture / pass");
            println!("SUCCESS");
            eprintln!("WARNING: fixture warning");
        }
        "fail" => {
            println!("Starting tests in: Fixture / fail...");
            println!("!!! Test 1 failed: fixture mismatch");
            println!("FAILED!!  1 test failed, out of a total of 1");
            println!("FAILURE");
            process::exit(1);
        }
        "vst3" => {
            println!("[Stereo fixture]");
            println!("compared channels");
            println!("[Succeeded]");
            println!("Result: 1 tests passed, 0 tests failed");
        }
        "crash" => abort_without_core_dump(),
        "hang" => {
            println!("waiting");
            thread::sleep(Duration::from_secs(10));
        }
        "garbage" => println!("garbage\nSUCCESS"),
        "flood" => {
            io::stdout().write_all(&vec![b'x'; 256 * 1024]).unwrap();
        }
        _ => process::exit(3),
    }
}
