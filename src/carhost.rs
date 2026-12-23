//! Car App Library host testing helpers.
//!
//! A templated car app only renders when the host (the Desktop Head Unit or a
//! real head unit) speaks an API level at least as new as the app's. This
//! module parses a host inventory, decides compatibility, extracts the host's
//! template rejection reason from a log, builds the adb command that launches
//! the app on a chosen host, and formats a one-line summary. Everything is
//! std only and never panics on bad input.

/// One car app host: its display name and the Car App API level it supports.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Host {
    pub name: String,
    pub api: u32,
}

/// Parse `host=Dhu api=7` lines into hosts sorted by name.
///
/// Both keys may appear in either order on a line, and lines missing either
/// key (or carrying a non-numeric api) are skipped so pasted logs with extra
/// text still work. Sorting by name keeps output stable across runs.
pub fn parse(text: &str) -> Vec<Host> {
    let mut hosts = Vec::new();
    for line in text.lines() {
        let mut name = None;
        let mut api = None;
        for token in line.split_whitespace() {
            if let Some(value) = token.strip_prefix("host=") {
                name = Some(value.to_string());
            } else if let Some(value) = token.strip_prefix("api=") {
                api = value.parse().ok();
            }
        }
        if let (Some(name), Some(api)) = (name, api) {
            hosts.push(Host { name, api });
        }
    }
    hosts.sort_by(|a, b| a.name.cmp(&b.name));
    hosts
}

/// Whether `host` supports an app built against `app_api`.
///
/// A host can run apps targeting older API levels, never newer ones.
pub fn compatible(host: &Host, app_api: u32) -> bool {
    host.api >= app_api
}

/// The host's reason for rejecting a template, if the log contains one.
///
/// Only the first `Template rejected:` occurrence counts, and only the rest of
/// that line is the reason: following log lines belong to other events.
pub fn rejection_reason(text: &str) -> Option<String> {
    let (_, rest) = text.split_once("Template rejected:")?;
    let reason = rest.lines().next().unwrap_or("").trim();
    (!reason.is_empty()).then(|| reason.to_string())
}

/// adb command that launches `component` on the host reached via `serial`.
pub fn launch_command(serial: &str, component: &str) -> String {
    format!("adb -s {serial} shell am start -a androidx.car.app.CAR_APP -n {component}")
}

/// One-line host inventory: `2 host(s): DesktopHeadUnit, Dhu`.
pub fn summary(hosts: &[Host]) -> String {
    let names: Vec<&str> = hosts.iter().map(|host| host.name.as_str()).collect();
    format!("{} host(s): {}", hosts.len(), names.join(", "))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_two_sorted() {
        let text = "host=Dhu api=7\nhost=DesktopHeadUnit api=9\n";
        let hosts = parse(text);
        let names: Vec<&str> = hosts.iter().map(|host| host.name.as_str()).collect();
        assert_eq!(names, ["DesktopHeadUnit", "Dhu"]);
        assert_eq!(hosts[0].api, 9);
    }

    #[test]
    fn parse_skips_incomplete_lines() {
        assert!(parse("host=Dhu\napi=7\nhost=Dhu api=old\n").is_empty());
    }

    #[test]
    fn compatible_true_and_false() {
        let host = Host {
            name: "Dhu".to_string(),
            api: 7,
        };
        assert!(compatible(&host, 7));
        assert!(compatible(&host, 6));
        assert!(!compatible(&host, 8));
    }

    #[test]
    fn rejection_reason_found() {
        let text = "I/car: Template rejected: missing permission\nI/car: Template rejected: second";
        assert_eq!(
            rejection_reason(text),
            Some("missing permission".to_string())
        );
    }

    #[test]
    fn rejection_reason_none() {
        assert_eq!(rejection_reason("I/car: Template accepted"), None);
        assert_eq!(rejection_reason("Template rejected:   "), None);
    }

    #[test]
    fn launch_command_uses_serial_and_component() {
        assert_eq!(
            launch_command("emulator-5554", "com.example/.CarActivity"),
            "adb -s emulator-5554 shell am start -a androidx.car.app.CAR_APP -n com.example/.CarActivity"
        );
    }

    #[test]
    fn summary_lists_names() {
        let hosts = parse("host=Dhu api=7\nhost=DesktopHeadUnit api=9\n");
        assert_eq!(summary(&hosts), "2 host(s): DesktopHeadUnit, Dhu");
    }

    #[test]
    fn empty_input() {
        assert!(parse("").is_empty());
        assert_eq!(rejection_reason(""), None);
        assert_eq!(summary(&[]), "0 host(s): ");
    }
}
