//! Local control protocol. Only fixed, finite commands can enter the envelope.
use remu_adb::BoundedCommand;
use std::process::{Command, ExitCode};

pub(crate) fn quote(s: &str) -> String {
    use std::fmt::Write;
    let mut out = String::from("\"");
    for ch in s.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\0'..='\x1f' => write!(out, "\\u{:04x}", ch as u32).unwrap(),
            _ => out.push(ch),
        }
    }
    out.push('"');
    out
}
pub fn capabilities() -> ExitCode {
    let cpu = remu_core::host::detect_cpu_info();
    let mem = remu_core::host::detect_host_memory().unwrap_or_default();
    let rec = remu_core::host::recommend_profile(
        mem.total_mib,
        mem.available_mib,
        cpu.logical_processors,
        crate::renderer::COMPILED,
    );
    let (whpx, detail) = crate::info::backend_status();
    let missing = crate::developer::ImageLayout::resolve().missing();
    let files = missing
        .iter()
        .map(|s| quote(s))
        .collect::<Vec<_>>()
        .join(",");
    println!(
        r#"{{"protocol":1,"version":"{}","os":"{}","arch":"{}","logical_cpus":{},"total_ram_mib":{},"available_ram_mib":{},"whpx":{whpx},"details":{},"gfxstream_compiled":{},"missing":[{files}],"vcpus":[1,2,4],"default_ram_mib":2048,"default_renderer":"software-2d","recommended":{{"profile":"{}","vcpus":{},"ram_mib":{},"display":"{}","renderer":"{}","low_ram_warning":{},"reason":"{}"}}}}"#,
        env!("CARGO_PKG_VERSION"),
        std::env::consts::OS,
        std::env::consts::ARCH,
        cpu.logical_processors,
        mem.total_mib,
        mem.available_mib,
        quote(&detail),
        crate::renderer::COMPILED,
        rec.name,
        rec.vcpus,
        rec.ram_mib,
        rec.display,
        rec.renderer,
        rec.low_ram_warning,
        rec.reason,
    );
    ExitCode::SUCCESS
}

pub fn run(args: &[String]) -> ExitCode {
    let Some((group, tail)) = args.split_first() else {
        return invalid();
    };
    let Some(op) = tail.first() else {
        return invalid();
    };
    if group == "app" {
        if let Some(result) = direct(tail) {
            return result;
        }
    }
    let json = group == "instances" && matches!(op.as_str(), "status" | "list");
    if !(group == "instances" || group == "app" && !tail.iter().any(|v| v == "logs")) {
        return invalid();
    }
    let result = std::env::current_exe().and_then(|exe| {
        let mut cmd = Command::new(exe);
        cmd.args(args);
        if json {
            cmd.arg("--json");
        }
        cmd.bounded_output()
    });
    if let Err(ref error) = result {
        let code = match error.to_string().as_str() {
            "TIMEOUT" => "TIMEOUT",
            "OUTPUT_LIMIT" => "OUTPUT_LIMIT",
            _ => "SPAWN",
        };
        println!(r#"{{"protocol":1,"ok":false,"code":"{code}"}}"#);
        return ExitCode::FAILURE;
    }
    let output = result.unwrap();
    let ok = output.status.success();
    let status = output.status.code().unwrap_or(-1);
    let raw = String::from_utf8_lossy(&output.stdout);
    let data = if json && ok {
        raw.trim().to_owned()
    } else {
        quote(raw.trim_end())
    };
    let code = classify(status, &String::from_utf8_lossy(&output.stderr));
    println!(
        r#"{{"protocol":1,"ok":{ok},"code":"{code}","exit":{status},"data":{data},"diagnostic":{}}}"#,
        quote(String::from_utf8_lossy(&output.stderr).trim_end())
    );
    if ok {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
fn invalid() -> ExitCode {
    println!(r#"{{"protocol":1,"ok":false,"code":"INVALID_OPERATION"}}"#);
    ExitCode::from(2)
}
#[test]
fn escapes_json_control_and_unicode() {
    assert_eq!(quote("\"\\\n\t漢"), r#""\"\\\u000a\u0009漢""#);
}

fn classify(status: i32, diagnostic: &str) -> &'static str {
    if status == 0 {
        return "OK";
    }
    for (needle, code) in [
        ("CANCELLED", "CANCELLED"),
        ("DEBUGGER_FAILED", "DEBUGGER_FAILED"),
        ("INVALID_ARCHIVE", "INVALID_ARCHIVE"),
        ("ABI_UNKNOWN", "ABI_UNKNOWN"),
        ("INSTALL_FAILED_NO_MATCHING_ABIS", "INCOMPATIBLE_APK"),
        ("INSTALL_FAILED_VERSION_DOWNGRADE", "VERSION_DOWNGRADE"),
        ("INSTALL_FAILED_UPDATE_INCOMPATIBLE", "SIGNATURE_MISMATCH"),
        ("INSTALL_FAILED", "INSTALL_FAILED"),
        ("INSTALL_PARSE_FAILED", "INSTALL_FAILED"),
        ("Process crashed", "APP_CRASH"),
        ("TEST_FAILED", "TEST_FAILED"),
        ("unauthorized", "UNAUTHORIZED"),
        ("offline", "OFFLINE"),
        ("more than one device", "AMBIGUOUS_DEVICE"),
        ("no devices/emulators", "MISSING_DEVICE"),
        ("device '", "MISSING_DEVICE"),
        ("invalid ", "INVALID_ARGUMENT"),
        ("expected APK", "INVALID_ARGUMENT"),
        ("expected at least", "INVALID_ARGUMENT"),
        ("TIMEOUT", "TIMEOUT"),
        ("Android not ready", "TIMEOUT"),
        ("OUTPUT_LIMIT", "OUTPUT_LIMIT"),
        ("cannot bind", "PORT_IN_USE"),
        ("cannot rebind", "PORT_IN_USE"),
    ] {
        if diagnostic.contains(needle) {
            return code;
        }
    }
    if status == 2 {
        "REQUEST_FAILED"
    } else {
        "NOT_READY_OR_FAILED"
    }
}

// Avoid recursively launching REMU for high-frequency finite requests.
fn direct(tail: &[String]) -> Option<ExitCode> {
    let words = tail.iter().map(String::as_str).collect::<Vec<_>>();
    let (port, cmd) = match &words[..] {
        ["--port", p, cmd @ ..] => (p.parse::<u16>().ok().filter(|n| *n > 0)?, cmd),
        cmd => (remu_adb::DEFAULT_PORT, cmd),
    };
    let mut adb = remu_adb::Adb::new(port);
    let (cancel, cmd) = match cmd {
        ["--cancel-stdin", rest @ ..] => (true, rest),
        _ => (false, cmd),
    };
    if cancel {
        let flag = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        adb = adb.with_cancellation(flag.clone());
        std::thread::spawn(move || {
            use std::io::Read;
            let mut line = [0; 6];
            if std::io::stdin().read_exact(&mut line).is_ok() && &line == b"cancel" {
                flag.store(true, std::sync::atomic::Ordering::Release)
            }
        });
    }
    let result = match cmd {
        ["install", apk] => adb
            .install(std::path::Path::new(apk))
            .map(|_| String::new()),
        ["install-split" | "preflight", paths @ ..] => {
            let paths = paths
                .iter()
                .map(std::path::PathBuf::from)
                .collect::<Vec<_>>();
            if cmd[0] == "preflight" {
                remu_adb::inspect_apks(&paths).map(str::to_owned)
            } else {
                adb.install_multiple(&paths)
            }
        }
        ["resolve" | "inspect" | "pid" | "instrument" | "jdwp" | "profile-tools" | "forward"
        | "reverse" | "debug-forward" | "unforward" | "unreverse", ..] => adb.developer(cmd),
        _ => return None,
    };
    let (status, data, diag) = match result {
        Ok(data) => (0, data, String::new()),
        Err(err) => (2, String::new(), format!("error: {err}")),
    };
    let ok = status == 0;
    let code = classify(status, &diag);
    let data = quote(data.trim_end());
    let diag = quote(&diag);
    println!(
        r#"{{"protocol":1,"ok":{ok},"code":"{code}","exit":{status},"data":{data},"diagnostic":{diag}}}"#
    );
    Some(if ok {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    })
}

#[test]
fn stable_errors() {
    for (msg, code) in [
        ("INSTALL_FAILED_VERSION_DOWNGRADE", "VERSION_DOWNGRADE"),
        ("INSTALL_FAILED_UPDATE_INCOMPATIBLE", "SIGNATURE_MISMATCH"),
        ("INVALID_ARCHIVE", "INVALID_ARCHIVE"),
        ("ABI_UNKNOWN", "ABI_UNKNOWN"),
        ("TEST_FAILED", "TEST_FAILED"),
        ("device offline", "OFFLINE"),
        ("INSTALL_FAILED_NO_MATCHING_ABIS", "INCOMPATIBLE_APK"),
    ] {
        assert_eq!(classify(2, msg), code);
        assert_eq!(classify(0, msg), "OK");
    }
}
