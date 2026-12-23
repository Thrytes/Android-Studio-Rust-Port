//! Lint rule severity configuration.
//!
//! Android Lint lets a project reclassify individual checks: a rule can be
//! promoted to an error, demoted to a warning or info, or switched off
//! entirely. Keeping the configuration as a plain list of [`RuleSeverity`]
//! values makes it cheap to parse from text, look up a single rule, and render
//! a short summary without any external state.

/// Severities a rule may be set to, in display order.
const SEVERITIES: [&str; 4] = ["error", "warning", "info", "off"];
/// Severity assumed when a rule has no explicit configuration.
const DEFAULT_SEVERITY: &str = "warning";
/// The severity that disables a rule.
const OFF: &str = "off";

/// One lint rule together with its configured severity.
///
/// `severity` is one of `"error"`, `"warning"`, `"info"` or `"off"`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RuleSeverity {
    /// Stable lint check id, for example `HardcodedText`.
    pub id: String,
    /// Configured severity for this rule.
    pub severity: String,
}

/// Severity configuration every project starts with.
///
/// The default set covers the checks Android Studio flags most often. It is
/// sorted by id so consumers see a stable order before project overrides are
/// applied.
pub fn defaults() -> Vec<RuleSeverity> {
    let mut rules = vec![
        rule("HardcodedText", "warning"),
        rule("ContentDescription", "warning"),
        rule("UnusedResources", "warning"),
        rule("NewApi", "error"),
    ];
    rules.sort_by(|a, b| a.id.cmp(&b.id));
    rules
}

/// Parse `RuleId = severity` lines into a rule list.
///
/// Blank lines and lines starting with `#` or `;` are skipped. Entries without
/// `=`, without an id, or with an unknown severity are skipped as well: a typo
/// must not silently change how a check behaves. Later entries win over
/// earlier ones for the same id, and the result is sorted by id.
pub fn parse(text: &str) -> Vec<RuleSeverity> {
    let mut rules = Vec::new();
    for raw in text.lines() {
        let line = raw.trim();
        if line.is_empty() || is_comment(line) {
            continue;
        }
        let (id, severity) = match line.split_once('=') {
            Some(pair) => pair,
            None => continue,
        };
        let id = id.trim();
        // Lint files are written by hand, so accept `ERROR` as `error`.
        let severity = severity.trim().to_ascii_lowercase();
        if id.is_empty() || !is_known_severity(&severity) {
            continue;
        }
        upsert(&mut rules, id, &severity);
    }
    rules
}

/// Return a copy of `rules` with `id` reclassified to `severity`.
///
/// The rule is replaced when already present and appended otherwise; the
/// result is sorted by id.
pub fn set(rules: &[RuleSeverity], id: &str, severity: &str) -> Vec<RuleSeverity> {
    let mut updated = rules.to_vec();
    upsert(&mut updated, id, severity);
    updated
}

/// Severity configured for `id`, or `"warning"` when the rule is unknown.
pub fn get(rules: &[RuleSeverity], id: &str) -> String {
    rules
        .iter()
        .find(|rule| rule.id == id)
        .map(|rule| rule.severity.clone())
        .unwrap_or_else(|| DEFAULT_SEVERITY.to_string())
}

/// Return a copy of `rules` with `id` switched off.
pub fn disable(rules: &[RuleSeverity], id: &str) -> Vec<RuleSeverity> {
    set(rules, id, OFF)
}

/// Rules that still run, in their existing order.
pub fn enabled(rules: &[RuleSeverity]) -> Vec<&RuleSeverity> {
    rules.iter().filter(|rule| rule.severity != OFF).collect()
}

/// One-line description such as `4 rule(s): 1 error, 2 warning, 1 off`.
///
/// Only non-zero buckets are shown, which keeps the line short for the common
/// case where most severities are unused.
pub fn summary(rules: &[RuleSeverity]) -> String {
    let count = |severity: &str| {
        rules
            .iter()
            .filter(|rule| rule.severity == severity)
            .count()
    };
    let parts: Vec<String> = SEVERITIES
        .iter()
        .filter_map(|severity| {
            let n = count(severity);
            (n > 0).then(|| format!("{n} {severity}"))
        })
        .collect();
    if parts.is_empty() {
        return format!("{} rule(s)", rules.len());
    }
    format!("{} rule(s): {}", rules.len(), parts.join(", "))
}

/// Whether `severity` is one of `error`, `warning`, `info` or `off`.
pub fn is_known_severity(severity: &str) -> bool {
    SEVERITIES.contains(&severity)
}

/// Build one rule entry.
fn rule(id: &str, severity: &str) -> RuleSeverity {
    RuleSeverity {
        id: id.to_string(),
        severity: severity.to_string(),
    }
}

/// Insert or replace a rule in `rules`, keeping the list sorted by id.
fn upsert(rules: &mut Vec<RuleSeverity>, id: &str, severity: &str) {
    let id = id.trim();
    if id.is_empty() {
        return;
    }
    let severity = severity.trim().to_ascii_lowercase();
    match rules.iter_mut().find(|rule| rule.id == id) {
        Some(rule) => rule.severity = severity,
        None => rules.push(RuleSeverity {
            id: id.to_string(),
            severity,
        }),
    }
    // Sorting on every change keeps parse and set consistent without callers
    // having to re-sort afterwards.
    rules.sort_by(|a, b| a.id.cmp(&b.id));
}

/// Whether a line is a full-line comment.
fn is_comment(line: &str) -> bool {
    line.starts_with('#') || line.starts_with(';')
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_contain_the_core_rules() {
        let rules = defaults();
        assert_eq!(rules.len(), 4);
        assert_eq!(get(&rules, "HardcodedText"), "warning");
        assert_eq!(get(&rules, "ContentDescription"), "warning");
        assert_eq!(get(&rules, "UnusedResources"), "warning");
        assert_eq!(get(&rules, "NewApi"), "error");
        // Sorted by id so callers can rely on the order.
        let ids: Vec<&str> = rules.iter().map(|rule| rule.id.as_str()).collect();
        assert_eq!(
            ids,
            vec![
                "ContentDescription",
                "HardcodedText",
                "NewApi",
                "UnusedResources"
            ]
        );
    }

    #[test]
    fn parse_reads_two_lines() {
        let rules = parse("HardcodedText = error\nUnusedResources = info\n");
        assert_eq!(rules.len(), 2);
        assert_eq!(rules[0].id, "HardcodedText");
        assert_eq!(rules[0].severity, "error");
        assert_eq!(rules[1].id, "UnusedResources");
        assert_eq!(rules[1].severity, "info");
    }

    #[test]
    fn parse_skips_comments_and_invalid_severities() {
        let rules = parse(
            "\
# a comment
; another comment
HardcodedText = error
UnusedResources = bogus
NewApi =
= warning
MissingEquals
NewApi = ERROR
",
        );
        // Only the two valid entries survive; ERROR is normalized to error.
        assert_eq!(rules.len(), 2);
        assert_eq!(get(&rules, "HardcodedText"), "error");
        assert_eq!(get(&rules, "NewApi"), "error");
        assert!(!rules.iter().any(|rule| rule.id == "UnusedResources"));
    }

    #[test]
    fn set_replaces_existing_rule() {
        let rules = defaults();
        let updated = set(&rules, "HardcodedText", "error");
        assert_eq!(updated.len(), rules.len());
        assert_eq!(get(&updated, "HardcodedText"), "error");
        // The input list is left untouched.
        assert_eq!(get(&rules, "HardcodedText"), "warning");
    }

    #[test]
    fn set_appends_new_rule_in_sorted_position() {
        let rules = defaults();
        let updated = set(&rules, "ZebraCheck", "info");
        assert_eq!(updated.len(), rules.len() + 1);
        assert_eq!(updated.last().unwrap().id, "ZebraCheck");
        assert_eq!(get(&updated, "ZebraCheck"), "info");

        let first = set(&updated, "AaaCheck", "off");
        assert_eq!(first.first().unwrap().id, "AaaCheck");
    }

    #[test]
    fn get_known_and_unknown() {
        let rules = defaults();
        assert_eq!(get(&rules, "NewApi"), "error");
        // Unknown rules fall back to warning rather than disappearing.
        assert_eq!(get(&rules, "NoSuchRule"), "warning");
    }

    #[test]
    fn disable_turns_rule_off() {
        let rules = disable(&defaults(), "NewApi");
        assert_eq!(get(&rules, "NewApi"), "off");
        assert!(enabled(&rules).iter().all(|rule| rule.id != "NewApi"));
    }

    #[test]
    fn enabled_filters_off_rules() {
        let rules = vec![rule("A", "error"), rule("B", "off"), rule("C", "warning")];
        let ids: Vec<&str> = enabled(&rules)
            .iter()
            .map(|rule| rule.id.as_str())
            .collect();
        assert_eq!(ids, vec!["A", "C"]);
    }

    #[test]
    fn summary_counts_each_severity() {
        let rules = vec![
            rule("A", "error"),
            rule("B", "warning"),
            rule("C", "warning"),
            rule("D", "off"),
        ];
        assert_eq!(summary(&rules), "4 rule(s): 1 error, 2 warning, 1 off");
        assert_eq!(summary(&[]), "0 rule(s)");
    }

    #[test]
    fn is_known_severity_accepts_only_the_four_values() {
        for severity in ["error", "warning", "info", "off"] {
            assert!(is_known_severity(severity), "{severity} should be known");
        }
        assert!(!is_known_severity("bogus"));
        assert!(!is_known_severity(""));
        // Values from parse are normalized before this check.
        assert!(!is_known_severity("ERROR"));
    }
}
