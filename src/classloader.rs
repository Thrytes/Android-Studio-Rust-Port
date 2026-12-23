//! Heap class loader inspection.
//!
//! The heap dump lists runtime classes as `com.app.Foo loader=PathClassLoader(123)`.
//! The same binary name can be loaded twice by different loaders, and those are
//! different runtime classes with separate statics. This module keeps every copy
//! separate and answers which loaders a binary name was seen under.

use std::collections::BTreeMap;

/// One loaded class copy: binary name plus the loader that defined it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RuntimeClass {
    pub name: String,
    pub loader: String,
}

/// Parse `name loader=Loader(id)` lines, sorted by name then loader.
///
/// Lines without a ` loader=` separator are ignored: a heap line with no loader
/// cannot be attributed to a runtime class, and guessing one would merge copies
/// that must stay separate.
pub fn parse(text: &str) -> Vec<RuntimeClass> {
    let mut classes = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let Some((name, loader)) = line.split_once(" loader=") else {
            continue;
        };
        let name = name.trim();
        let loader = loader.trim();
        if name.is_empty() || loader.is_empty() {
            continue;
        }
        classes.push(RuntimeClass {
            name: name.to_string(),
            loader: loader.to_string(),
        });
    }
    // Sorting here makes every later view (list, group, summary) stable without
    // re-sorting, and keeps duplicate copies adjacent for inspection.
    classes.sort_by(|left, right| {
        left.name
            .cmp(&right.name)
            .then_with(|| left.loader.cmp(&right.loader))
    });
    classes
}

/// Every runtime copy of `name`, one per loader entry.
pub fn by_name<'a>(classes: &'a [RuntimeClass], name: &str) -> Vec<&'a RuntimeClass> {
    classes.iter().filter(|class| class.name == name).collect()
}

/// Unique loaders that defined `name`, sorted.
pub fn loaders(classes: &[RuntimeClass], name: &str) -> Vec<String> {
    let mut seen: Vec<String> = by_name(classes, name)
        .into_iter()
        .map(|class| class.loader.clone())
        .collect();
    seen.sort();
    seen.dedup();
    seen
}

/// True when both copies were defined by the same loader.
///
/// The binary name alone does not decide this: two copies from one loader are
/// one runtime class, while the same name under two loaders is two classes.
pub fn same_loader(a: &RuntimeClass, b: &RuntimeClass) -> bool {
    a.loader == b.loader
}

/// Binary names with the loaders seen for them, both sorted.
pub fn group(classes: &[RuntimeClass]) -> Vec<(String, Vec<String>)> {
    let mut groups: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for class in classes {
        groups
            .entry(class.name.clone())
            .or_default()
            .push(class.loader.clone());
    }
    groups
        .into_iter()
        .map(|(name, mut seen)| {
            seen.sort();
            seen.dedup();
            (name, seen)
        })
        .collect()
}

/// One-line count for the heap list, e.g. `3 class(es), 1 duplicated name(s)`.
///
/// A name counts as duplicated only when it was loaded by more than one loader:
/// repeated entries from the same loader are the same runtime class and would
/// not need separating in the UI.
pub fn summary(classes: &[RuntimeClass]) -> String {
    let duplicated = group(classes)
        .iter()
        .filter(|(_, seen)| seen.len() > 1)
        .count();
    format!(
        "{} class(es), {} duplicated name(s)",
        classes.len(),
        duplicated
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pairs(classes: &[RuntimeClass]) -> Vec<(&str, &str)> {
        classes
            .iter()
            .map(|class| (class.name.as_str(), class.loader.as_str()))
            .collect()
    }

    fn sample() -> Vec<RuntimeClass> {
        parse(
            "com.app.Bar loader=PathClassLoader(123)\n\
             com.app.Foo loader=PathClassLoader(123)\n\
             com.app.Foo loader=BootClassLoader(1)\n",
        )
    }

    #[test]
    fn parse_two_sorted() {
        let classes = parse(
            "com.app.Foo loader=PathClassLoader(123)\n\
             com.app.Foo loader=BootClassLoader(1)\n",
        );
        assert_eq!(
            pairs(&classes),
            vec![
                ("com.app.Foo", "BootClassLoader(1)"),
                ("com.app.Foo", "PathClassLoader(123)"),
            ]
        );
    }

    #[test]
    fn by_name_returns_every_copy() {
        let classes = sample();
        assert_eq!(by_name(&classes, "com.app.Foo").len(), 2);
        assert!(by_name(&classes, "com.app.Missing").is_empty());
    }

    #[test]
    fn loaders_unique_sorted() {
        // The same loader appears twice; the list must still hold it once.
        let classes = parse(
            "com.app.Foo loader=PathClassLoader(123)\n\
             com.app.Foo loader=BootClassLoader(1)\n\
             com.app.Foo loader=PathClassLoader(123)\n",
        );
        assert_eq!(
            loaders(&classes, "com.app.Foo"),
            vec!["BootClassLoader(1)", "PathClassLoader(123)"]
        );
        assert!(loaders(&classes, "com.app.Missing").is_empty());
    }

    #[test]
    fn same_loader_true() {
        let a = RuntimeClass {
            name: "com.app.Foo".to_string(),
            loader: "PathClassLoader(123)".to_string(),
        };
        let b = RuntimeClass {
            name: "com.app.Bar".to_string(),
            loader: "PathClassLoader(123)".to_string(),
        };
        assert!(same_loader(&a, &b));
    }

    #[test]
    fn same_loader_false() {
        let a = RuntimeClass {
            name: "com.app.Foo".to_string(),
            loader: "PathClassLoader(123)".to_string(),
        };
        let b = RuntimeClass {
            name: "com.app.Foo".to_string(),
            loader: "BootClassLoader(1)".to_string(),
        };
        assert!(!same_loader(&a, &b));
    }

    #[test]
    fn group_by_name() {
        assert_eq!(
            group(&sample()),
            vec![
                (
                    "com.app.Bar".to_string(),
                    vec!["PathClassLoader(123)".to_string()]
                ),
                (
                    "com.app.Foo".to_string(),
                    vec![
                        "BootClassLoader(1)".to_string(),
                        "PathClassLoader(123)".to_string()
                    ],
                ),
            ]
        );
    }

    #[test]
    fn summary_counts_duplicated_names() {
        assert_eq!(summary(&sample()), "3 class(es), 1 duplicated name(s)");
        // Same name and loader twice is one runtime class, not a duplicate name.
        assert_eq!(
            summary(&parse("com.a loader=L\ncom.a loader=L")),
            "2 class(es), 0 duplicated name(s)"
        );
    }

    #[test]
    fn empty_input() {
        assert!(parse("").is_empty());
        assert!(by_name(&[], "com.a").is_empty());
        assert!(loaders(&[], "com.a").is_empty());
        assert!(group(&[]).is_empty());
        assert_eq!(summary(&[]), "0 class(es), 0 duplicated name(s)");
    }
}
