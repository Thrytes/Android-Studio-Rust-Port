//! Multiple Logcat tabs, each with its own filter.
//!
//! The Logcat panel currently keeps one buffer and one filter set, so looking
//! at a device stream and at an app-only stream at the same time is
//! impossible. A tab here is just a name plus a filter expression; the panel
//! owns one stream per tab. Parsing and editing live in this module so the
//! tab set can be tested without a device.

/// One Logcat view: a display name and the filter it applies.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LogTab {
    pub name: String,
    /// Filter expression; empty means everything.
    pub filter: String,
}

/// Parse a saved tab set.
///
/// One tab per line, as `name = filter`, `name | filter` or a bare `name` for
/// an unfiltered tab. Blank lines and `#` comments are ignored. A duplicated
/// name keeps its first position but takes the last filter, matching how a
/// user expects an edited tab to behave.
pub fn parse(text: &str) -> Vec<LogTab> {
    let mut tabs = Vec::new();
    for raw in text.lines() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let (name, filter) = split_line(line);
        if name.is_empty() {
            continue;
        }
        push_tab(&mut tabs, name, filter);
    }
    tabs
}

/// Split `name<separator>filter`, trying separators that cannot appear in a
/// tab name. `:` is deliberately not a separator because filters use it
/// (`tag:ActivityManager`).
fn split_line(line: &str) -> (&str, &str) {
    for separator in ['|', '=', '\t'] {
        if let Some((name, filter)) = line.split_once(separator) {
            return (name.trim(), filter.trim());
        }
    }
    (line, "")
}

/// Insert a tab, replacing the filter when the name already exists.
fn push_tab(tabs: &mut Vec<LogTab>, name: &str, filter: &str) {
    match tabs.iter_mut().find(|tab| tab.name == name) {
        Some(existing) => existing.filter = filter.to_string(),
        None => tabs.push(LogTab {
            name: name.to_string(),
            filter: filter.to_string(),
        }),
    }
}

/// Return the tab set with one tab added or updated.
///
/// The input is not mutated so the panel can keep the previous set for undo.
pub fn add(tabs: &[LogTab], name: &str, filter: &str) -> Vec<LogTab> {
    let mut next = tabs.to_vec();
    let name = name.trim();
    if !name.is_empty() {
        push_tab(&mut next, name, filter.trim());
    }
    next
}

/// The tab with exactly this name, if present.
pub fn active<'a>(tabs: &'a [LogTab], name: &str) -> Option<&'a LogTab> {
    tabs.iter().find(|tab| tab.name == name)
}

/// One-line description of the tab set.
pub fn summary(tabs: &[LogTab]) -> String {
    if tabs.is_empty() {
        return "no Logcat tabs".to_string();
    }
    let names = tabs
        .iter()
        .map(|tab| {
            if tab.filter.is_empty() {
                tab.name.clone()
            } else {
                format!("{} ({})", tab.name, tab.filter)
            }
        })
        .collect::<Vec<_>>()
        .join(", ");
    format!("{} Logcat tab(s): {names}", tabs.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tab(name: &str, filter: &str) -> LogTab {
        LogTab {
            name: name.to_string(),
            filter: filter.to_string(),
        }
    }

    #[test]
    fn parses_all_three_line_shapes() {
        let text = "# saved tabs\nDevice = emulator-5554\nErrors | level:Error\nAll\n\n";
        assert_eq!(
            parse(text),
            vec![
                tab("Device", "emulator-5554"),
                tab("Errors", "level:Error"),
                tab("All", ""),
            ]
        );
    }

    #[test]
    fn duplicate_names_keep_position_and_last_filter() {
        let text = "Device = first\nErrors = level:Error\nDevice = second";
        assert_eq!(
            parse(text),
            vec![tab("Device", "second"), tab("Errors", "level:Error")]
        );
    }

    #[test]
    fn colon_is_not_a_separator() {
        assert_eq!(
            parse("App: tag:MyTag"),
            vec![tab("App: tag:MyTag", "")]
        );
    }

    #[test]
    fn add_appends_a_new_tab() {
        let tabs = vec![tab("Device", "emulator-5554")];
        let next = add(&tabs, "Errors", "level:Error");
        assert_eq!(next.len(), 2);
        assert_eq!(next[1], tab("Errors", "level:Error"));
        // The original set is untouched.
        assert_eq!(tabs.len(), 1);
    }

    #[test]
    fn add_updates_an_existing_tab() {
        let tabs = vec![tab("Device", "emulator-5554")];
        assert_eq!(add(&tabs, "Device", "emulator-5556"), vec![tab("Device", "emulator-5556")]);
        assert_eq!(add(&tabs, "  ", "ignored"), tabs);
    }

    #[test]
    fn active_matches_the_exact_name() {
        let tabs = vec![tab("Device", "a"), tab("Device 2", "b")];
        assert_eq!(active(&tabs, "Device").map(|t| t.filter.as_str()), Some("a"));
        assert_eq!(active(&tabs, "Device 2").map(|t| t.filter.as_str()), Some("b"));
        assert_eq!(active(&tabs, "Device 3"), None);
    }

    #[test]
    fn summary_lists_names_and_filters() {
        assert_eq!(summary(&[]), "no Logcat tabs");
        let tabs = vec![tab("Device", "emulator-5554"), tab("All", "")];
        assert_eq!(
            summary(&tabs),
            "2 Logcat tab(s): Device (emulator-5554), All"
        );
    }
}
