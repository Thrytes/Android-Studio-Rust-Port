//! Baseline Profile generation.
//!
//! A baseline profile is an ART rule list, one rule per line: `Lcom/app/Main;`
//! enables a class and `HSPLcom/app/Main;->onCreate()V` enables a method. The
//! Android plugin generates them for a variant under
//! `<module>/build/generated/baselineProfiles/<variant>/baseline-prof.txt`, so
//! this module parses a fixture's profile, keeps the rules that matter for
//! startup and names the Gradle task that regenerates it.
//!
//! Rule targets are normalized the same way for both kinds: the `L`/`HSPL`
//! markers are dropped (`com/app/Main` or `com/app/Main;->onCreate()V`). That
//! keeps filtering and rendering independent of how the line was flagged.

/// One ART profile rule.
///
/// `kind` is `"class"` or `"method"`; `target` is the descriptor with the
/// `L`/`HSPL` markers removed.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Rule {
    pub kind: String,
    pub target: String,
}

/// Parse ART rules, keeping only class rules and `HSPL` method rules.
///
/// Other prefixes (`H`, `P`, ...) are profile metadata, not rules we can show,
/// so they are skipped. Duplicates are removed and the result is sorted so
/// callers can compare fixtures without caring about file order.
pub fn parse_rules(text: &str) -> Vec<Rule> {
    let mut rules = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        if let Some(rest) = line.strip_prefix("HSPL") {
            // Keep the class part identical to a class rule: drop the `L`.
            let target = rest.strip_prefix('L').unwrap_or(rest);
            if !target.is_empty() {
                rules.push(Rule {
                    kind: "method".to_string(),
                    target: target.to_string(),
                });
            }
        } else if let Some(rest) = line.strip_prefix('L') {
            // A class rule is exactly `L...;`; a bare `L` line is not a rule.
            if let Some(target) = rest.strip_suffix(';') {
                rules.push(Rule {
                    kind: "class".to_string(),
                    target: target.to_string(),
                });
            }
        }
    }
    rules.sort();
    rules.dedup();
    rules
}

/// Render a rule for humans: `com.app.Main` or `com.app.Main.onCreate()`.
pub fn to_human(rule: &Rule) -> String {
    let dotted = rule.target.replace('/', ".");
    let class = dotted
        .split("->")
        .next()
        .unwrap_or(&dotted)
        .trim_end_matches(';');
    if rule.kind == "class" {
        return class.to_string();
    }
    match dotted.split_once("->") {
        Some((_, member)) => {
            let name = match member.split_once('(') {
                // Methods carry a parameter descriptor and a return type after
                // the name; a human only needs `name()`.
                Some((name, _)) => format!("{name}()"),
                // Fields have no parameters: drop the `:Type` descriptor.
                None => member.split(':').next().unwrap_or(member).to_string(),
            };
            format!("{class}.{name}")
        }
        None => class.to_string(),
    }
}

/// Rules that affect app startup: the main activity, its lifecycle entry
/// points and class initializers.
pub fn startup_rules(rules: &[Rule]) -> Vec<&Rule> {
    const NEEDLES: [&str; 4] = ["onCreate", "attachBaseContext", "<init>", "MainActivity"];
    rules
        .iter()
        .filter(|rule| NEEDLES.iter().any(|needle| rule.target.contains(needle)))
        .collect()
}

/// Where the plugin writes the profile for a variant.
///
/// The path is emitted with forward slashes so it can be compared across
/// platforms; a Windows-style module path is normalized first.
pub fn generated_path(module: &str, variant: &str) -> String {
    let module = module.trim().replace('\\', "/");
    let module = module.trim_end_matches('/');
    format!("{module}/build/generated/baselineProfiles/{variant}/baseline-prof.txt")
}

/// The Gradle task that regenerates a variant's baseline profile.
///
/// Gradle addresses tasks with a leading colon and variant names are
/// capitalized (`debug` -> `Debug`), so callers may pass `app` or `:app`.
pub fn generator_task(module: &str, variant: &str) -> String {
    let module = module.trim().trim_start_matches(':');
    let mut chars = variant.chars();
    let variant = match chars.next() {
        Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
        None => String::new(),
    };
    format!(":{module}:generate{variant}BaselineProfile")
}

/// Check that every non-blank line is an ART rule line.
///
/// The error names the first offending line (number and text) so a broken
/// fixture can be fixed without guessing which line failed.
pub fn validate(text: &str) -> Result<(), String> {
    for (index, line) in text.lines().enumerate() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        if !(line.starts_with('H') || line.starts_with('L')) {
            return Err(format!(
                "line {}: `{}` does not start with 'H' or 'L'",
                index + 1,
                line
            ));
        }
    }
    Ok(())
}

/// A one-line count of the parsed rules, e.g. `12 rule(s): 8 method, 4 class`.
pub fn summary(text: &str) -> String {
    let rules = parse_rules(text);
    let methods = rules.iter().filter(|rule| rule.kind == "method").count();
    let classes = rules.len() - methods;
    format!("{} rule(s): {methods} method, {classes} class", rules.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    const PROFILE: &str = "\
Lcom/app/MainActivity;
Lcom/app/Main;
HSPLcom/app/Main;->onCreate()V
HSPLcom/app/Repo;-><init>()V
HSPLcom/app/Repo;->query(Ljava/lang/String;)Ljava/util/List;
HSPLcom/app/Repo;->attachBaseContext(Landroid/content/Context;)V
";

    #[test]
    fn parses_class_and_method_rules() {
        let rules = parse_rules("Lcom/app/Main;\nHSPLcom/app/Main;->onCreate()V\n");
        assert_eq!(rules.len(), 2);
        assert_eq!(
            rules[0],
            Rule {
                kind: "class".into(),
                target: "com/app/Main".into()
            }
        );
        assert_eq!(
            rules[1],
            Rule {
                kind: "method".into(),
                target: "com/app/Main;->onCreate()V".into()
            }
        );
    }

    #[test]
    fn hspl_prefix_is_stripped() {
        let rules = parse_rules("HSPLcom/app/Main;->onCreate()V\n");
        assert_eq!(rules[0].kind, "method");
        assert_eq!(rules[0].target, "com/app/Main;->onCreate()V");
    }

    #[test]
    fn duplicates_are_removed_and_rules_sorted() {
        let rules = parse_rules(
            "HSPLcom/app/Main;->onCreate()V\nLcom/app/Main;\nHSPLcom/app/Main;->onCreate()V\n",
        );
        assert_eq!(rules.len(), 2);
        assert!(rules[0] < rules[1], "rules must be sorted: {rules:?}");
    }

    #[test]
    fn non_rule_lines_are_skipped() {
        let rules = parse_rules("PLcom/app/Main;\nHSPLcom/app/Main;->onCreate()V\n# comment\n\n");
        assert_eq!(rules.len(), 1);
        assert_eq!(rules[0].kind, "method");
    }

    #[test]
    fn startup_rules_keep_lifecycle_and_main_activity() {
        let rules = parse_rules(PROFILE);
        let startup: Vec<String> = startup_rules(&rules)
            .iter()
            .map(|rule| to_human(rule))
            .collect();
        assert!(startup.contains(&"com.app.MainActivity".to_string()));
        assert!(startup.contains(&"com.app.Main.onCreate()".to_string()));
        assert!(startup.contains(&"com.app.Repo.<init>()".to_string()));
        assert!(startup.contains(&"com.app.Repo.attachBaseContext()".to_string()));
        assert!(!startup.contains(&"com.app.Repo.query()".to_string()));
    }

    #[test]
    fn to_human_renders_classes() {
        let rules = parse_rules("Lcom/app/Main;\n");
        assert_eq!(to_human(&rules[0]), "com.app.Main");
    }

    #[test]
    fn to_human_renders_methods_without_descriptors() {
        let rules = parse_rules("HSPLcom/app/Main;->onCreate(Landroid/os/Bundle;)V\n");
        assert_eq!(to_human(&rules[0]), "com.app.Main.onCreate()");
    }

    #[test]
    fn generated_path_points_at_the_variant_profile() {
        assert_eq!(
            generated_path("app", "debug"),
            "app/build/generated/baselineProfiles/debug/baseline-prof.txt"
        );
        assert_eq!(
            generated_path("app\\nested", "release"),
            "app/nested/build/generated/baselineProfiles/release/baseline-prof.txt"
        );
    }

    #[test]
    fn generator_task_normalizes_module_and_capitalizes_variant() {
        assert_eq!(
            generator_task("app", "debug"),
            ":app:generateDebugBaselineProfile"
        );
        assert_eq!(
            generator_task(":app", "debug"),
            ":app:generateDebugBaselineProfile"
        );
        assert_eq!(
            generator_task("app", "release"),
            ":app:generateReleaseBaselineProfile"
        );
    }

    #[test]
    fn validate_accepts_rules_and_blank_lines() {
        assert_eq!(
            validate("Lcom/app/Main;\n\nHSPLcom/app/Main;->onCreate()V\n"),
            Ok(())
        );
    }

    #[test]
    fn validate_names_the_first_bad_line() {
        let err = validate("Lcom/app/Main;\nnope\nHSPLcom/app/Main;->onCreate()V\n").unwrap_err();
        assert!(err.contains("line 2"), "error must name the line: {err}");
        assert!(err.contains("nope"), "error must quote the line: {err}");
    }

    #[test]
    fn summary_counts_rules_by_kind() {
        let text = "Lcom/a/A;\nLcom/a/B;\nHSPLcom/a/A;->onCreate()V\nHSPLcom/a/A;->onCreate()V\n";
        assert_eq!(summary(text), "3 rule(s): 1 method, 2 class");
    }

    #[test]
    fn empty_profile_has_no_rules() {
        assert!(parse_rules("").is_empty());
        assert!(startup_rules(&[]).is_empty());
        assert_eq!(summary(""), "0 rule(s): 0 method, 0 class");
        assert_eq!(validate(""), Ok(()));
    }
}
