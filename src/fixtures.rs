//! Android test fixtures consumption.
//!
//! A library can publish a `testFixtures` variant: extra classes that only
//! test code sees. Consumers opt in per module with
//! `testImplementation(testFixtures(project(":lib")))`. This module parses a
//! small declaration listing what each module puts in that variant versus
//! what ships in `main`, resolves a symbol to its source set, and flags
//! fixtures that also ended up in production.

use std::collections::{BTreeMap, BTreeSet};

/// One Gradle module and the API symbols it publishes per source set.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FixtureModule {
    pub module: String,
    pub fixtures: Vec<String>,
    pub production: Vec<String>,
}

/// Parse fixture declarations.
///
/// Accepted lines are `:lib test-fixtures -> com.app.fake.FakeUser` and
/// `:lib main -> com.app.RealUser`, plus a module block:
///
/// ```text
/// :lib {
///   testFixtures -> com.app.fake.FakeUser
///   main -> com.app.RealUser
/// }
/// ```
///
/// Modules are merged by name and returned sorted. Symbols are deduplicated
/// inside each list, keeping first-seen order, so the same declaration
/// repeated by several files does not inflate the counts.
pub fn parse(text: &str) -> Vec<FixtureModule> {
    let mut modules: BTreeMap<String, FixtureModule> = BTreeMap::new();
    let mut block: Option<String> = None;
    for raw in text.lines() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if block.is_some() && line == "}" {
            block = None;
            continue;
        }
        if let Some((head, _)) = line.split_once('{') {
            // Only a module header opens a block; nested braces are ignored.
            if block.is_none() {
                let module = head.trim();
                if !module.is_empty() {
                    block = Some(module.to_string());
                }
            }
            continue;
        }
        let Some((module, config, symbol)) = declaration(line) else {
            continue;
        };
        // Inside a block the module comes from the header line.
        let module = module.or(block.as_deref());
        let Some(module) = module else {
            continue;
        };
        add_symbol(&mut modules, module, config, symbol);
    }
    modules.into_values().collect()
}

/// Split `:lib test-fixtures -> com.app.fake.FakeUser` into its parts.
///
/// The module token is optional because inside a module block only the
/// configuration and the symbol are written. The configuration is the last
/// non-module token, so both `test-fixtures` and Gradle's camel-case
/// `testFixtures` are accepted.
fn declaration(line: &str) -> Option<(Option<&str>, &str, &str)> {
    let (left, right) = line.split_once("->")?;
    let symbol = right.trim();
    if symbol.is_empty() {
        return None;
    }
    let mut module = None;
    let mut config = "";
    for token in left.split_whitespace() {
        if token.starts_with(':') {
            module = Some(token);
        } else {
            config = token;
        }
    }
    if config.is_empty() {
        return None;
    }
    Some((module, config, symbol))
}

/// Source set a Gradle configuration publishes, normalized.
///
/// `testFixtures`, `test-fixtures` and `test_fixtures` name the same variant;
/// anything else is not a declaration this module understands.
fn source_set(config: &str) -> Option<&'static str> {
    let normalized = config.to_ascii_lowercase().replace('_', "-");
    match normalized.as_str() {
        "test-fixtures" | "testfixtures" => Some("test-fixtures"),
        "main" => Some("main"),
        _ => None,
    }
}

fn add_symbol(
    modules: &mut BTreeMap<String, FixtureModule>,
    module: &str,
    config: &str,
    symbol: &str,
) {
    let Some(source_set) = source_set(config) else {
        return;
    };
    let entry = modules
        .entry(module.to_string())
        .or_insert_with(|| FixtureModule {
            module: module.to_string(),
            fixtures: Vec::new(),
            production: Vec::new(),
        });
    let symbols = if source_set == "test-fixtures" {
        &mut entry.fixtures
    } else {
        &mut entry.production
    };
    if !symbols.iter().any(|existing| existing == symbol) {
        symbols.push(symbol.to_string());
    }
}

/// Source set that declares `symbol`, if any module knows it.
///
/// Inside a module the fixture list is checked before production, in the
/// module order given (sorted after [`parse`]). A symbol present in both
/// lists still resolves to `test-fixtures`; [`leaked_to_production`] reports
/// the overlap so it can be fixed rather than silently shipped.
pub fn resolve(fixtures: &[FixtureModule], symbol: &str) -> Option<String> {
    for module in fixtures {
        if module.fixtures.iter().any(|fixture| fixture == symbol) {
            return Some("test-fixtures".to_string());
        }
        if module
            .production
            .iter()
            .any(|production| production == symbol)
        {
            return Some("main".to_string());
        }
    }
    None
}

/// Fixture symbols that also appear in a module's production list, sorted.
///
/// This is the failure the feature exists to prevent: a class meant only for
/// tests gets packaged into the app because both variants compiled it.
pub fn leaked_to_production(fixtures: &[FixtureModule]) -> Vec<String> {
    let mut leaks: BTreeSet<&str> = BTreeSet::new();
    for module in fixtures {
        for fixture in &module.fixtures {
            if module
                .production
                .iter()
                .any(|production| production == fixture)
            {
                leaks.insert(fixture.as_str());
            }
        }
    }
    leaks.into_iter().map(str::to_string).collect()
}

/// Gradle line a consumer adds to depend on a module's test fixtures.
pub fn consumer_dependency(module: &str) -> String {
    format!("testImplementation(testFixtures(project(\"{module}\")))")
}

/// One status line, e.g. `2 module(s): 3 fixture symbol(s), 1 leak(s)`.
pub fn summary(fixtures: &[FixtureModule]) -> String {
    let symbols: usize = fixtures.iter().map(|module| module.fixtures.len()).sum();
    format!(
        "{} module(s): {} fixture symbol(s), {} leak(s)",
        fixtures.len(),
        symbols,
        leaked_to_production(fixtures).len()
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn strings(list: &[&str]) -> Vec<String> {
        list.iter().map(|item| item.to_string()).collect()
    }

    fn sample() -> Vec<FixtureModule> {
        parse(
            "\
:app main -> com.app.RealUser
:lib test-fixtures -> com.app.fake.FakeUser
:lib main -> com.app.RealUser
:lib test-fixtures -> com.app.fake.FakeUser
",
        )
    }

    #[test]
    fn parses_two_modules_sorted_and_deduped() {
        let modules = sample();
        let names: Vec<&str> = modules
            .iter()
            .map(|module| module.module.as_str())
            .collect();
        assert_eq!(names, [":app", ":lib"]);
        assert_eq!(modules[0].production, strings(&["com.app.RealUser"]));
        assert_eq!(modules[1].fixtures, strings(&["com.app.fake.FakeUser"]));
        assert_eq!(modules[1].production, strings(&["com.app.RealUser"]));
        // Repeated declarations of the same symbol stay single entries.
        assert_eq!(modules[1].fixtures.len(), 1);
    }

    #[test]
    fn parses_module_block() {
        let modules = parse(
            "\
:lib {
  testFixtures -> com.app.fake.FakeUser
  main -> com.app.RealUser
}
",
        );
        assert_eq!(modules.len(), 1);
        assert_eq!(modules[0].module, ":lib");
        assert_eq!(modules[0].fixtures, strings(&["com.app.fake.FakeUser"]));
        assert_eq!(modules[0].production, strings(&["com.app.RealUser"]));
    }

    #[test]
    fn resolve_fixture_main_and_missing() {
        let modules = sample();
        assert_eq!(
            resolve(&modules, "com.app.fake.FakeUser"),
            Some("test-fixtures".to_string())
        );
        assert_eq!(
            resolve(&modules, "com.app.RealUser"),
            Some("main".to_string())
        );
        assert_eq!(resolve(&modules, "com.app.Missing"), None);
    }

    #[test]
    fn leaked_symbols_are_sorted() {
        let modules = parse(
            "\
:lib test-fixtures -> com.app.fake.B
:lib test-fixtures -> com.app.fake.A
:lib main -> com.app.fake.A
:lib main -> com.app.fake.B
:app test-fixtures -> com.app.fake.C
",
        );
        assert_eq!(
            leaked_to_production(&modules),
            strings(&["com.app.fake.A", "com.app.fake.B"])
        );
    }

    #[test]
    fn consumer_dependency_line() {
        assert_eq!(
            consumer_dependency(":lib"),
            "testImplementation(testFixtures(project(\":lib\")))"
        );
    }

    #[test]
    fn summary_counts_modules_symbols_and_leaks() {
        let modules = parse(
            "\
:lib test-fixtures -> com.app.fake.A
:lib test-fixtures -> com.app.fake.B
:lib main -> com.app.fake.B
:app test-fixtures -> com.app.fake.C
",
        );
        assert_eq!(
            summary(&modules),
            "2 module(s): 3 fixture symbol(s), 1 leak(s)"
        );
    }

    #[test]
    fn empty_input() {
        assert!(parse("").is_empty());
        assert!(parse("  \n# comment\n").is_empty());
        assert_eq!(resolve(&[], "com.app.Anything"), None);
        assert!(leaked_to_production(&[]).is_empty());
        assert_eq!(summary(&[]), "0 module(s): 0 fixture symbol(s), 0 leak(s)");
    }
}
