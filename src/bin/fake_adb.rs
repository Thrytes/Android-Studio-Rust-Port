//! Test-only stand-in for `adb.exe`.
//!
//! It exists so the deployment command sequence can be verified on a machine
//! with no attached device. It records every invocation to `FAKE_ADB_LOG` and
//! answers the subcommands `rstudio` uses. It never touches a device and must not
//! be presented as a physical-device launch.

use std::env;
use std::io::Write;

fn main() {
    let args: Vec<String> = env::args().skip(1).collect();

    if let Ok(log_path) = env::var("FAKE_ADB_LOG") {
        if let Ok(mut file) = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&log_path)
        {
            let _ = writeln!(file, "{}", args.join(" "));
        }
    }

    // Optional one-shot failure injection, to prove the chain stops where it should.
    if env::var("FAKE_ADB_FAIL_INSTALL").is_ok() && args.iter().any(|a| a == "install") {
        eprintln!("Failure [INSTALL_FAILED_TEST]");
        std::process::exit(1);
    }

    let joined = args.join(" ");

    if args.first().map(String::as_str) == Some("devices") {
        println!("List of devices attached");
        let devices = env::var("FAKE_ADB_DEVICES").unwrap_or_else(|_| "FAKE0001:device".to_string());
        for entry in devices.split(',').map(str::trim).filter(|e| !e.is_empty()) {
            let mut parts = entry.splitn(2, ':');
            let serial = parts.next().unwrap_or("FAKE0001");
            let state = parts.next().unwrap_or("device");
            println!("{serial}\t{state} product:fake model:Pixel_Fake device:fake");
        }
        println!();
        return;
    }

    if joined.contains("install") {
        println!("Performing Streamed Install");
        println!("Success");
        return;
    }

    if joined.contains("resolve-activity") {
        if env::var("FAKE_ADB_RESOLVE_FAIL").is_ok() {
            eprintln!("ERROR: Could not find activity for the given package");
            std::process::exit(1);
        }
        if env::var("FAKE_ADB_WRONG_PACKAGE").is_ok() {
            println!("priority=0 preferredOrder=0 match=0x108000 specificIndex=-1 isDefault=true");
            println!("com.example.other/.MainActivity");
            return;
        }
        let package = args
            .last()
            .cloned()
            .unwrap_or_else(|| "unknown.package".to_string());
        let activity = env::var("FAKE_ADB_ACTIVITY").unwrap_or_else(|_| ".MainActivity".to_string());
        println!("priority=0 preferredOrder=0 match=0x108000 specificIndex=-1 isDefault=true");
        println!("{package}/{activity}");
        return;
    }

    if joined.contains("am start") {
        println!("Starting: Intent {{ cmp=launched }}");
        return;
    }

    println!("fake-adb: unhandled arguments: {joined}");
}
