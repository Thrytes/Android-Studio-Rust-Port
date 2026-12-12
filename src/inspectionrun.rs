//! Project inspection runner: resolves an inspection profile, narrows the
//! files to inspect, and groups the findings the user has to review.
//!
//! A profile is deliberately plain text. Rules are enabled by default and only
//! the literal value `off` disables one, so an unknown severity stays visible
//! instead of silently switching an inspection off. Findings are `(rule, path)`
//! pairs: the severity belongs to the rule, not to every hit, and keeping the
//! pair small makes the Problems view cheap to sort and deduplicate.

use std::collections::{BTreeMap, BTreeSet};

/// One inspection rule from a profile.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rule {
    pub id: String,
    pub enabled: bool,
    pub severity: String,
}

/// A named set of inspection rules.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Profile {
    pub name: String,
    pub rules: Vec<Rule>,
}

/// Parse the small INI-like profile format used by the inspection runner.
///
/// `[profile]` names the profile, and every other `key = value` line declares a
/// rule. Section headers are ignored because profiles in the wild put rules
/// both directly under `[profile]` and under a separate `[rules]` section.
pub fn parse_profile(text: &str) -> Profile {
    let mut profile = Profile {
        name: String::new(),
        rules: Vec::new(),
    };

    for raw in text.lines() {
        let line = strip_comment(raw).trim();
        if line.is_empty() || line.starts_with('[') {
            continue;
        }

        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        let key = key.trim();
        let value = unquote(value.trim());
        if key.is_empty() || value.is_empty() {
            continue;
        }

        if key.eq_ignore_ascii_case("name") {
            profile.name = value;
        } else {
            // Only `off` disables a rule; a typo in a severity must not hide
            // findings the user expected to see.
            let enabled = !value.eq_ignore_ascii_case("off");
            profile.rules.push(Rule {
                id: key.to_string(),
                enabled,
                severity: value,
            });
        }
    }

    profile
}

/// Paths under `prefix`, with separators normalized to `/` and sorted.
pub fn scope(paths: &[String], prefix: &str) -> Vec<String> {
    let prefix = normalize_slashes(prefix);
    let mut scoped: Vec<String> = paths
        .iter()
        .map(|path| normalize_slashes(path))
        .filter(|path| path.starts_with(&prefix))
        .collect();
    scoped.sort();
    scoped
}

/// Keep findings whose rule is enabled in `profile`.
///
/// Findings for rules the profile does not mention are dropped: an inspection
/// run may carry stale results from an older profile, and showing them would
/// contradict the profile the user selected.
pub fn run(profile: &Profile, findings: &[(String, String)]) -> Vec<(String, String)> {
    let mut kept: Vec<(String, String)> = findings
        .iter()
        .filter(|(rule, _)| {
            profile
                .rules
                .iter()
                .any(|candidate| candidate.enabled && candidate.id.as_str() == rule.as_str())
        })
        .cloned()
        .collect();
    kept.sort();
    kept.dedup();
    kept
}

/// Group findings by rule, with each rule's paths sorted.
pub fn group(findings: &[(String, String)]) -> Vec<(String, Vec<&str>)> {
    let mut grouped: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    for (rule, path) in findings {
        grouped.entry(rule.as_str()).or_default().push(path.as_str());
    }

    grouped
        .into_iter()
        .map(|(rule, mut paths)| {
            paths.sort();
            (rule.to_string(), paths)
        })
        .collect()
}

/// One-line count for the Problems view header.
pub fn summary(findings: &[(String, String)]) -> String {
    let rules: BTreeSet<&str> = findings.iter().map(|(rule, _)| rule.as_str()).collect();
    format!(
        "{} finding(s) in {} rule(s)",
        findings.len(),
        rules.len()
    )
}

/// Forward slashes on every platform, so Windows and POSIX paths compare the
/// same way when a scope prefix is applied.
fn normalize_slashes(path: &str) -> String {
    path.replace('\\', "/")
}

/// Drop a full-line or trailing `#`/`;` comment.
fn strip_comment(line: &str) -> &str {
    for (index, ch) in line.char_indices() {
        if ch != '#' && ch != ';' {
            continue;
        }
        let before = &line[..index];
        if before.trim().is_empty() || before.ends_with(char::is_whitespace) {
            return before;
        }
    }
    line
}

/// Remove matching single or double quotes around a profile value.
fn unquote(value: &str) -> String {
    for quote in ['"', '\''] {
        if let Some(inner) = value.strip_prefix(quote).and_then(|v| v.strip_suffix(quote)) {
            return inner.to_string();
        }
    }
    value.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pair(rule: &str, path: &str) -> (String, String) {
        (rule.to_string(), path.to_string())
    }

    #[test]
    fn parses_profile_name_and_rules() {
        let profile = parse_profile(
            "[profile]\nname = Default\nHardcodedText = error\nUnusedResources = warning\n",
        );

        assert_eq!(profile.name, "Default");
        assert_eq!(profile.rules.len(), 2);
        assert_eq!(profile.rules[0].id, "HardcodedText");
        assert_eq!(profile.rules[0].severity, "error");
        assert!(profile.rules[0].enabled);
        assert_eq!(profile.rules[1].id, "UnusedResources");
        assert_eq!(profile.rules[1].severity, "warning");
        assert!(profile.rules[1].enabled);
    }

    #[test]
    fn off_rule_is_disabled() {
        let profile = parse_profile("[profile]\nname = Default\nUnusedResources = off\n");

        assert_eq!(profile.rules.len(), 1);
        assert_eq!(profile.rules[0].id, "UnusedResources");
        assert!(!profile.rules[0].enabled);
    }

    #[test]
    fn scope_filters_and_normalizes_slashes() {
        let paths = vec![
            "app\\src\\B.kt".to_string(),
            "app/src/A.kt".to_string(),
            "other/C.kt".to_string(),
            "app/other/D.kt".to_string(),
        ];

        assert_eq!(
            scope(&paths, "app/src"),
            vec!["app/src/A.kt", "app/src/B.kt"]
        );
        assert_eq!(scope(&paths, "other\\"), vec!["other/C.kt"]);
    }

    #[test]
    fn run_keeps_enabled_rules_only() {
        let profile = Profile {
            name: "Default".to_string(),
            rules: vec![
                Rule {
                    id: "HardcodedText".to_string(),
                    enabled: true,
                    severity: "error".to_string(),
                },
                Rule {
                    id: "UnusedResources".to_string(),
                    enabled: false,
                    severity: "warning".to_string(),
                },
            ],
        };
        let findings = vec![
            pair("UnusedResources", "res/values/strings.xml"),
            pair("HardcodedText", "src/Main.kt"),
            pair("UnknownRule", "src/Other.kt"),
        ];

        assert_eq!(
            run(&profile, &findings),
            vec![pair("HardcodedText", "src/Main.kt")]
        );
    }

    #[test]
    fn run_sorts_and_deduplicates() {
        let profile = Profile {
            name: "Default".to_string(),
            rules: vec![Rule {
                id: "Rule".to_string(),
                enabled: true,
                severity: "error".to_string(),
            }],
        };
        let findings = vec![
            pair("Rule", "z.kt"),
            pair("Rule", "a.kt"),
            pair("Rule", "z.kt"),
        ];

        assert_eq!(
            run(&profile, &findings),
            vec![pair("Rule", "a.kt"), pair("Rule", "z.kt")]
        );
    }

    #[test]
    fn group_orders_rules_and_paths() {
        let findings = vec![
            pair("B", "z.kt"),
            pair("A", "b.kt"),
            pair("A", "a.kt"),
        ];

        let grouped = group(&findings);

        assert_eq!(grouped.len(), 2);
        assert_eq!(grouped[0].0, "A");
        assert_eq!(grouped[0].1, vec!["a.kt", "b.kt"]);
        assert_eq!(grouped[1].0, "B");
        assert_eq!(grouped[1].1, vec!["z.kt"]);
    }

    #[test]
    fn summary_counts_findings_and_distinct_rules() {
        let findings = vec![
            pair("A", "one.kt"),
            pair("A", "two.kt"),
            pair("B", "one.kt"),
            pair("B", "two.kt"),
            pair("C", "three.kt"),
        ];

        assert_eq!(summary(&findings), "5 finding(s) in 3 rule(s)");
    }

    #[test]
    fn empty_inputs_produce_empty_results() {
        assert!(parse_profile("").rules.is_empty());
        assert!(scope(&[], "src").is_empty());
        assert!(run(
            &Profile {
                name: String::new(),
                rules: Vec::new(),
            },
            &[]
        )
        .is_empty());
        assert!(group(&[]).is_empty());
        assert_eq!(summary(&[]), "0 finding(s) in 0 rule(s)");
    }
}
