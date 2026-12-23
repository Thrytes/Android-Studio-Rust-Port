//! Dependency scope explanation (parity item RS-515).
//!
//! Gradle decides what a consumer sees from how a dependency is declared:
//! `api` is exported, `implementation` is not - it compiles the declaring
//! module but stops at its boundary. This module parses declarations from a
//! build script and answers, for one declaration, whether it reaches the
//! declaring module's compile classpath and whether it reaches a consumer's.
//!
//! Everything is line/string based: a declaration is a configuration name
//! followed by a quoted `group:artifact:version` coordinate.

/// One declared dependency: Maven module (`group:artifact`) and configuration.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Decl {
    pub module: String,
    pub config: String,
}

/// Parse dependency declarations from build-script text.
///
/// Recognizes `api`, `implementation`, `compileOnly`, `runtimeOnly` and
/// `testImplementation` in Kotlin DSL (`api("g:a:v")`) and Groovy DSL
/// (`api 'g:a:v'`). The version is dropped because it never changes the scope
/// answer, the configuration is lowercased, and duplicates are removed so a
/// module declared twice with different versions appears once per scope.
pub fn parse(text: &str) -> Vec<Decl> {
    let mut decls: Vec<Decl> = Vec::new();

    for line in text.lines() {
        let line = line.trim();
        // A commented-out declaration is not part of the build.
        if line.is_empty() || line.starts_with("//") {
            continue;
        }

        let Some((config, rest)) = declaration(line) else {
            continue;
        };
        let config = config.to_ascii_lowercase();
        if !is_known_config(&config) {
            continue;
        }

        let Some(coordinate) = quoted(rest) else {
            continue;
        };
        let Some(module) = module_of(coordinate) else {
            continue;
        };

        // Dedupe on module and scope: a version bump leaves one entry.
        if !decls
            .iter()
            .any(|decl| decl.module == module && decl.config == config)
        {
            decls.push(Decl { module, config });
        }
    }

    // Stable order keeps summaries and tests independent of declaration order.
    decls.sort_by(|a, b| {
        a.module
            .cmp(&b.module)
            .then_with(|| a.config.cmp(&b.config))
    });
    decls
}

/// True when the configuration puts the library on the declaring module's own
/// compile classpath.
///
/// `compileOnly` counts too: the code compiles against it even though it is not
/// packaged. `runtimeOnly` and test scopes never feed the main compilation.
pub fn reaches_compile_classpath(config: &str) -> bool {
    config.eq_ignore_ascii_case("api")
        || config.eq_ignore_ascii_case("implementation")
        || config.eq_ignore_ascii_case("compileOnly")
}

/// True when a consumer of this module also gets the library on its compile
/// classpath.
///
/// Only `api` is exported. `implementation` stays inside the declaring module:
/// that is the whole point of the configuration.
pub fn visible_to_consumer(config: &str) -> bool {
    config.eq_ignore_ascii_case("api")
}

/// One human-readable sentence about a declaration.
///
/// `consumer` selects whose classpath is being asked about: the consumer of
/// this module, or the declaring module itself.
pub fn explain(decl: &Decl, consumer: bool) -> String {
    let config = &decl.config;

    if consumer {
        if visible_to_consumer(config) {
            format!("{} is on the compile classpath via {config}", decl.module)
        } else {
            format!("{} is not visible to consumers ({config})", decl.module)
        }
    } else if reaches_compile_classpath(config) {
        format!("{} is on the compile classpath via {config}", decl.module)
    } else {
        format!("{} is not on the compile classpath ({config})", decl.module)
    }
}

/// The two classpath answers for one declaration.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Answer {
    /// Reaches the declaring module's compile classpath.
    pub declaring: bool,
    /// Reaches a consumer's compile classpath.
    pub consumer: bool,
    /// The consumer-facing sentence from [`explain`].
    pub text: String,
}

/// Answer both classpath questions for one declaration.
pub fn answer(decl: &Decl) -> Answer {
    Answer {
        declaring: reaches_compile_classpath(&decl.config),
        consumer: visible_to_consumer(&decl.config),
        text: explain(decl, true),
    }
}

/// Modules that reach consumers, sorted and unique.
pub fn exports(decls: &[Decl]) -> Vec<String> {
    let mut modules: Vec<String> = decls
        .iter()
        .filter(|decl| visible_to_consumer(&decl.config))
        .map(|decl| decl.module.clone())
        .collect();
    modules.sort();
    modules.dedup();
    modules
}

/// Every declaration of `module`, across scopes, in slice order.
pub fn declarations_of<'a>(decls: &'a [Decl], module: &str) -> Vec<&'a Decl> {
    decls.iter().filter(|decl| decl.module == module).collect()
}

/// One line per declaration: `module (config) -> reach`.
pub fn scope_table(decls: &[Decl]) -> Vec<String> {
    decls
        .iter()
        .map(|decl| {
            let reach = if visible_to_consumer(&decl.config) {
                "exported to consumers"
            } else if reaches_compile_classpath(&decl.config) {
                "module compile only"
            } else {
                "not on the main compile classpath"
            };
            format!("{} ({}) -> {reach}", decl.module, decl.config)
        })
        .collect()
}

/// Short overview such as `4 declaration(s): 2 api, 1 implementation, 1 runtimeOnly`.
pub fn summary(decls: &[Decl]) -> String {
    // BTreeMap both counts and orders the scopes alphabetically.
    let mut counts: std::collections::BTreeMap<String, usize> = std::collections::BTreeMap::new();
    for decl in decls {
        *counts.entry(decl.config.to_ascii_lowercase()).or_default() += 1;
    }

    if counts.is_empty() {
        return "0 declaration(s)".to_string();
    }

    let parts: Vec<String> = counts
        .iter()
        .map(|(config, count)| format!("{count} {}", display_config(config)))
        .collect();
    format!("{} declaration(s): {}", decls.len(), parts.join(", "))
}

/// Configuration name followed by the rest of a declaration line, if the line
/// looks like `config(...)`, `config "..."` or `config '...'`.
fn declaration(line: &str) -> Option<(&str, &str)> {
    let end = line
        .find(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
        .unwrap_or(line.len());
    if end == 0 {
        return None;
    }

    let (config, rest) = line.split_at(end);
    let rest = rest.trim_start();
    if rest.starts_with('(') || rest.starts_with('"') || rest.starts_with('\'') {
        Some((config, rest))
    } else {
        None
    }
}

/// The five configurations this tool explains.
fn is_known_config(config: &str) -> bool {
    matches!(
        config,
        "api" | "implementation" | "compileonly" | "runtimeonly" | "testimplementation"
    )
}

/// First quoted string on a line, with either quote style.
fn quoted(text: &str) -> Option<&str> {
    let start = text.find(['"', '\''])?;
    let quote = text[start..].chars().next()?;
    let rest = &text[start + quote.len_utf8()..];
    let end = rest.find(quote)?;
    Some(&rest[..end])
}

/// `group:artifact` from a `group:artifact:version` coordinate.
///
/// An incomplete coordinate (for example a project dependency such as
/// `:lib`) is skipped rather than reported as a bogus module.
fn module_of(coordinate: &str) -> Option<String> {
    let mut parts = coordinate.split(':').map(str::trim);
    let group = parts.next()?;
    let artifact = parts.next()?;
    if group.is_empty() || artifact.is_empty() {
        return None;
    }
    Some(format!("{group}:{artifact}"))
}

/// Restore the conventional camelCase spelling for the summary.
fn display_config(config: &str) -> String {
    match config {
        "compileonly" => "compileOnly".to_string(),
        "runtimeonly" => "runtimeOnly".to_string(),
        "testimplementation" => "testImplementation".to_string(),
        other => other.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn decl(module: &str, config: &str) -> Decl {
        Decl {
            module: module.into(),
            config: config.into(),
        }
    }

    #[test]
    fn parse_reads_api_and_implementation() {
        let text = "dependencies {\n    api(\"androidx.core:core:1.12.0\")\n    implementation(\"com.google.guava:guava:31.1-jre\")\n}\n";
        assert_eq!(
            parse(text),
            vec![
                decl("androidx.core:core", "api"),
                decl("com.google.guava:guava", "implementation"),
            ]
        );
    }

    #[test]
    fn parse_drops_the_version() {
        let decls = parse("implementation(\"androidx.core:core-ktx:1.12.0\")");
        assert_eq!(decls.len(), 1);
        assert_eq!(decls[0].module, "androidx.core:core-ktx");
        assert!(!decls[0].module.contains("1.12.0"));
    }

    #[test]
    fn parse_dedupes_and_sorts_by_module_then_config() {
        let text = "\
implementation(\"com.example:zulu:2.0\")
api(\"com.example:alpha:1.0\")
implementation(\"com.example:alpha:1.0\")
api(\"com.example:alpha:1.0\")
runtimeOnly(\"com.example:zulu:2.0\")
";
        assert_eq!(
            parse(text),
            vec![
                decl("com.example:alpha", "api"),
                decl("com.example:alpha", "implementation"),
                decl("com.example:zulu", "implementation"),
                decl("com.example:zulu", "runtimeonly"),
            ]
        );
    }

    #[test]
    fn compile_classpath_contains_api_and_implementation() {
        assert!(reaches_compile_classpath("api"));
        assert!(reaches_compile_classpath("implementation"));
        // Compiles against it, even though it is not packaged.
        assert!(reaches_compile_classpath("compileOnly"));
    }

    #[test]
    fn compile_classpath_excludes_runtime_only() {
        assert!(!reaches_compile_classpath("runtimeOnly"));
        assert!(!reaches_compile_classpath("testImplementation"));
    }

    #[test]
    fn only_api_is_visible_to_consumers() {
        assert!(visible_to_consumer("api"));
        assert!(!visible_to_consumer("implementation"));
        assert!(!visible_to_consumer("runtimeOnly"));
    }

    #[test]
    fn explain_for_a_consumer() {
        assert_eq!(
            explain(&decl("androidx.core:core", "api"), true),
            "androidx.core:core is on the compile classpath via api"
        );
        assert_eq!(
            explain(&decl("androidx.core:core", "implementation"), true),
            "androidx.core:core is not visible to consumers (implementation)"
        );
    }

    #[test]
    fn explain_for_the_declaring_module() {
        assert_eq!(
            explain(&decl("androidx.core:core", "implementation"), false),
            "androidx.core:core is on the compile classpath via implementation"
        );
        assert_eq!(
            explain(&decl("androidx.core:core", "runtimeOnly"), false),
            "androidx.core:core is not on the compile classpath (runtimeOnly)"
        );
    }

    #[test]
    fn summary_counts_each_configuration() {
        let decls = vec![
            decl("a:a", "api"),
            decl("b:b", "api"),
            decl("c:c", "implementation"),
            decl("d:d", "runtimeOnly"),
        ];
        assert_eq!(
            summary(&decls),
            "4 declaration(s): 2 api, 1 implementation, 1 runtimeOnly"
        );
    }

    #[test]
    fn empty_input_has_no_declarations() {
        assert!(parse("").is_empty());
        assert!(parse("dependencies {\n}\n").is_empty());
        assert_eq!(summary(&[]), "0 declaration(s)");
        assert!(!reaches_compile_classpath(""));
    }

    #[test]
    fn answer_reports_both_classpaths() {
        let api = answer(&decl("a:a", "api"));
        assert!(api.declaring && api.consumer);
        assert_eq!(api.text, explain(&decl("a:a", "api"), true));

        let implementation = answer(&decl("b:b", "implementation"));
        assert!(implementation.declaring);
        assert!(!implementation.consumer);

        let runtime = answer(&decl("c:c", "runtimeOnly"));
        assert!(!runtime.declaring);
        assert!(!runtime.consumer);
    }

    #[test]
    fn exports_lists_only_api_modules_sorted_unique() {
        let decls = vec![
            decl("z:z", "api"),
            decl("a:a", "implementation"),
            decl("m:m", "api"),
            decl("m:m", "api"),
        ];
        assert_eq!(exports(&decls), vec!["m:m", "z:z"]);
        assert!(exports(&[]).is_empty());
    }

    #[test]
    fn declarations_of_collects_every_scope_for_one_module() {
        let decls = vec![
            decl("x:x", "implementation"),
            decl("y:y", "api"),
            decl("x:x", "testImplementation"),
        ];
        let found = declarations_of(&decls, "x:x");
        assert_eq!(found.len(), 2);
        assert_eq!(found[0].config, "implementation");
        assert_eq!(found[1].config, "testImplementation");
        assert!(declarations_of(&decls, "missing:missing").is_empty());
    }

    #[test]
    fn scope_table_labels_each_reach() {
        let decls = vec![
            decl("a:a", "api"),
            decl("b:b", "implementation"),
            decl("c:c", "runtimeOnly"),
        ];
        assert_eq!(
            scope_table(&decls),
            vec![
                "a:a (api) -> exported to consumers",
                "b:b (implementation) -> module compile only",
                "c:c (runtimeOnly) -> not on the main compile classpath",
            ]
        );
    }
}
