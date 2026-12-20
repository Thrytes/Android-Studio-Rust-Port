//! Scheduling constraints for a queued worker.
//!
//! `dumpsys jobscheduler` prints a job's requirements as
//! `Constraints: NetworkType.UNMETERED, RequiresCharging`. The Background Task
//! Inspector needs to explain why such a job has not run yet, so this module
//! normalizes the platform names, describes each constraint, and reports the
//! first one the device does not satisfy. Everything is std-only string
//! handling, so the module compiles and tests as its own crate root.

use std::collections::BTreeSet;

/// Parse every `Constraints:` line in a jobscheduler dump.
///
/// Names are normalized to the inspector's lowercase kebab-case vocabulary,
/// then deduplicated and sorted. Empty or placeholder values (`none`, `null`)
/// are ignored, and malformed lines simply contribute nothing.
pub fn parse(text: &str) -> Vec<String> {
    let mut constraints = BTreeSet::new();

    for line in text.lines() {
        let Some((key, value)) = line.split_once(':') else {
            continue;
        };
        if !key.trim().eq_ignore_ascii_case("constraints") {
            continue;
        }

        for raw in value.split(',') {
            if let Some(constraint) = normalize(raw) {
                constraints.insert(constraint);
            }
        }
    }

    constraints.into_iter().collect()
}

/// Human-readable category for one normalized constraint.
pub fn describe(constraint: &str) -> &'static str {
    let constraint = constraint.trim();

    // Network constraints all carry the `network-` prefix, including future
    // network types this module does not know yet.
    if constraint
        .get(..8)
        .is_some_and(|prefix| prefix.eq_ignore_ascii_case("network-"))
    {
        return "network";
    }
    if constraint.eq_ignore_ascii_case("charging") {
        return "charging";
    }
    if constraint.eq_ignore_ascii_case("battery-not-low") {
        return "battery not low";
    }
    if constraint.eq_ignore_ascii_case("storage-not-low") {
        return "storage not low";
    }
    "unknown"
}

/// First constraint the device state does not satisfy, phrased for the UI.
///
/// `state` holds `(constraint, satisfied)` pairs. A constraint with no entry is
/// treated as unmet: a missing status is not proof that the requirement is
/// satisfied, and showing it as a blocker is safer than silently running.
pub fn blocking(constraints: &[String], state: &[(String, bool)]) -> Option<String> {
    constraints
        .iter()
        .find(|constraint| !satisfied(constraint, state))
        .map(|constraint| format!("waiting for {}", describe(constraint)))
}

/// Every unsatisfied constraint with its category, in list order.
///
/// [`blocking`] answers "why not now" with one reason; this is the full list
/// for the details panel, where several requirements can be missing at once.
pub fn unmet(constraints: &[String], state: &[(String, bool)]) -> Vec<(String, &'static str)> {
    constraints
        .iter()
        .filter(|constraint| !satisfied(constraint, state))
        .map(|constraint| (constraint.clone(), describe(constraint)))
        .collect()
}

/// Command that dumps the scheduler state for one device.
pub fn command(serial: &str) -> String {
    format!("adb -s {serial} shell dumpsys jobscheduler")
}

/// One-line constraint overview, e.g.
/// `3 constraint(s), 1 blocking: waiting for network`.
pub fn summary(constraints: &[String], state: &[(String, bool)]) -> String {
    let unmet = constraints
        .iter()
        .filter(|constraint| !satisfied(constraint, state))
        .count();

    match blocking(constraints, state) {
        Some(reason) => format!(
            "{} constraint(s), {} blocking: {reason}",
            constraints.len(),
            unmet
        ),
        None => format!("{} constraint(s), 0 blocking", constraints.len()),
    }
}

/// Whether `state` explicitly marks `constraint` as satisfied.
fn satisfied(constraint: &str, state: &[(String, bool)]) -> bool {
    state
        .iter()
        .find(|(name, _)| name.eq_ignore_ascii_case(constraint))
        .is_some_and(|(_, satisfied)| *satisfied)
}

/// Trim the punctuation that surrounds a constraint in a dump, then normalize.
fn normalize(raw: &str) -> Option<String> {
    let raw = raw.trim().trim_matches(|ch: char| {
        ch.is_whitespace()
            || matches!(ch, '[' | ']' | '(' | ')' | '{' | '}' | '"' | '\'' | ';')
    });
    if raw.is_empty() {
        return None;
    }

    let lower = raw.to_ascii_lowercase();
    if matches!(
        lower.as_str(),
        "none" | "null" | "n/a" | "no constraints" | "[]" | "{}"
    ) {
        return None;
    }

    // `NetworkType` is an enum, not a requirement: `NetworkType.UNMETERED`
    // means the network must be unmetered, not that the network type is
    // itself a constraint named "network-type".
    if let Some((kind, value)) = raw.split_once('.') {
        if kind.trim().eq_ignore_ascii_case("NetworkType") {
            let value = kebab(value);
            if !value.is_empty() {
                return Some(format!("network-{value}"));
            }
        }
    }

    let normalized = kebab(raw);
    if normalized.is_empty() {
        return None;
    }

    // WorkManager names requirements with a `Requires` verb, while the
    // inspector shows the thing required: `RequiresCharging` -> `charging`.
    let normalized = normalized.strip_prefix("requires-").unwrap_or(&normalized);
    Some(match normalized {
        "charge" => "charging".to_string(),
        _ => normalized.to_string(),
    })
}

/// Lowercase kebab-case, splitting camelCase and collapsing separators.
fn kebab(text: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::new();

    for (index, ch) in chars.iter().copied().enumerate() {
        if ch.is_ascii_alphanumeric() {
            let previous = index.checked_sub(1).and_then(|i| chars.get(i)).copied();
            let next = chars.get(index + 1).copied();
            // Start a new word at a lower/digit -> upper boundary, and before
            // the last capital of an acronym followed by a lowercase word
            // (`URLType` -> `url-type`).
            let starts_word = ch.is_ascii_uppercase()
                && !out.is_empty()
                && !out.ends_with('-')
                && (previous.is_some_and(|p| p.is_ascii_lowercase() || p.is_ascii_digit())
                    || (previous.is_some_and(|p| p.is_ascii_uppercase())
                        && next.is_some_and(|n| n.is_ascii_lowercase())));
            if starts_word {
                out.push('-');
            }
            out.push(ch.to_ascii_lowercase());
        } else if !out.is_empty() && !out.ends_with('-') {
            // Dot, underscore, space and friends all become one dash; repeated
            // separators collapse instead of producing empty segments.
            out.push('-');
        }
    }

    out.trim_matches('-').to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn constraints(items: &[&str]) -> Vec<String> {
        items.iter().map(|item| item.to_string()).collect()
    }

    fn state(items: &[(&str, bool)]) -> Vec<(String, bool)> {
        items
            .iter()
            .map(|(name, satisfied)| (name.to_string(), *satisfied))
            .collect()
    }

    #[test]
    fn parses_two_constraints_sorted() {
        assert_eq!(
            parse("Constraints: NetworkType.UNMETERED, RequiresCharging"),
            constraints(&["charging", "network-unmetered"])
        );
    }

    #[test]
    fn parses_no_constraints() {
        assert!(parse("No constraints").is_empty());
        assert!(parse("Constraints: none").is_empty());
        assert!(parse("Constraints:").is_empty());
    }

    #[test]
    fn dedupes_constraints_across_lines() {
        let text = "Constraints: RequiresCharging, NetworkType.UNMETERED\n\
                    Constraints: RequiresCharging";

        assert_eq!(
            parse(text),
            constraints(&["charging", "network-unmetered"])
        );
    }

    #[test]
    fn describes_each_constraint() {
        assert_eq!(describe("network-unmetered"), "network");
        assert_eq!(describe("network-connected"), "network");
        assert_eq!(describe("charging"), "charging");
        assert_eq!(describe("battery-not-low"), "battery not low");
        assert_eq!(describe("storage-not-low"), "storage not low");
        assert_eq!(describe("device-idle"), "unknown");
    }

    #[test]
    fn blocking_reports_first_unmet() {
        let constraints = constraints(&["network-unmetered", "charging", "battery-not-low"]);
        let state = state(&[
            ("network-unmetered", true),
            ("charging", false),
            ("battery-not-low", false),
        ]);

        assert_eq!(
            blocking(&constraints, &state),
            Some("waiting for charging".to_string())
        );
    }

    #[test]
    fn no_blocking_when_all_constraints_are_met() {
        let constraints = constraints(&["network-unmetered", "charging"]);
        let state = state(&[("network-unmetered", true), ("charging", true)]);

        assert_eq!(blocking(&constraints, &state), None);
    }

    #[test]
    fn unmet_lists_every_missing_requirement() {
        let required = constraints(&["network-unmetered", "charging", "battery-not-low"]);
        let state = state(&[
            ("network-unmetered", false),
            ("charging", true),
            ("battery-not-low", false),
        ]);

        assert_eq!(
            unmet(&required, &state),
            vec![
                ("network-unmetered".to_string(), "network"),
                ("battery-not-low".to_string(), "battery not low"),
            ]
        );
        // A constraint without a reported status is not assumed satisfied.
        assert_eq!(unmet(&constraints(&["device-idle"]), &[]).len(), 1);
    }

    #[test]
    fn command_targets_serial() {
        assert_eq!(
            command("emulator-5554"),
            "adb -s emulator-5554 shell dumpsys jobscheduler"
        );
    }

    #[test]
    fn summary_names_first_blocker() {
        let constraints = constraints(&["network-unmetered", "charging", "battery-not-low"]);
        let state = state(&[
            ("network-unmetered", false),
            ("charging", true),
            ("battery-not-low", true),
        ]);

        assert_eq!(
            summary(&constraints, &state),
            "3 constraint(s), 1 blocking: waiting for network"
        );
    }

    #[test]
    fn empty_text_has_no_constraints() {
        assert!(parse("").is_empty());
        assert_eq!(blocking(&[], &[]), None);
        assert_eq!(summary(&[], &[]), "0 constraint(s), 0 blocking");
    }
}
