//! Dependency conflict explanation (parity item RS-501).
//!
//! Reads a flattened dependency graph, one request per line, and explains why
//! a resolved module ended up at its version: which versions were requested,
//! which projects asked for them, and whether a `constraint` or `force` line
//! pins it. Both arrow directions used by Gradle-style reports are accepted.
//!
//! Parsing is line based and string only. It uses only `std`, so it compiles
//! and tests as its own crate root.

use std::cmp::Ordering;
use std::collections::BTreeMap;

/// The application project. Requests from it are direct dependencies.
///
/// `app` is the root project in the reports this tool reads (see the parity
/// example `app -> androidx.core:core:1.12.0`); a leading Gradle `:` is ignored.
const ROOT_PROJECT: &str = "app";

/// One dependency request: `from` asks for `module` at `version`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Request {
    pub from: String,
    pub module: String,
    pub version: String,
    pub direct: bool,
}

/// Parses request lines such as `app -> androidx.core:core:1.12.0`.
///
/// The reverse form `androidx.core:core:1.12.0 <- app` is accepted too. Lines
/// are deduplicated by (from, module, version) and sorted by that same key so
/// callers get a stable report regardless of input order.
pub fn parse(text: &str) -> Vec<Request> {
    let mut found = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let (from, coordinate) = if let Some((left, right)) = line.split_once("->") {
            (left.trim(), right.trim())
        } else if let Some((left, right)) = line.split_once("<-") {
            // Reverse report: coordinate first, requesting project last.
            (right.trim(), left.trim())
        } else {
            continue;
        };
        if from.is_empty() {
            continue;
        }
        let Some((module, version)) = split_coordinate(coordinate) else {
            continue;
        };
        found.push(Request {
            from: from.to_string(),
            module,
            version,
            direct: is_root(from),
        });
    }
    found.sort_by(|a, b| {
        a.from
            .cmp(&b.from)
            .then_with(|| a.module.cmp(&b.module))
            .then_with(|| a.version.cmp(&b.version))
    });
    found.dedup_by(|a, b| a.from == b.from && a.module == b.module && a.version == b.version);
    found
}

/// Resolves each module to its highest requested version.
///
/// Versions are compared by numeric segments, so `1.10` beats `1.9`; a plain
/// string sort would pick `1.9`. The result is sorted by module name.
pub fn selected(requests: &[Request]) -> Vec<(String, String)> {
    let mut best: BTreeMap<String, String> = BTreeMap::new();
    for request in requests {
        match best.get(&request.module) {
            Some(version) if compare_versions(&request.version, version) != Ordering::Greater => {}
            _ => {
                best.insert(request.module.clone(), request.version.clone());
            }
        }
    }
    best.into_iter().collect()
}

/// Parses pin lines such as `constraint androidx.core:core:1.10.0`.
///
/// `force gson:2.10` is treated the same way: both mean "this module may not
/// resolve above the given version". Duplicate pins are removed and the rest
/// are sorted by (module, version).
pub fn constraints(text: &str) -> Vec<(String, String)> {
    let mut found = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let Some(rest) = line
            .strip_prefix("constraint")
            .or_else(|| line.strip_prefix("force"))
        else {
            continue;
        };
        // Require a separator so a word like `forced` is not read as `force`.
        if !rest.starts_with(|c: char| c.is_whitespace()) {
            continue;
        }
        if let Some((module, version)) = split_coordinate(rest.trim()) {
            found.push((module, version));
        }
    }
    found.sort();
    found.dedup();
    found
}

/// Modules requested at more than one distinct version.
///
/// Each entry carries the conflicting versions, sorted numerically. Modules
/// with a single requested version are not conflicts, so they are omitted.
pub fn conflicts(requests: &[Request]) -> Vec<(String, Vec<String>)> {
    let mut by_module: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for request in requests {
        let versions = by_module.entry(request.module.clone()).or_default();
        if !versions.iter().any(|version| version == &request.version) {
            versions.push(request.version.clone());
        }
    }
    let mut found = Vec::new();
    for (module, mut versions) in by_module {
        if versions.len() > 1 {
            versions.sort_by(|a, b| compare_versions(a, b));
            found.push((module, versions));
        }
    }
    found
}

/// Human-readable reasons for the version `module` resolves to.
///
/// The first line names the winner and every requested version, followed by
/// one line per requesting project and one per pin. A module nobody requested
/// yields exactly `no requests`.
pub fn explain(
    requests: &[Request],
    constraints: &[(String, String)],
    module: &str,
) -> Vec<String> {
    let mut versions: Vec<&str> = requests
        .iter()
        .filter(|request| request.module == module)
        .map(|request| request.version.as_str())
        .collect();
    if versions.is_empty() {
        return vec!["no requests".to_string()];
    }
    versions.sort_by(|a, b| compare_versions(a, b));
    versions.dedup();
    let winner = versions[versions.len() - 1];

    let mut reasons = vec![format!(
        "{} {} selected (highest of {})",
        module,
        winner,
        versions.join(", ")
    )];

    let mut froms: Vec<&str> = requests
        .iter()
        .filter(|request| request.module == module)
        .map(|request| request.from.as_str())
        .collect();
    froms.sort();
    froms.dedup();
    for from in froms {
        reasons.push(format!("requested by {}", from));
    }

    let mut pins: Vec<&str> = constraints
        .iter()
        .filter(|(pinned, _)| pinned == module)
        .map(|(_, version)| version.as_str())
        .collect();
    pins.sort_by(|a, b| compare_versions(a, b));
    pins.dedup();
    for version in pins {
        reasons.push(format!("constrained to {}", version));
    }

    reasons
}

/// One-line count of the report: requests, modules, conflicts and pins.
pub fn summary(requests: &[Request], constraints: &[(String, String)]) -> String {
    format!(
        "{} request(s), {} module(s), {} conflict(s), {} constraint(s)",
        requests.len(),
        selected(requests).len(),
        conflicts(requests).len(),
        constraints.len()
    )
}

/// Splits `group:artifact:version` at the last colon.
fn split_coordinate(text: &str) -> Option<(String, String)> {
    let (module, version) = text.rsplit_once(':')?;
    let module = module.trim();
    let version = version.trim();
    if module.is_empty() || version.is_empty() {
        return None;
    }
    Some((module.to_string(), version.to_string()))
}

/// Whether `from` names the root project.
fn is_root(from: &str) -> bool {
    from.trim_start_matches(':') == ROOT_PROJECT
}

/// Numeric version ordering: segment by segment, missing segments count as 0.
///
/// Equal numeric keys fall back to string order so the result stays total and
/// deterministic for pre-release suffixes the numeric key ignores.
fn compare_versions(a: &str, b: &str) -> Ordering {
    let left = version_key(a);
    let right = version_key(b);
    for index in 0..left.len().max(right.len()) {
        let l = left.get(index).copied().unwrap_or(0);
        let r = right.get(index).copied().unwrap_or(0);
        match l.cmp(&r) {
            Ordering::Equal => {}
            other => return other,
        }
    }
    a.cmp(b)
}

/// Numeric segments of a version, ignoring separators and text suffixes.
fn version_key(version: &str) -> Vec<u64> {
    version
        .split(|c: char| !c.is_ascii_digit())
        .filter(|part| !part.is_empty())
        .map(|part| part.parse().unwrap_or(u64::MAX))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn request(from: &str, module: &str, version: &str) -> Request {
        Request {
            from: from.to_string(),
            module: module.to_string(),
            version: version.to_string(),
            direct: is_root(from),
        }
    }

    #[test]
    fn parses_dot_arrow() {
        let found = parse("app -> androidx.core:core:1.12.0\nlib -> gson:2.10");
        assert_eq!(
            found,
            vec![
                request("app", "androidx.core:core", "1.12.0"),
                request("lib", "gson", "2.10"),
            ]
        );
        // Only the root project is a direct request.
        assert!(found[0].direct);
        assert!(!found[1].direct);
    }

    #[test]
    fn parses_reverse_arrow() {
        let found = parse("androidx.core:core:1.12.0 <- app");
        assert_eq!(found, vec![request("app", "androidx.core:core", "1.12.0")]);
        assert!(found[0].direct);
    }

    #[test]
    fn dedupes_and_sorts() {
        let found = parse(
            "lib -> gson:2.10\napp -> gson:2.10\napp -> gson:2.10\nlib -> gson:2.10\n",
        );
        assert_eq!(
            found,
            vec![
                request("app", "gson", "2.10"),
                request("lib", "gson", "2.10"),
            ]
        );
    }

    #[test]
    fn selected_picks_highest() {
        let requests = vec![
            request("app", "androidx.core:core", "1.10.0"),
            request("lib", "androidx.core:core", "1.12.0"),
            request("app", "gson", "2.10"),
        ];
        assert_eq!(
            selected(&requests),
            vec![
                ("androidx.core:core".to_string(), "1.12.0".to_string()),
                ("gson".to_string(), "2.10".to_string()),
            ]
        );
    }

    #[test]
    fn numeric_version_compare() {
        // 10 is numerically greater than 9 even though "1.9" sorts later as text.
        assert_eq!(compare_versions("1.9", "1.10"), Ordering::Less);
        assert_eq!(compare_versions("2.0", "1.99"), Ordering::Greater);
        let requests = vec![
            request("app", "m", "1.9"),
            request("lib", "m", "1.10"),
        ];
        assert_eq!(selected(&requests), vec![("m".to_string(), "1.10".to_string())]);
    }

    #[test]
    fn parses_constraints() {
        let found = constraints(
            "constraint androidx.core:core:1.10.0\nforce gson:2.10\nforced ignored:1.0\n# note\n",
        );
        assert_eq!(
            found,
            vec![
                ("androidx.core:core".to_string(), "1.10.0".to_string()),
                ("gson".to_string(), "2.10".to_string()),
            ]
        );
    }

    #[test]
    fn finds_conflicts() {
        let requests = vec![
            request("app", "androidx.core:core", "1.12.0"),
            request("lib", "androidx.core:core", "1.10.0"),
            request("lib", "androidx.core:core", "1.10.0"),
            request("app", "gson", "2.10"),
        ];
        assert_eq!(
            conflicts(&requests),
            vec![(
                "androidx.core:core".to_string(),
                vec!["1.10.0".to_string(), "1.12.0".to_string()],
            )]
        );
    }

    #[test]
    fn explains_selected_with_reasons() {
        let requests = vec![
            request("lib", "androidx.core:core", "1.10.0"),
            request("app", "androidx.core:core", "1.12.0"),
        ];
        assert_eq!(
            explain(&requests, &[], "androidx.core:core"),
            vec![
                "androidx.core:core 1.12.0 selected (highest of 1.10.0, 1.12.0)",
                "requested by app",
                "requested by lib",
            ]
        );
    }

    #[test]
    fn explains_constraint() {
        let requests = vec![
            request("app", "androidx.core:core", "1.12.0"),
            request("lib", "androidx.core:core", "1.10.0"),
        ];
        let pins = vec![("androidx.core:core".to_string(), "1.10.0".to_string())];
        assert_eq!(
            explain(&requests, &pins, "androidx.core:core"),
            vec![
                "androidx.core:core 1.12.0 selected (highest of 1.10.0, 1.12.0)",
                "requested by app",
                "requested by lib",
                "constrained to 1.10.0",
            ]
        );
    }

    #[test]
    fn explains_none() {
        assert_eq!(explain(&[], &[], "gson"), vec!["no requests"]);
    }

    #[test]
    fn summarizes_counts() {
        let requests = parse(
            "app -> androidx.core:core:1.12.0\n\
             app -> androidx.core:core:1.10.0\n\
             lib -> androidx.core:core:1.12.0\n\
             lib -> gson:2.10\n\
             app -> gson:2.10\n",
        );
        let pins = constraints("constraint gson:2.9");
        assert_eq!(
            summary(&requests, &pins),
            "5 request(s), 2 module(s), 1 conflict(s), 1 constraint(s)"
        );
    }

    #[test]
    fn handles_empty_input() {
        assert!(parse("").is_empty());
        assert!(selected(&[]).is_empty());
        assert!(constraints("").is_empty());
        assert!(conflicts(&[]).is_empty());
        assert_eq!(explain(&[], &[], "x"), vec!["no requests"]);
        assert_eq!(
            summary(&[], &[]),
            "0 request(s), 0 module(s), 0 conflict(s), 0 constraint(s)"
        );
    }
}
