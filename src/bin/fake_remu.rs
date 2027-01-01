//! Test-only stand-in for `remu.exe`.
//!
//! It records the arguments it was started with in `FAKE_REMU_ARGS` (when
//! set), then waits for one byte or end of input on stdin, which is how real
//! REMU reads its stop request. It never starts a VM.
//!
//! Discovery subcommands used by Rust Studio's device classifier:
//! - `devices list --json`      print `FAKE_REMU_DEVICES_JSON` (default `[]`)
//! - `instances list --json`    print `FAKE_REMU_INSTANCES_JSON` (default `[]`)
//! - `instances status ID --json` print `FAKE_REMU_STATUS_JSON` or fail
//!
//! Optional start behaviour switches (all env vars, read once at startup):
//! - `FAKE_REMU_FAIL`          print a startup error and exit 3 at once.
//! - `FAKE_REMU_EXIT_AFTER_MS` exit after N ms even without a stop request;
//!                             `FAKE_REMU_EXIT_CODE` sets the code (default 0).
//! - `FAKE_REMU_STOP_DELAY_MS` wait N ms after the stop byte before exit 0,
//!                             like REMU's guest sync during a normal stop.
//! - `FAKE_REMU_PID_FILE`      write the process id to this path.
//! - `FAKE_REMU_ENV_FILE`      write the child's TEMP and TMP to this path.

use std::env;
use std::io::{Read, Write};
use std::time::Duration;

fn main() {
    let args: Vec<String> = env::args().skip(1).collect();
    let words: Vec<&str> = args.iter().map(String::as_str).collect();
    match words.as_slice() {
        ["devices", "list", "--json"] => {
            println!("{}", env::var("FAKE_REMU_DEVICES_JSON").unwrap_or_else(|_| "[]".to_string()));
            return;
        }
        ["instances", "list", "--json"] => {
            println!("{}", env::var("FAKE_REMU_INSTANCES_JSON").unwrap_or_else(|_| "[]".to_string()));
            return;
        }
        ["instances", "status", _id, "--json"] => {
            if let Ok(status) = env::var("FAKE_REMU_STATUS_JSON") {
                println!("{status}");
                return;
            }
            eprintln!("fake-remu: no status fixture");
            std::process::exit(2);
        }
        _ => {}
    }
    if let Ok(path) = env::var("FAKE_REMU_ARGS") {
        let _ = std::fs::write(&path, args.join(" "));
    }
    if args.first().map(String::as_str) != Some("start") {
        eprintln!("fake-remu: expected `start`, got `{}`", args.join(" "));
        std::process::exit(2);
    }
    if env::var("FAKE_REMU_FAIL").is_ok() {
        eprintln!("fake-remu: simulated startup failure");
        std::process::exit(3);
    }
    if let Ok(path) = env::var("FAKE_REMU_PID_FILE") {
        let _ = std::fs::write(&path, std::process::id().to_string());
    }
    if let Ok(path) = env::var("FAKE_REMU_ENV_FILE") {
        let temp = env::var("TEMP").unwrap_or_default();
        let tmp = env::var("TMP").unwrap_or_default();
        let _ = std::fs::write(&path, format!("TEMP={temp}\nTMP={tmp}\n"));
    }
    if let Ok(ms) = env::var("FAKE_REMU_EXIT_AFTER_MS") {
        if let Ok(ms) = ms.parse::<u64>() {
            let code = env::var("FAKE_REMU_EXIT_CODE")
                .ok()
                .and_then(|value| value.parse::<i32>().ok())
                .unwrap_or(0);
            std::thread::spawn(move || {
                std::thread::sleep(Duration::from_millis(ms));
                eprintln!("fake-remu: simulated exit with code {code}");
                std::process::exit(code);
            });
        }
    }
    let mut byte = [0u8; 1];
    let _ = std::io::stdin().read(&mut byte);
    let delay = env::var("FAKE_REMU_STOP_DELAY_MS")
        .ok()
        .and_then(|value| value.parse::<u64>().ok())
        .unwrap_or(0);
    if delay > 0 {
        std::thread::sleep(Duration::from_millis(delay));
    }
    let _ = std::io::stdout().flush();
}
