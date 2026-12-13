//! Consumer shrinker rules shipped by Android library modules.
//!
//! A library module can declare `consumerProguardFiles("consumer-rules.pro")`,
//! and AGP then hands those keep rules to every app that depends on the
//! library. The IDE opens that file from the module view, so this module
//! parses it, finds the directives it uses and summarizes what it protects.

/// Split a line at its `#` comment marker.
///
/// ProGuard accepts comments anywhere on a line, so a trailing `# reason` must
/// not become part of the rule text.
fn strip_comment(line: &str) -> &str {
    match line.find('#') {
        Some(at) => &line[..at],
        None => line,
    }
}

/// First token starting with `-`, i.e. the directive of a rule line.
fn directive(rule: &str) -> Option<&str> {
    rule.split_whitespace().find(|token| token.starts_with('-'))
}

/// Keep-rule lines from a `consumer-rules.pro` file.
///
/// Comments and blank lines are dropped, the remaining lines are trimmed, and
/// duplicates collapse because R8 treats repeated rules as one.
pub fn parse(text: &str) -> Vec<String> {
    let mut rules: Vec<String> = text
        .lines()
        .map(strip_comment)
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .map(str::to_string)
        .collect();
    rules.sort();
    rules.dedup();
    rules
}

/// Path of the rule file a library module passes to consuming apps.
///
/// Always uses forward slashes so the result can be shown and compared the
/// same way on Windows and on Unix build hosts.
pub fn proguard_file(module: &str) -> String {
    let module = module.replace('\\', "/");
    let module = module.trim_end_matches('/');
    if module.is_empty() {
        "consumer-rules.pro".to_string()
    } else {
        format!("{module}/consumer-rules.pro")
    }
}

/// Union of two rule lists, deduped and sorted.
///
/// Merging is what AGP effectively does when an app depends on several
/// libraries, each with its own consumer rules.
pub fn merge(a: &[String], b: &[String]) -> Vec<String> {
    let mut merged: Vec<String> = a.iter().chain(b).cloned().collect();
    merged.sort();
    merged.dedup();
    merged
}

/// Unique directive names such as `-keep` or `-dontwarn`, sorted.
pub fn directives(rules: &[String]) -> Vec<String> {
    let mut names: Vec<String> = rules
        .iter()
        .filter_map(|rule| directive(rule))
        .map(str::to_string)
        .collect();
    names.sort();
    names.dedup();
    names
}

/// Check that `rule` looks like a ProGuard directive.
///
/// Only the leading `-` is checked here; the full grammar belongs to R8 and
/// rejecting a valid-but-unusual rule would be worse than accepting it.
pub fn validate(rule: &str) -> Result<(), String> {
    let rule = rule.trim();
    if rule.starts_with('-') {
        Ok(())
    } else {
        Err(format!("rule must start with '-': {rule}"))
    }
}

/// One-line digest such as `3 rule(s): 2 keep, 1 dontwarn`.
///
/// Directives are grouped without their dash, most frequent first, and the
/// name breaks ties so the same rules always produce the same line.
pub fn summary(rules: &[String]) -> String {
    let mut counts: Vec<(String, usize)> = Vec::new();
    for rule in rules {
        let Some(name) = directive(rule) else {
            continue;
        };
        let name = name.trim_start_matches('-');
        if name.is_empty() {
            continue;
        }
        match counts.iter_mut().find(|(existing, _)| existing == name) {
            Some((_, count)) => *count += 1,
            None => counts.push((name.to_string(), 1)),
        }
    }
    counts.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));

    let parts: Vec<String> = counts
        .iter()
        .map(|(name, count)| format!("{count} {name}"))
        .collect();
    if parts.is_empty() {
        return format!("{} rule(s)", rules.len());
    }
    format!("{} rule(s): {}", rules.len(), parts.join(", "))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rules(items: &[&str]) -> Vec<String> {
        items.iter().map(|item| item.to_string()).collect()
    }

    #[test]
    fn parses_two_rules() {
        let parsed = parse("-keep class com.foo.Bar\n-dontwarn com.foo.**\n");
        assert_eq!(
            parsed,
            rules(&["-dontwarn com.foo.**", "-keep class com.foo.Bar"])
        );
    }

    #[test]
    fn skips_comments_and_blank_lines() {
        let parsed = parse("# header\n\n-keep class a.B  # trailing reason\n# footer\n");
        assert_eq!(parsed, rules(&["-keep class a.B"]));
    }

    #[test]
    fn dedupes_and_sorts() {
        let parsed = parse("-keep class b.B\n-keep class a.A\n-keep class b.B\n");
        assert_eq!(parsed, rules(&["-keep class a.A", "-keep class b.B"]));
    }

    #[test]
    fn proguard_file_path() {
        assert_eq!(proguard_file("feature"), "feature/consumer-rules.pro");
        assert_eq!(
            proguard_file("libs\\feature\\"),
            "libs/feature/consumer-rules.pro"
        );
        assert_eq!(proguard_file(""), "consumer-rules.pro");
    }

    #[test]
    fn merge_is_a_sorted_union() {
        let a = rules(&["-keep class a.A", "-dontwarn b.**"]);
        let b = rules(&["-dontwarn b.**", "-keep class c.C"]);
        assert_eq!(
            merge(&a, &b),
            rules(&["-dontwarn b.**", "-keep class a.A", "-keep class c.C"])
        );
    }

    #[test]
    fn directives_are_unique() {
        let all = rules(&[
            "-keep class a.B",
            "-keepnames class c.D",
            "-keep class e.F",
            "-dontwarn x.**",
        ]);
        assert_eq!(
            directives(&all),
            rules(&["-dontwarn", "-keep", "-keepnames"])
        );
    }

    #[test]
    fn validate_accepts_a_directive() {
        assert_eq!(validate(" -keep class a.B "), Ok(()));
    }

    #[test]
    fn validate_rejects_plain_text() {
        let err = validate("keep class a.B").unwrap_err();
        assert!(err.contains("'-'"), "{err}");
    }

    #[test]
    fn summary_counts_by_directive() {
        let all = rules(&[
            "-keep class a.B",
            "-dontwarn x.**",
            "-keep class c.D",
        ]);
        assert_eq!(summary(&all), "3 rule(s): 2 keep, 1 dontwarn");
    }

    #[test]
    fn empty_input() {
        assert!(parse("").is_empty());
        assert!(merge(&[], &[]).is_empty());
        assert!(directives(&[]).is_empty());
        assert!(validate("").is_err());
        assert_eq!(summary(&[]), "0 rule(s)");
    }
}
