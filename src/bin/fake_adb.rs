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

    // Optional delay so a test can prove the GUI thread never waits on adb.
    if let Some(ms) = env::var("FAKE_ADB_DELAY_MS")
        .ok()
        .and_then(|value| value.parse::<u64>().ok())
    {
        std::thread::sleep(std::time::Duration::from_millis(ms));
    }

    // Optional one-shot failure injection, to prove the chain stops where it should.
    if env::var("FAKE_ADB_FAIL_INSTALL").is_ok() && args.iter().any(|a| a == "install") {
        eprintln!("Failure [INSTALL_FAILED_TEST]");
        std::process::exit(1);
    }

    let joined = args.join(" ");

    if joined.contains("logcat") {
        // A localized line with an invalid UTF-8 byte must not end the stream.
        let mut out = std::io::stdout();
        let _ = out.write_all(b"09-01 10:00:00.000 I/App( 123): valid log line\n");
        let _ = out.write_all(b"09-01 10:00:01.000 W/App( 123): localis\xE9 \xFF broken\n");
        let _ = out.write_all(b"09-01 10:00:02.000 E/App( 123): FINAL: logcat error\n");
        let _ = out.flush();
        return;
    }

    if args.first().map(String::as_str) == Some("devices") {
        println!("List of devices attached");
        let devices =
            env::var("FAKE_ADB_DEVICES").unwrap_or_else(|_| "FAKE0001:device".to_string());
        for entry in devices.split(',').map(str::trim).filter(|e| !e.is_empty()) {
            // Split on the LAST colon so a loopback serial like
            // `127.0.0.1:15555:device` keeps its port.
            let (serial, state) = entry.rsplit_once(':').unwrap_or((entry, "device"));
            println!("{serial}\t{state} product:fake model:Pixel_Fake device:fake");
        }
        println!();
        return;
    }

    // ADB bridge commands driven by Studio's REMU polling and deployment.
    match args.first().map(String::as_str) {
        Some("connect") => {
            let address = args.get(1).map(String::as_str).unwrap_or("");
            println!("connected to {address}");
            return;
        }
        Some("disconnect") => {
            let address = args.get(1).map(String::as_str).unwrap_or("");
            println!("disconnected {address}");
            return;
        }
        Some("start-server") | Some("kill-server") => return,
        Some("emu") => {
            println!(
                "{}",
                env::var("FAKE_ADB_AVD").unwrap_or_else(|_| "Pixel_Fake".to_string())
            );
            println!("OK");
            return;
        }
        _ => {}
    }

    if joined.contains("getprop") && joined.contains("sys.boot_completed") {
        println!(
            "{}",
            env::var("FAKE_ADB_BOOT").unwrap_or_else(|_| "1".to_string())
        );
        return;
    }

    if args.iter().any(|arg| arg == "getprop") {
        let serial = args
            .windows(2)
            .find(|pair| pair[0] == "-s")
            .map(|pair| pair[1].clone())
            .unwrap_or_default();
        let suffix: String = serial
            .chars()
            .map(|ch| if ch.is_ascii_alphanumeric() { ch } else { '_' })
            .collect();
        let props = env::var(format!("FAKE_ADB_PROPS_{suffix}"))
            .or_else(|_| env::var("FAKE_ADB_PROPS"))
            .unwrap_or_default();
        for entry in props.split(|ch| ch == ';' || ch == '\n') {
            let entry = entry.trim();
            if let Some((key, value)) = entry.split_once('=') {
                println!("[{}]: [{}]", key.trim(), value.trim());
            }
        }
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
        let activity =
            env::var("FAKE_ADB_ACTIVITY").unwrap_or_else(|_| ".MainActivity".to_string());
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
