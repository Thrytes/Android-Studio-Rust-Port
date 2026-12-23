//! Gradle deprecation warnings: where they came from and who owns them.
//!
//! Gradle prints deprecation notices in two shapes: a located form
//! (`build.gradle.kts:12: warning: ...`) and a free-form note that belongs to
//! the project currently being configured (`> Configure project :app`). This
//! module folds both into [`Warning`] so callers can dedupe repeats, group by
//! origin, and point a build script back at the plugin that applied it.
//!
//! `Warning::line` is 1-based as printed by Gradle; project-level warnings
//! that have no location use `0`.

use std::collections::HashSet;

/// One deprecation warning and the place it originated from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Warning {
    /// Warning text, with the `warning:` prefix removed when present.
    pub message: String,
    /// Build script path or Gradle project path such as `:app`.
    pub origin: String,
    /// 1-based line inside `origin`, or `0` when the warning has no location.
    pub line: usize,
}

/// Parse Gradle build output into deduplicated deprecation warnings.
///
/// `> Configure project :app` switches the current origin; located lines such
/// as `build.gradle.kts:12: warning: ...` carry their own origin and line; a
/// line that merely mentions `deprecated` attaches to the current origin.
/// Repeats with the same message, origin and line are kept once, in first-seen
/// order, because Gradle often prints the same warning during several passes.
pub fn parse(text: &str) -> Vec<Warning> {
    let mut warnings: Vec<Warning> = Vec::new();
    let mut seen: HashSet<(String, String, usize)> = HashSet::new();
    // Before the first project banner the root project is being configured.
    let mut current = String::from(":");

    for raw in text.lines() {
        let line = raw.trim();
        if line.is_empty() {
            continue;
        }

        if let Some(project) = project_banner(line) {
            current = project.to_string();
            continue;
        }

        let warning = if let Some((origin, number, message)) = location(line) {
            Warning {
                message: message.to_string(),
                origin: origin.to_string(),
                line: number,
            }
        } else if line.to_ascii_lowercase().contains("deprecated") {
            Warning {
                message: line.to_string(),
                origin: current.clone(),
                line: 0,
            }
        } else {
            continue;
        };

        // Gradle repeats warnings across configuration passes; keep one copy.
        if seen.insert((
            warning.message.clone(),
            warning.origin.clone(),
            warning.line,
        )) {
            warnings.push(warning);
        }
    }

    warnings
}

/// Unique origins, sorted, for a quick "which projects are affected" view.
pub fn origins(warnings: &[Warning]) -> Vec<String> {
    let mut result: Vec<String> = warnings
        .iter()
        .map(|warning| warning.origin.clone())
        .collect();
    result.sort();
    result.dedup();
    result
}

/// Warnings grouped by origin, origins sorted, warnings in input order.
pub fn group(warnings: &[Warning]) -> Vec<(String, Vec<&Warning>)> {
    origins(warnings)
        .into_iter()
        .map(|origin| {
            let members = warnings
                .iter()
                .filter(|warning| warning.origin == origin)
                .collect();
            (origin, members)
        })
        .collect()
}

/// Plugin id that applied the build script `origin`, when one is known.
///
/// The pairs are `(plugin id, script path)`; paths are compared with
/// normalized separators so a Windows log still matches a Gradle-style path.
pub fn plugin_origin(origin: &str, plugins: &[(String, String)]) -> Option<String> {
    let origin = normalize_path(origin);
    plugins
        .iter()
        .find(|(_, script)| normalize_path(script) == origin)
        .map(|(id, _)| id.clone())
}

/// A warning's origin resolved against the plugin map.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Origin {
    /// Script path or project path from the warning.
    pub script: String,
    /// Plugin id when the script is known to be applied by one.
    pub plugin: Option<String>,
    /// 1-based line, `0` when the warning has no location.
    pub line: usize,
    /// Display form: `plugin (script:line)`, `script:line` or `script`.
    pub text: String,
}

/// Resolve where one warning came from.
///
/// The plugin lookup uses the same normalized path comparison as
/// [`plugin_origin`], so a plugin map keyed by either a build script path or a
/// project path such as `:app` works.
pub fn locate(warning: &Warning, plugins: &[(String, String)]) -> Origin {
    let plugin = plugin_origin(&warning.origin, plugins);
    let mut text = String::new();
    if let Some(id) = &plugin {
        text.push_str(id);
        text.push_str(" (");
    }
    text.push_str(&warning.origin);
    if warning.line > 0 {
        text.push(':');
        text.push_str(&warning.line.to_string());
    }
    if plugin.is_some() {
        text.push(')');
    }
    Origin {
        script: warning.origin.clone(),
        plugin,
        line: warning.line,
        text,
    }
}

/// The warning as one full line: `origin:line: message`, line omitted at 0.
pub fn expand(warning: &Warning) -> String {
    if warning.line == 0 {
        format!("{}: {}", warning.origin, warning.message)
    } else {
        format!("{}:{}: {}", warning.origin, warning.line, warning.message)
    }
}

/// One-line count, for example `3 deprecation warning(s) in 2 origin(s)`.
pub fn summary(warnings: &[Warning]) -> String {
    let origins = origins(warnings);
    format!(
        "{} deprecation warning(s) in {} origin(s)",
        warnings.len(),
        origins.len()
    )
}

/// Short, actionable hint naming the place to inspect.
pub fn hint(origin: &str) -> String {
    format!("check {origin} for deprecated APIs")
}

/// Project path from a `> Configure project :app` banner.
fn project_banner(line: &str) -> Option<&str> {
    let rest = line.strip_prefix('>').unwrap_or(line).trim_start();
    rest.strip_prefix("Configure project ")
        .map(str::trim)
        .filter(|project| !project.is_empty())
}

/// Split `path:line: warning: message` into its parts.
///
/// The line number is taken from the last colon before `warning:` so Windows
/// drive letters (`C:\src\build.gradle.kts`) stay part of the path.
fn location(line: &str) -> Option<(&str, usize, &str)> {
    let marker = line.find("warning:")?;
    let head = line[..marker].trim_end().strip_suffix(':')?.trim_end();
    let (origin, number) = head.rsplit_once(':')?;
    let origin = origin.trim();
    if origin.is_empty() {
        return None;
    }
    let number = number.trim().parse::<usize>().ok()?;
    let message = line[marker + "warning:".len()..].trim();
    Some((origin, number, message))
}

/// Compare script paths the way logs write them on either platform.
fn normalize_path(path: &str) -> String {
    path.trim().replace('\\', "/")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn warning(message: &str, origin: &str, line: usize) -> Warning {
        Warning {
            message: message.to_string(),
            origin: origin.to_string(),
            line,
        }
    }

    #[test]
    fn parses_two_warnings_with_project_origin() {
        let warnings = parse(
            "> Configure project :app\n\
             The foo API is deprecated.\n\
             The bar API is deprecated.\n",
        );
        assert_eq!(warnings.len(), 2);
        assert_eq!(warnings[0].origin, ":app");
        assert_eq!(warnings[1].origin, ":app");
        assert_eq!(warnings[0].line, 0);
    }

    #[test]
    fn parses_warning_with_file_location() {
        let warnings = parse("build.gradle.kts:12: warning: 'kapt' is deprecated\n");
        assert_eq!(warnings.len(), 1);
        assert_eq!(warnings[0].origin, "build.gradle.kts");
        assert_eq!(warnings[0].line, 12);
        assert_eq!(warnings[0].message, "'kapt' is deprecated");
    }

    #[test]
    fn deprecated_line_attaches_to_current_origin() {
        let warnings = parse("> Configure project :lib\nsome API is deprecated\n");
        assert_eq!(warnings.len(), 1);
        assert_eq!(warnings[0].origin, ":lib");
    }

    #[test]
    fn deduplicates_identical_warnings() {
        let text = "> Configure project :app\n\
                    old API is deprecated\n\
                    old API is deprecated\n\
                    build.gradle.kts:3: warning: gone\n\
                    build.gradle.kts:3: warning: gone\n";
        assert_eq!(parse(text).len(), 2);
    }

    #[test]
    fn origins_are_unique_and_sorted() {
        let warnings = vec![
            warning("z", ":z", 0),
            warning("a", ":a", 1),
            warning("a2", ":a", 2),
        ];
        assert_eq!(origins(&warnings), vec![":a".to_string(), ":z".to_string()]);
    }

    #[test]
    fn groups_by_origin_keeping_order() {
        let warnings = vec![
            warning("z", ":z", 0),
            warning("a1", ":a", 1),
            warning("a2", ":a", 2),
        ];
        let groups = group(&warnings);
        assert_eq!(groups.len(), 2);
        assert_eq!(groups[0].0, ":a");
        let messages: Vec<&str> = groups[0]
            .1
            .iter()
            .map(|warning| warning.message.as_str())
            .collect();
        assert_eq!(messages, ["a1", "a2"]);
        assert_eq!(groups[1].0, ":z");
    }

    #[test]
    fn plugin_origin_matches_script_path() {
        let plugins = vec![
            (
                "com.android.application".to_string(),
                "app/build.gradle.kts".to_string(),
            ),
            ("kotlin-android".to_string(), "build.gradle.kts".to_string()),
        ];
        assert_eq!(
            plugin_origin("app/build.gradle.kts", &plugins),
            Some("com.android.application".to_string())
        );
        // Windows separators from a real log still match.
        assert_eq!(
            plugin_origin("app\\build.gradle.kts", &plugins),
            Some("com.android.application".to_string())
        );
        assert_eq!(plugin_origin("settings.gradle.kts", &plugins), None);
    }

    #[test]
    fn summary_counts_warnings_and_origins() {
        let warnings = vec![
            warning("a", ":app", 0),
            warning("b", ":app", 1),
            warning("c", ":lib", 0),
        ];
        assert_eq!(
            summary(&warnings),
            "3 deprecation warning(s) in 2 origin(s)"
        );
        assert_eq!(summary(&[]), "0 deprecation warning(s) in 0 origin(s)");
    }

    #[test]
    fn hint_names_the_origin() {
        assert_eq!(hint(":app"), "check :app for deprecated APIs");
        assert_eq!(
            hint("build.gradle.kts"),
            "check build.gradle.kts for deprecated APIs"
        );
    }

    #[test]
    fn empty_input_has_no_warnings() {
        assert!(parse("").is_empty());
        assert!(parse("  \n\n").is_empty());
        assert!(origins(&[]).is_empty());
        assert!(group(&[]).is_empty());
        assert!(plugin_origin("app/build.gradle.kts", &[]).is_none());
    }

    #[test]
    fn locate_names_the_plugin_and_line() {
        let plugins = vec![(
            "com.android.application".to_string(),
            "app/build.gradle.kts".to_string(),
        )];
        let warning = warning("'kapt' is deprecated", "app/build.gradle.kts", 12);
        let origin = locate(&warning, &plugins);
        assert_eq!(origin.plugin.as_deref(), Some("com.android.application"));
        assert_eq!(origin.line, 12);
        assert_eq!(
            origin.text,
            "com.android.application (app/build.gradle.kts:12)"
        );
    }

    #[test]
    fn locate_without_plugin_or_line() {
        let warning = warning("old API is deprecated", ":lib", 0);
        let origin = locate(&warning, &[]);
        assert_eq!(origin.plugin, None);
        assert_eq!(origin.text, ":lib");
        // A project path can be mapped to a plugin too.
        let plugins = vec![("kotlin-android".to_string(), ":lib".to_string())];
        assert_eq!(locate(&warning, &plugins).text, "kotlin-android (:lib)");
    }

    #[test]
    fn expand_restores_one_line_per_warning() {
        let located = parse("build.gradle.kts:12: warning: 'kapt' is deprecated\n");
        assert_eq!(
            expand(&located[0]),
            "build.gradle.kts:12: 'kapt' is deprecated"
        );
        let project = parse("> Configure project :app\nThe foo API is deprecated.\n");
        assert_eq!(expand(&project[0]), ":app: The foo API is deprecated.");
    }
}
