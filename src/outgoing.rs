//! Inspect the artifacts a module publishes.
//!
//! A producer module writes one file per variant (an AAR, APK, AAB or JAR).
//! The artifacts view needs to list those files, find the one belonging to a
//! selected variant and show a compact count. The input is line-oriented
//! (`:lib release lib-release.aar aar`), so parsing, lookup and path joining
//! are plain string work. This file compiles on its own with
//! `rustc --edition 2021 --test src/outgoing.rs`.

/// One file published by a module for a variant.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Artifact {
    /// Module id as written by Gradle, normally with its leading colon.
    pub module: String,
    /// Build variant, e.g. `debug` or `release`.
    pub variant: String,
    /// File name inside the variant's output directory.
    pub file: String,
    /// Lowercase artifact kind: `aar`, `apk`, `aab` or `jar`.
    pub kind: String,
}

/// Known kinds in display order; summaries follow this order so equal inputs
/// always produce the same line. Unknown kinds are rejected by the parser.
const KINDS: [&str; 4] = ["aar", "apk", "aab", "jar"];

/// Parse one artifact per non-empty line.
///
/// Each line has four whitespace-separated fields:
/// `module variant file kind`. Malformed lines are skipped so a partially
/// understood listing still yields the entries it did contain. The result is
/// sorted by module and then variant; the stable sort keeps repeated
/// module/variant pairs in input order.
pub fn parse(text: &str) -> Vec<Artifact> {
    let mut artifacts: Vec<Artifact> = text.lines().filter_map(parse_line).collect();
    artifacts.sort_by(|left, right| {
        left.module
            .cmp(&right.module)
            .then_with(|| left.variant.cmp(&right.variant))
    });
    artifacts
}

/// Parse a single `module variant file kind` line.
fn parse_line(line: &str) -> Option<Artifact> {
    let mut fields = line.split_whitespace();
    let module = fields.next()?;
    let variant = fields.next()?;
    let file = fields.next()?;
    let kind = fields.next()?.to_ascii_lowercase();

    // A fifth field means this is not an artifact line. Kinds are checked here
    // so callers never have to defend against a typo in the listing.
    if fields.next().is_some() || !KINDS.contains(&kind.as_str()) {
        return None;
    }

    Some(Artifact {
        module: module.to_string(),
        variant: variant.to_string(),
        file: file.to_string(),
        kind,
    })
}

/// Find the artifact for `module`/`variant`.
///
/// Module comparison is exact but accepts the id with or without its leading
/// colon, because Gradle paths and UI selections spell it both ways. Variant
/// comparison ignores ASCII case, matching Gradle's lowercased output
/// directory against the IDE's `Release` spelling.
pub fn locate<'a>(
    artifacts: &'a [Artifact],
    module: &str,
    variant: &str,
) -> Option<&'a Artifact> {
    let wanted_module = module_id(module);
    artifacts.iter().find(|artifact| {
        module_id(&artifact.module) == wanted_module
            && artifact.variant.eq_ignore_ascii_case(variant)
    })
}

/// Strip the optional leading colon from a module id.
fn module_id(module: &str) -> &str {
    module.trim_start_matches(':')
}

/// All artifacts published by `module`, in their original order.
///
/// The module id is compared with or without its leading colon, like
/// [`locate`].
pub fn by_module<'a>(artifacts: &'a [Artifact], module: &str) -> Vec<&'a Artifact> {
    let wanted = module_id(module);
    artifacts
        .iter()
        .filter(|artifact| module_id(&artifact.module) == wanted)
        .collect()
}

/// A located artifact with its file path and the listing summary.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Report {
    pub artifact: Artifact,
    /// Full path below the outputs directory.
    pub path: String,
    /// `summary` of the whole listing.
    pub summary: String,
}

/// Resolve `module`/`variant` to one artifact and its file path.
///
/// `None` when that variant published nothing.
pub fn report(
    artifacts: &[Artifact],
    module: &str,
    variant: &str,
    outputs_dir: &str,
) -> Option<Report> {
    let artifact = locate(artifacts, module, variant)?.clone();
    Some(Report {
        path: path(&artifact, outputs_dir),
        summary: summary(artifacts),
        artifact,
    })
}

/// All artifacts of `kind`, in their original order.
pub fn by_kind<'a>(artifacts: &'a [Artifact], kind: &str) -> Vec<&'a Artifact> {
    artifacts
        .iter()
        .filter(|artifact| artifact.kind == kind)
        .collect()
}

/// Full path of an artifact below its outputs directory.
///
/// The result always uses forward slashes so it is stable on Windows and in
/// reports. A trailing separator on `outputs_dir` is dropped to avoid a double
/// slash.
pub fn path(artifact: &Artifact, outputs_dir: &str) -> String {
    let dir = outputs_dir
        .trim_end_matches(|ch| ch == '/' || ch == '\\')
        .replace('\\', "/");
    let variant = artifact.variant.replace('\\', "/");
    let file = artifact.file.replace('\\', "/");
    let file = file.trim_start_matches('/');

    if dir.is_empty() {
        format!("{variant}/{file}")
    } else {
        format!("{dir}/{variant}/{file}")
    }
}

/// One-line count grouped by kind, for example `3 artifact(s): 1 aar, 2 apk`.
///
/// Kinds with a zero count are omitted; an empty list is just `0 artifact(s)`.
pub fn summary(artifacts: &[Artifact]) -> String {
    let mut out = format!("{} artifact(s)", artifacts.len());
    let mut parts = Vec::new();

    for kind in KINDS {
        let count = artifacts
            .iter()
            .filter(|artifact| artifact.kind == kind)
            .count();
        if count > 0 {
            parts.push(format!("{count} {kind}"));
        }
    }

    if !parts.is_empty() {
        out.push_str(": ");
        out.push_str(&parts.join(", "));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn artifact(module: &str, variant: &str, file: &str, kind: &str) -> Artifact {
        Artifact {
            module: module.to_string(),
            variant: variant.to_string(),
            file: file.to_string(),
            kind: kind.to_string(),
        }
    }

    const LISTING: &str = ":lib release lib-release.aar aar\n:app debug app-debug.apk apk";

    #[test]
    fn parses_two_lines_sorted_by_module_then_variant() {
        assert_eq!(
            parse(LISTING),
            vec![
                artifact(":app", "debug", "app-debug.apk", "apk"),
                artifact(":lib", "release", "lib-release.aar", "aar"),
            ]
        );
        // Within one module the variant decides the order.
        assert_eq!(
            parse(":app release app-release.apk apk\n:app debug app-debug.apk apk"),
            vec![
                artifact(":app", "debug", "app-debug.apk", "apk"),
                artifact(":app", "release", "app-release.apk", "apk"),
            ]
        );
    }

    #[test]
    fn skips_malformed_and_unknown_kind_lines() {
        let text = ":app debug app-debug.apk apk\n\
                    :app debug missing-kind\n\
                    :app debug app-debug.apk zip\n\
                    :app debug app-debug.apk apk extra\n";
        assert_eq!(
            parse(text),
            vec![artifact(":app", "debug", "app-debug.apk", "apk")]
        );
    }

    #[test]
    fn locate_accepts_module_with_and_without_colon() {
        let artifacts = parse(LISTING);
        assert_eq!(
            locate(&artifacts, ":app", "DEBUG").map(|found| found.file.as_str()),
            Some("app-debug.apk")
        );
        assert_eq!(
            locate(&artifacts, "app", "debug").map(|found| found.file.as_str()),
            Some("app-debug.apk")
        );
    }

    #[test]
    fn locate_missing_returns_none() {
        let artifacts = parse(LISTING);
        assert_eq!(locate(&artifacts, ":app", "release"), None);
        assert_eq!(locate(&artifacts, ":missing", "debug"), None);
        assert_eq!(locate(&[], ":app", "debug"), None);
    }

    #[test]
    fn by_kind_filters_one_kind() {
        let artifacts = parse(LISTING);
        assert_eq!(
            by_kind(&artifacts, "apk"),
            vec![&artifact(":app", "debug", "app-debug.apk", "apk")]
        );
        assert_eq!(by_kind(&artifacts, "aar").len(), 1);
        assert!(by_kind(&artifacts, "aab").is_empty());
    }

    #[test]
    fn path_joins_variant_and_file_with_forward_slashes() {
        let apk = artifact(":app", "debug", "app-debug.apk", "apk");
        assert_eq!(
            path(&apk, "build/outputs/apk"),
            "build/outputs/apk/debug/app-debug.apk"
        );
        assert_eq!(
            path(&apk, r"build\outputs\apk\"),
            "build/outputs/apk/debug/app-debug.apk"
        );
    }

    #[test]
    fn summary_counts_by_kind_in_display_order() {
        let artifacts = vec![
            artifact(":app", "release", "app-release.apk", "apk"),
            artifact(":lib", "release", "lib-release.aar", "aar"),
            artifact(":app", "debug", "app-debug.apk", "apk"),
        ];
        assert_eq!(summary(&artifacts), "3 artifact(s): 1 aar, 2 apk");
    }

    #[test]
    fn empty_input_is_empty() {
        assert!(parse("").is_empty());
        assert_eq!(summary(&[]), "0 artifact(s)");
        assert!(by_kind(&[], "apk").is_empty());
        assert_eq!(locate(&[], ":app", "debug"), None);
        assert!(by_module(&[], ":app").is_empty());
        assert_eq!(report(&[], ":app", "debug", ""), None);
    }

    #[test]
    fn by_module_accepts_both_module_spellings() {
        let artifacts = vec![
            artifact(":app", "debug", "app-debug.apk", "apk"),
            artifact(":lib", "release", "lib-release.aar", "aar"),
            artifact("app", "release", "app-release.apk", "apk"),
        ];
        assert_eq!(by_module(&artifacts, "app").len(), 2);
        assert_eq!(by_module(&artifacts, ":app").len(), 2);
        assert_eq!(by_module(&artifacts, ":lib").len(), 1);
        assert!(by_module(&artifacts, ":other").is_empty());
    }

    #[test]
    fn report_locates_one_variant_and_its_path() {
        let artifacts = vec![
            artifact(":app", "debug", "app-debug.apk", "apk"),
            artifact(":lib", "release", "lib-release.aar", "aar"),
        ];
        let found = report(&artifacts, "app", "Debug", "build/outputs").unwrap();
        assert_eq!(found.artifact.file, "app-debug.apk");
        assert_eq!(found.path, "build/outputs/debug/app-debug.apk");
        assert_eq!(found.summary, "2 artifact(s): 1 aar, 1 apk");
        // A variant that published nothing resolves to nothing.
        assert_eq!(report(&artifacts, ":app", "release", "build/outputs"), None);
    }
}
