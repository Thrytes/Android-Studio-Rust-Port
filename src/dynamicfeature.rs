//! Dynamic feature delivery modeling.
//!
//! A dynamic feature module is delivered on demand, but the dependency
//! direction is fixed: a feature may depend on the base module, never the other
//! way around. This module parses the small module-graph notation used by the
//! editor, resolves the direction between two modules and reports invalid
//! base-to-feature edges.

/// One Gradle module and the modules it depends on.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Module {
    /// Gradle path, with the leading colon kept (`:feature-a`).
    pub name: String,
    /// One of `base`, `feature` or `library`.
    pub kind: String,
    /// Gradle paths this module depends on.
    pub dependencies: Vec<String>,
}

/// Parse module lines such as `:app base -> :feature-a, :core`.
///
/// Blank and malformed lines are skipped so a partially edited settings file
/// still yields the modules that are valid. Dependencies and modules are sorted
/// to keep listings stable regardless of declaration order.
pub fn parse(text: &str) -> Vec<Module> {
    let mut modules = Vec::new();

    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }

        let (head, tail) = match line.split_once("->") {
            Some((head, tail)) => (head, Some(tail)),
            None => (line, None),
        };
        let mut fields = head.split_whitespace();
        let Some(name) = fields.next() else {
            continue;
        };
        let Some(kind) = fields.next() else {
            continue;
        };
        // The rest of the model assumes these three kinds; keeping an unknown
        // kind would make direction and summary silently wrong.
        if !matches!(kind, "base" | "feature" | "library") {
            continue;
        }

        let mut dependencies: Vec<String> = tail
            .map(|deps| {
                deps.split(',')
                    .map(str::trim)
                    .filter(|dep| !dep.is_empty())
                    .map(str::to_string)
                    .collect()
            })
            .unwrap_or_default();
        dependencies.sort();

        modules.push(Module {
            name: name.to_string(),
            kind: kind.to_string(),
            dependencies,
        });
    }

    modules.sort_by(|a, b| a.name.cmp(&b.name));
    modules
}

/// Name-to-dependencies view of the module graph.
pub fn graph(modules: &[Module]) -> Vec<(String, Vec<String>)> {
    modules
        .iter()
        .map(|module| (module.name.clone(), module.dependencies.clone()))
        .collect()
}

/// Describe the dependency direction between two known modules.
///
/// The valid direction is feature -> base. The reverse is the mistake this
/// check exists to surface; every other pair is unrelated. Unknown names return
/// `None` because no direction can be claimed for a module that is not present.
pub fn direction(from: &str, to: &str, modules: &[Module]) -> Option<&'static str> {
    let from = find(modules, from)?;
    let to = find(modules, to)?;

    match (from.kind.as_str(), to.kind.as_str()) {
        ("feature", "base") => Some("feature depends on base (valid)"),
        ("base", "feature") => Some("base depends on feature (invalid)"),
        _ => Some("unrelated"),
    }
}

/// One dependency edge with its direction and resolution state.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Edge {
    /// Module that declared the dependency.
    pub from: String,
    /// The declared dependency.
    pub to: String,
    /// Direction text from [`direction`], or `None` when an end is unknown.
    pub direction: Option<&'static str>,
    /// Why the edge is unresolved, or `None` when both ends are known.
    pub missing: Option<String>,
}

/// Edges of one module, or of every module when `name` is `None`.
///
/// The graph is expanded lazily: only the requested module's dependency lines
/// are walked instead of building the whole graph up front. Every edge keeps
/// the declaring module as its source, the known direction when both ends are
/// in the model, and the reason when a target is missing from it. Sorted by
/// `from`, then `to`.
pub fn edges(modules: &[Module], name: Option<&str>) -> Vec<Edge> {
    let mut edges = Vec::new();
    for module in modules
        .iter()
        .filter(|module| name.is_none_or(|wanted| module.name == wanted))
    {
        for dependency in &module.dependencies {
            edges.push(Edge {
                from: module.name.clone(),
                to: dependency.clone(),
                direction: direction(&module.name, dependency, modules),
                missing: find(modules, dependency)
                    .is_none()
                    .then(|| format!("{dependency} is not a known module")),
            });
        }
    }
    edges.sort_by(|a, b| a.from.cmp(&b.from).then_with(|| a.to.cmp(&b.to)));
    edges
}

/// Base modules that depend on a feature, as sorted display lines.
pub fn invalid_edges(modules: &[Module]) -> Vec<String> {
    let mut edges = Vec::new();

    for module in modules.iter().filter(|module| module.kind == "base") {
        for dependency in &module.dependencies {
            // An edge is only invalid when the target is known to be a
            // feature; an unresolved dependency is a different problem.
            let is_feature = modules
                .iter()
                .any(|candidate| candidate.name == *dependency && candidate.kind == "feature");
            if is_feature {
                edges.push(format!(
                    "{} -> {} (base depends on feature)",
                    module.name, dependency
                ));
            }
        }
    }

    edges.sort();
    edges
}

/// True when a module is a feature delivered on demand.
///
/// Dynamic feature modules are named `feature-*` by convention, so the kind
/// alone is not enough to identify one.
pub fn is_on_demand(module: &Module) -> bool {
    module.kind == "feature" && module.name.contains("feature")
}

/// One-line module inventory, e.g. `3 module(s): 1 base, 1 feature, 1 library`.
pub fn summary(modules: &[Module]) -> String {
    let mut base = 0;
    let mut feature = 0;
    let mut library = 0;

    for module in modules {
        match module.kind.as_str() {
            "base" => base += 1,
            "feature" => feature += 1,
            "library" => library += 1,
            _ => {}
        }
    }

    format!(
        "{} module(s): {} base, {} feature, {} library",
        modules.len(),
        base,
        feature,
        library
    )
}

/// First module with this Gradle path.
fn find<'a>(modules: &'a [Module], name: &str) -> Option<&'a Module> {
    modules.iter().find(|module| module.name == name)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Vec<Module> {
        parse(":app base -> :feature-a, :core\n:feature-a feature -> :core\n:core library\n")
    }

    #[test]
    fn parse_two_modules_sorted() {
        let modules = parse(":feature-a feature -> :core\n:app base -> :feature-a, :core\n");
        assert_eq!(
            modules
                .iter()
                .map(|module| module.name.as_str())
                .collect::<Vec<_>>(),
            vec![":app", ":feature-a"]
        );
        assert_eq!(modules[0].dependencies, vec![":core", ":feature-a"]);
        assert_eq!(modules[1].dependencies, vec![":core"]);
    }

    #[test]
    fn parse_keeps_colon() {
        let modules = parse(":app base -> :core\n");
        assert_eq!(modules[0].name, ":app");
        assert_eq!(modules[0].dependencies, vec![":core"]);
    }

    #[test]
    fn graph_maps_names_to_dependencies() {
        assert_eq!(
            graph(&sample()),
            vec![
                (
                    ":app".to_string(),
                    vec![":core".to_string(), ":feature-a".to_string()]
                ),
                (":core".to_string(), vec![]),
                (":feature-a".to_string(), vec![":core".to_string()]),
            ]
        );
    }

    #[test]
    fn direction_valid() {
        let modules = sample();
        assert_eq!(
            direction(":feature-a", ":app", &modules),
            Some("feature depends on base (valid)")
        );
    }

    #[test]
    fn direction_invalid() {
        let modules = sample();
        assert_eq!(
            direction(":app", ":feature-a", &modules),
            Some("base depends on feature (invalid)")
        );
    }

    #[test]
    fn direction_unrelated() {
        let modules = sample();
        assert_eq!(direction(":app", ":core", &modules), Some("unrelated"));
        assert_eq!(
            direction(":feature-a", ":feature-a", &modules),
            Some("unrelated")
        );
    }

    #[test]
    fn direction_unknown_none() {
        let modules = sample();
        assert_eq!(direction(":missing", ":app", &modules), None);
        assert_eq!(direction(":app", ":missing", &modules), None);
    }

    #[test]
    fn edges_keep_source_direction_and_missing_state() {
        let modules = parse(
            ":app base -> :feature-a, :core\n:feature-a feature -> :app, :gone\n:core library",
        );
        let all = edges(&modules, None);
        assert_eq!(all.len(), 4);
        let app_to_feature = all
            .iter()
            .find(|edge| edge.from == ":app" && edge.to == ":feature-a")
            .unwrap();
        assert_eq!(
            app_to_feature.direction,
            Some("base depends on feature (invalid)")
        );
        assert_eq!(app_to_feature.missing, None);
        let feature_to_gone = all
            .iter()
            .find(|edge| edge.from == ":feature-a" && edge.to == ":gone")
            .unwrap();
        assert_eq!(feature_to_gone.direction, None);
        assert!(feature_to_gone
            .missing
            .as_deref()
            .unwrap()
            .contains(":gone"));
        let app_to_core = all
            .iter()
            .find(|edge| edge.from == ":app" && edge.to == ":core")
            .unwrap();
        assert_eq!(app_to_core.direction, Some("unrelated"));
    }

    #[test]
    fn edges_expand_only_the_requested_module() {
        let modules = parse(":app base -> :feature-a\n:feature-a feature -> :app");
        assert_eq!(edges(&modules, Some(":app")).len(), 1);
        assert_eq!(edges(&modules, Some(":feature-a")).len(), 1);
        assert!(edges(&modules, Some(":nope")).is_empty());
    }

    #[test]
    fn invalid_edges_lists_base_to_feature() {
        assert_eq!(
            invalid_edges(&sample()),
            vec![":app -> :feature-a (base depends on feature)".to_string()]
        );
    }

    #[test]
    fn is_on_demand_checks_kind_and_name() {
        let modules = sample();
        assert!(is_on_demand(&modules[2]));
        assert!(!is_on_demand(&modules[0]));
        assert!(!is_on_demand(&Module {
            name: ":search".to_string(),
            kind: "feature".to_string(),
            dependencies: Vec::new(),
        }));
    }

    #[test]
    fn summary_counts_kinds() {
        assert_eq!(
            summary(&sample()),
            "3 module(s): 1 base, 1 feature, 1 library"
        );
    }

    #[test]
    fn empty_input_is_empty() {
        let modules = parse("");
        assert!(modules.is_empty());
        assert!(graph(&modules).is_empty());
        assert!(invalid_edges(&modules).is_empty());
        assert_eq!(direction(":app", ":feature-a", &modules), None);
        assert_eq!(
            summary(&modules),
            "0 module(s): 0 base, 0 feature, 0 library"
        );
    }
}
