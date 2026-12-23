//! Android Auto Desktop Head Unit (DHU) integration helpers.
//!
//! The DHU is the host-side stand-in for a car head unit: it connects to a
//! test phone over adb and renders whatever car app the phone projects. This
//! module parses the adb device list for a running DHU, builds the two
//! commands needed to wire it up, lists the car apps a phone advertises, and
//! reports whether the setup is ready. Everything is std only and never
//! panics on bad input.

/// One adb connection, either a phone in `device` state or a DHU listener.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Connection {
    pub serial: String,
    /// TCP port the DHU listens on; 0 when the line carries no port (a plain
    /// phone `device` row).
    pub port: u16,
    /// True for a `desktop-head-unit` row, false for a plain `device` row.
    pub head_unit: bool,
}

/// Parse `adb devices`-style rows such as
/// `emulator-5554 desktop-head-unit 5277` or `emulator-5554 device`.
///
/// Rows in any other state (`offline`, `unauthorized`, ...) are not usable
/// connections, so they are skipped. The result is sorted by serial to keep
/// output stable no matter what order adb prints devices in.
pub fn parse(text: &str) -> Vec<Connection> {
    let mut connections = Vec::new();
    for line in text.lines() {
        let mut parts = line.split_whitespace();
        let (Some(serial), Some(state)) = (parts.next(), parts.next()) else {
            continue;
        };
        let head_unit = state == "desktop-head-unit";
        if !head_unit && state != "device" {
            continue;
        }
        // Only the DHU row carries a port; a phone row has no third token.
        let port = parts.next().and_then(|p| p.parse().ok()).unwrap_or(0);
        connections.push(Connection {
            serial: serial.to_string(),
            port,
            head_unit,
        });
    }
    connections.sort_by(|a, b| a.serial.cmp(&b.serial));
    connections
}

/// Command that starts the DHU listening on `port`.
///
/// The binary ships with the Android SDK at
/// `%ANDROID_HOME%\extras\google\auto\desktop-head-unit.exe` on Windows
/// (`$ANDROID_HOME/extras/google/auto/desktop-head-unit` elsewhere); run it
/// from that directory or add it to `PATH` so the bare name resolves.
pub fn dhu_command(port: u16) -> String {
    format!("desktop-head-unit.exe --port {port}")
}

/// adb forward that lets the DHU talk to the phone over `port`.
pub fn connect_command(serial: &str, port: u16) -> String {
    format!("adb -s {serial} forward tcp:{port} tcp:{port}")
}

/// Car app package names advertised by the phone, sorted.
///
/// Lines look like `car app com.example.Dashboard`; anything else is ignored
/// so the same text can be pasted from a longer log.
pub fn car_apps(text: &str) -> Vec<String> {
    let mut apps: Vec<String> = text
        .lines()
        .filter_map(|line| line.trim().strip_prefix("car app "))
        .map(str::trim)
        .filter(|app| !app.is_empty())
        .map(str::to_string)
        .collect();
    apps.sort();
    apps
}

/// One-line readiness state for the DHU setup.
///
/// The DHU must be running before the phone can connect, so its check wins.
pub fn verify(dhu_running: bool, connected: bool) -> &'static str {
    if !dhu_running {
        "start the DHU"
    } else if !connected {
        "connect the phone"
    } else {
        "ready"
    }
}

/// One-line UI summary: `2 connection(s): 1 head unit`.
pub fn summary(connections: &[Connection]) -> String {
    let head_units = connections.iter().filter(|c| c.head_unit).count();
    format!(
        "{} connection(s): {} head unit",
        connections.len(),
        head_units
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_two_sorted() {
        let text = "emulator-5556 device\nemulator-5554 desktop-head-unit 5277\n";
        let connections = parse(text);
        let serials: Vec<&str> = connections.iter().map(|c| c.serial.as_str()).collect();
        assert_eq!(serials, ["emulator-5554", "emulator-5556"]);
    }

    #[test]
    fn parse_head_unit_flag() {
        let dhu = parse("emulator-5554 desktop-head-unit 5277");
        assert!(dhu[0].head_unit);
        assert_eq!(dhu[0].port, 5277);
        let phone = parse("emulator-5554 device");
        assert!(!phone[0].head_unit);
        assert_eq!(phone[0].port, 0);
    }

    #[test]
    fn dhu_command_uses_port() {
        assert_eq!(dhu_command(5277), "desktop-head-unit.exe --port 5277");
    }

    #[test]
    fn connect_command_forwards_port() {
        assert_eq!(
            connect_command("emulator-5554", 5277),
            "adb -s emulator-5554 forward tcp:5277 tcp:5277"
        );
    }

    #[test]
    fn car_apps_sorted() {
        let text = "car app com.example.Maps\ncar app com.example.Dashboard\n";
        assert_eq!(
            car_apps(text),
            ["com.example.Dashboard", "com.example.Maps"]
        );
    }

    #[test]
    fn verify_each_state() {
        assert_eq!(verify(false, false), "start the DHU");
        assert_eq!(verify(false, true), "start the DHU");
        assert_eq!(verify(true, false), "connect the phone");
        assert_eq!(verify(true, true), "ready");
    }

    #[test]
    fn summary_counts_head_units() {
        let connections = parse("emulator-5554 desktop-head-unit 5277\nemulator-5556 device\n");
        assert_eq!(summary(&connections), "2 connection(s): 1 head unit");
    }

    #[test]
    fn empty_input() {
        assert!(parse("").is_empty());
        assert!(car_apps("").is_empty());
        assert_eq!(summary(&[]), "0 connection(s): 0 head unit");
    }
}
