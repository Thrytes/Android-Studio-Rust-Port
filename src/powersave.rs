//! Power save mode (RS-769).
//!
//! While the user types, background analysis services are suspended so their
//! work does not compete with the editor. Ending the mode restores the same
//! services, which is why [`Mode`] keeps their names instead of only a flag.
//!
//! Everything is std only and free of crate references, so the file can be
//! compiled and tested on its own as a crate root.

/// The state of power save mode and the analysis services it suspended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Mode {
    /// Whether power save mode is active.
    pub enabled: bool,
    /// Services suspended while the mode is active.
    pub suspended: Vec<String>,
}

/// Enter power save mode with `services` suspended.
pub fn enter(services: &[String]) -> Mode {
    let mut suspended = services.to_vec();
    // A stable order keeps summaries and the eventual restore list predictable.
    suspended.sort();
    Mode {
        enabled: true,
        suspended,
    }
}

/// Parse `power-save on suspended=lint,indexing` or an off form.
///
/// Anything that is not an explicit `power-save on` line is treated as off, so
/// empty or unfamiliar status text cannot accidentally suspend analysis.
pub fn parse(text: &str) -> Mode {
    let line = text
        .lines()
        .map(str::trim)
        .find(|line| line.starts_with("power-save"))
        .unwrap_or("");

    let mut words = line.split_whitespace();
    if words.next() != Some("power-save") || words.next() != Some("on") {
        return Mode {
            enabled: false,
            suspended: Vec::new(),
        };
    }

    let mut suspended = Vec::new();
    for word in words {
        let Some(list) = word.strip_prefix("suspended=") else {
            continue;
        };
        suspended.extend(
            list.split(',')
                .map(str::trim)
                .filter(|service| !service.is_empty())
                .map(str::to_string),
        );
    }

    Mode {
        enabled: true,
        suspended,
    }
}

/// Whether background analysis is suspended while the user types.
pub fn typing(mode: &Mode) -> bool {
    // Entering the mode suspends analysis as a whole, even before a specific
    // service has been named.
    mode.enabled
}

/// Whether `service` may run in the current mode.
pub fn should_run(mode: &Mode, service: &str) -> bool {
    !(mode.enabled && mode.suspended.iter().any(|item| item == service))
}

/// Services to restore when power save mode ends.
pub fn exit(mode: &Mode) -> Vec<String> {
    if mode.enabled {
        mode.suspended.clone()
    } else {
        Vec::new()
    }
}

/// One-line description of the mode for the UI.
pub fn summary(mode: &Mode) -> String {
    if mode.enabled {
        format!(
            "power save on: {} service(s) suspended",
            mode.suspended.len()
        )
    } else {
        "power save off".to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(values: &[&str]) -> Vec<String> {
        values.iter().map(|value| value.to_string()).collect()
    }

    #[test]
    fn enter_sorts_services() {
        let mode = enter(&names(&["lint", "indexing"]));

        assert!(mode.enabled);
        assert_eq!(mode.suspended, names(&["indexing", "lint"]));
    }

    #[test]
    fn parse_reads_on() {
        let mode = parse("power-save on suspended=lint,indexing");

        assert!(mode.enabled);
        assert_eq!(mode.suspended, names(&["lint", "indexing"]));
    }

    #[test]
    fn parse_reads_off() {
        assert_eq!(
            parse("power-save off"),
            Mode {
                enabled: false,
                suspended: Vec::new(),
            }
        );
    }

    #[test]
    fn parse_defaults_to_off() {
        assert_eq!(
            parse("something else"),
            Mode {
                enabled: false,
                suspended: Vec::new(),
            }
        );
    }

    #[test]
    fn typing_follows_the_mode() {
        assert!(typing(&enter(&names(&["lint"]))));
        assert!(!typing(&parse("power-save off")));
    }

    #[test]
    fn should_run_skips_a_suspended_service() {
        assert!(!should_run(&enter(&names(&["lint"])), "lint"));
    }

    #[test]
    fn should_run_keeps_other_services() {
        assert!(should_run(&enter(&names(&["lint"])), "indexing"));
    }

    #[test]
    fn exit_restores_the_suspended_services() {
        assert_eq!(
            exit(&enter(&names(&["lint", "indexing"]))),
            names(&["indexing", "lint"])
        );
    }

    #[test]
    fn exit_is_empty_when_disabled() {
        assert!(exit(&parse("power-save off")).is_empty());
    }

    #[test]
    fn summary_describes_both_modes() {
        assert_eq!(
            summary(&enter(&names(&["lint", "indexing"]))),
            "power save on: 2 service(s) suspended"
        );
        assert_eq!(summary(&parse("power-save off")), "power save off");
    }

    #[test]
    fn empty_text_is_off() {
        assert_eq!(
            parse(""),
            Mode {
                enabled: false,
                suspended: Vec::new(),
            }
        );
    }
}
