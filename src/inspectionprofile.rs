//! Inspection profile configuration.
//!
//! A profile stores rule severities at two scopes: the IDE level is the shared
//! default, and the project level overrides individual rules. Keeping both
//! scopes as separate lists lets the settings UI show an inherited value next
//! to an explicit project override, while [`effective`] resolves the pair only
//! when a consumer needs the final severity.

/// Name used when the profile text does not declare one.
const DEFAULT_NAME: &str = "MyProfile";
/// The only severity that disables a rule; every other value keeps it enabled.
const OFF: &str = "off";

/// One inspection rule together with its configured severity.
///
/// `severity` is one of `"error"`, `"warning"`, `"info"` or `"off"`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RuleSetting {
    /// Stable rule identifier, for example `HardcodedText`.
    pub id: String,
    /// Configured severity for this rule.
    pub severity: String,
}

/// A named inspection profile with project overrides over IDE defaults.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Profile {
    /// Display name shown in the settings dialog.
    pub name: String,
    /// Rules configured for this project; these win over `ide_level`.
    pub project_level: Vec<RuleSetting>,
    /// Rules configured for the whole IDE installation.
    pub ide_level: Vec<RuleSetting>,
}

/// Parse the INI-like profile text into a [`Profile`].
///
/// The format is an optional `name = ...` line followed by `[project]` and
/// `[ide]` sections of `RuleId = severity` entries. Blank lines and lines
/// starting with `#` or `;` are ignored, and severities are lowercased so
/// `OFF` and `off` mean the same thing.
pub fn parse(text: &str) -> Profile {
    let mut profile = Profile {
        name: DEFAULT_NAME.to_string(),
        project_level: Vec::new(),
        ide_level: Vec::new(),
    };
    // Empty until the first section header: only the profile name is valid
    // before that point.
    let mut section = String::new();
    for raw in text.lines() {
        let line = raw.trim();
        if line.is_empty() || is_comment(line) {
            continue;
        }
        if let Some(header) = line
            .strip_prefix('[')
            .and_then(|rest| rest.strip_suffix(']'))
        {
            section = header.trim().to_ascii_lowercase();
            continue;
        }
        let (key, value) = match line.split_once('=') {
            Some(pair) => pair,
            None => continue,
        };
        let key = key.trim();
        let value = value.trim();
        if key.is_empty() {
            continue;
        }
        if section.is_empty() {
            if key.eq_ignore_ascii_case("name") {
                profile.name = value.to_string();
            }
        } else if section == "project" {
            upsert(&mut profile.project_level, key, value);
        } else if section == "ide" {
            upsert(&mut profile.ide_level, key, value);
        }
    }
    profile
}

/// Resolve the severity that applies to `id`.
///
/// The project level wins over the IDE level; when neither list knows the
/// rule the result is `None`.
pub fn effective(profile: &Profile, id: &str) -> Option<RuleSetting> {
    if let Some(rule) = profile.project_level.iter().find(|rule| rule.id == id) {
        return Some(rule.clone());
    }
    profile.ide_level.iter().find(|rule| rule.id == id).cloned()
}

/// Return a copy of `profile` with `id` set at the project level.
///
/// The rule is replaced when already present and appended otherwise; the list
/// stays sorted by id.
pub fn set_project(profile: &Profile, id: &str, severity: &str) -> Profile {
    let mut updated = profile.clone();
    upsert(&mut updated.project_level, id, severity);
    updated
}

/// Return a copy of `profile` with `id` set at the IDE level.
///
/// The rule is replaced when already present and appended otherwise; the list
/// stays sorted by id.
pub fn set_ide(profile: &Profile, id: &str, severity: &str) -> Profile {
    let mut updated = profile.clone();
    upsert(&mut updated.ide_level, id, severity);
    updated
}

/// Ids of every rule whose effective severity is not `off`, sorted.
pub fn enabled_ids(profile: &Profile) -> Vec<String> {
    let mut ids: Vec<String> = profile
        .project_level
        .iter()
        .chain(profile.ide_level.iter())
        .map(|rule| rule.id.clone())
        .collect();
    ids.sort();
    ids.dedup();
    ids.retain(|id| effective(profile, id).is_some_and(|rule| rule.severity != OFF));
    ids
}

/// One-line description of the profile's effective state.
pub fn summary(profile: &Profile) -> String {
    let enabled = enabled_ids(profile).len();
    let mut ids: Vec<String> = profile
        .project_level
        .iter()
        .chain(profile.ide_level.iter())
        .map(|rule| rule.id.clone())
        .collect();
    ids.sort();
    ids.dedup();
    let disabled = ids
        .iter()
        .filter(|id| effective(profile, id).is_some_and(|rule| rule.severity == OFF))
        .count();
    // Every project-level entry overrides the IDE default, so the list length
    // is the override count worth showing to the user.
    format!(
        "{}: {} enabled, {} disabled ({} project overrides)",
        profile.name,
        enabled,
        disabled,
        profile.project_level.len()
    )
}

/// Insert or replace a rule in `rules`, keeping the list sorted by id.
fn upsert(rules: &mut Vec<RuleSetting>, id: &str, severity: &str) {
    let id = id.trim();
    if id.is_empty() {
        return;
    }
    let severity = severity.trim().to_ascii_lowercase();
    match rules.iter_mut().find(|rule| rule.id == id) {
        Some(rule) => rule.severity = severity,
        None => rules.push(RuleSetting {
            id: id.to_string(),
            severity,
        }),
    }
    // Sorting here keeps parse and both setters consistent without callers
    // having to re-sort after every change.
    rules.sort_by(|a, b| a.id.cmp(&b.id));
}

/// Whether a line is a full-line comment.
fn is_comment(line: &str) -> bool {
    line.starts_with('#') || line.starts_with(';')
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = "\
# Inspection profile for the sample project
name = MyProfile

[project]
HardcodedText = error

[ide]
UnusedResources = off
HardcodedText = warning
";

    #[test]
    fn parse_reads_name_and_both_sections() {
        let profile = parse(SAMPLE);
        assert_eq!(profile.name, "MyProfile");
        assert_eq!(
            profile.project_level,
            vec![RuleSetting {
                id: "HardcodedText".to_string(),
                severity: "error".to_string(),
            }]
        );
        // Entries are sorted by id regardless of their order in the text.
        assert_eq!(profile.ide_level.len(), 2);
        assert_eq!(profile.ide_level[0].id, "HardcodedText");
        assert_eq!(profile.ide_level[0].severity, "warning");
        assert_eq!(profile.ide_level[1].id, "UnusedResources");
        assert_eq!(profile.ide_level[1].severity, "off");
    }

    #[test]
    fn effective_prefers_project_over_ide() {
        let profile = parse(SAMPLE);
        let setting = effective(&profile, "HardcodedText").unwrap();
        assert_eq!(setting.severity, "error");
    }

    #[test]
    fn effective_falls_back_to_ide() {
        let profile = parse(SAMPLE);
        let setting = effective(&profile, "UnusedResources").unwrap();
        assert_eq!(setting.severity, "off");
    }

    #[test]
    fn effective_returns_none_for_unknown_rule() {
        let profile = parse(SAMPLE);
        assert_eq!(effective(&profile, "MissingRule"), None);
    }

    #[test]
    fn set_project_appends_and_replaces() {
        let profile = parse(SAMPLE);

        // A new rule is appended and the list stays sorted.
        let added = set_project(&profile, "UnusedResources", "info");
        assert_eq!(added.project_level.len(), 2);
        assert_eq!(added.project_level[0].id, "HardcodedText");
        assert_eq!(added.project_level[1].id, "UnusedResources");
        // The project setting now wins over the IDE "off".
        assert_eq!(
            effective(&added, "UnusedResources").unwrap().severity,
            "info"
        );

        // An existing rule is replaced rather than duplicated.
        let replaced = set_project(&profile, "HardcodedText", "warning");
        assert_eq!(replaced.project_level.len(), 1);
        assert_eq!(
            effective(&replaced, "HardcodedText").unwrap().severity,
            "warning"
        );

        // The input profile is left untouched.
        assert_eq!(
            effective(&profile, "HardcodedText").unwrap().severity,
            "error"
        );
    }

    #[test]
    fn set_ide_appends_and_replaces() {
        let profile = parse(SAMPLE);

        let replaced = set_ide(&profile, "HardcodedText", "info");
        let setting = replaced
            .ide_level
            .iter()
            .find(|rule| rule.id == "HardcodedText")
            .unwrap();
        assert_eq!(setting.severity, "info");
        // The project override still wins over the changed IDE value.
        assert_eq!(
            effective(&replaced, "HardcodedText").unwrap().severity,
            "error"
        );

        let added = set_ide(&profile, "MissingResource", "warning");
        assert_eq!(added.ide_level.len(), 3);
        assert_eq!(
            effective(&added, "MissingResource").unwrap().severity,
            "warning"
        );
    }

    #[test]
    fn enabled_ids_excludes_off() {
        let profile = parse(SAMPLE);
        assert_eq!(enabled_ids(&profile), vec!["HardcodedText".to_string()]);

        // A project override can turn an IDE-off rule back on.
        let turned_on = set_project(&profile, "UnusedResources", "warning");
        assert_eq!(
            enabled_ids(&turned_on),
            vec!["HardcodedText".to_string(), "UnusedResources".to_string()]
        );

        // A project override can also turn an IDE-on rule off.
        let turned_off = set_project(&profile, "HardcodedText", "off");
        assert!(enabled_ids(&turned_off).is_empty());
    }

    #[test]
    fn summary_reports_effective_counts() {
        // 5 enabled, 1 disabled, and 2 project-level overrides.
        let profile = parse(
            "\
name = MyProfile
[project]
A = warning
B = error
[ide]
A = off
B = warning
C = warning
D = warning
E = warning
F = off
",
        );
        assert_eq!(
            summary(&profile),
            "MyProfile: 5 enabled, 1 disabled (2 project overrides)"
        );
    }

    #[test]
    fn comments_are_skipped() {
        let profile = parse(
            "\
# leading comment
; another comment
name = Named

[project]
# HardcodedText = off
HardcodedText = error

[ide]
; UnusedResources = warning
UnusedResources = off
",
        );
        assert_eq!(profile.name, "Named");
        assert_eq!(profile.project_level.len(), 1);
        assert_eq!(profile.ide_level.len(), 1);
        assert_eq!(profile.project_level[0].id, "HardcodedText");
        assert_eq!(profile.ide_level[0].id, "UnusedResources");
    }

    #[test]
    fn empty_profile_has_no_rules() {
        let profile = parse("");
        assert_eq!(profile.name, "MyProfile");
        assert!(profile.project_level.is_empty());
        assert!(profile.ide_level.is_empty());
        assert_eq!(effective(&profile, "HardcodedText"), None);
        assert!(enabled_ids(&profile).is_empty());
        assert_eq!(
            summary(&profile),
            "MyProfile: 0 enabled, 0 disabled (0 project overrides)"
        );
    }
}
