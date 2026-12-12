//! Build the release Android App Bundle and locate the artifact it wrote.
//!
//! This is the bundle-side twin of the APK output helpers: Gradle prints the
//! produced `.aab` path among ordinary task output, and the IDE needs that path
//! back for install/deploy, size sanity checks and R8 mapping lookup. Everything
//! here is pure string work, so it compiles and tests on its own with
//! `rustc --edition 2021 --test src/bundlebuild.rs`.

/// A bundle larger than this is almost always an accidental asset dump, and an
/// empty one can never be installed, so both are rejected before deployment.
const MAX_BUNDLE_BYTES: u64 = 150 * 1024 * 1024;

/// Gradle task that builds `variant` of `module` as a bundle.
///
/// Module ids arrive both as `app` and as `:app`; Gradle wants exactly one
/// leading colon, so the leading colons are normalised away and re-added.
pub fn bundle_task(module: &str, variant: &str) -> String {
    let module = module.trim_start_matches(':');
    format!(":{module}:bundle{variant}")
}

/// Pull artifact paths out of Gradle output.
///
/// Build logs mix task headers, timings and warnings with the artifact paths;
/// only trimmed lines ending in `.aab`/`.apk` can be artifacts. The same path is
/// often printed twice (task output and install step), so duplicates are
/// dropped while the first-seen order is kept.
pub fn parse_outputs(text: &str) -> Vec<String> {
    let mut paths: Vec<String> = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        if !(line.ends_with(".aab") || line.ends_with(".apk")) {
            continue;
        }
        // Output lists are tiny, so a linear scan beats allocating a set.
        if !paths.iter().any(|seen| seen == line) {
            paths.push(line.to_string());
        }
    }
    paths
}

/// Find the `.aab` produced for `module`/`variant`.
///
/// Gradle writes bundles to `.../bundle/<variant>/<module>-<variant>.aab`.
/// Variant comparison ignores ASCII case because the directory is lowercased
/// by Gradle while callers pass the IDE's `Release` spelling; Windows `\`
/// separators are normalised first so the same code works on every platform.
pub fn find_aab<'a>(outputs: &'a [String], module: &str, variant: &str) -> Option<&'a str> {
    outputs.iter().map(String::as_str).find(|path| {
        let normalized = path.replace('\\', "/");
        let mut parts = normalized.rsplit('/');
        let (Some(file), Some(dir), Some(bundle)) = (parts.next(), parts.next(), parts.next())
        else {
            return false;
        };
        if bundle != "bundle" || !dir.eq_ignore_ascii_case(variant) {
            return false;
        }
        let Some(stem) = file.strip_suffix(".aab") else {
            return false;
        };
        // Match the module exactly, then the variant case-insensitively, so a
        // neighbouring module (`feature-release.aab`) is not mistaken for app.
        match stem.strip_prefix(module) {
            Some(rest) => rest.starts_with('-') && rest[1..].eq_ignore_ascii_case(variant),
            None => false,
        }
    })
}

/// Reject bundles that cannot be shipped.
///
/// `path` identifies the artifact at the call site but the messages are fixed
/// API strings, so it is only kept for signature clarity.
pub fn size_check(path: &str, size: u64) -> Result<(), String> {
    let _ = path;
    if size == 0 {
        return Err("bundle is empty".to_string());
    }
    if size > MAX_BUNDLE_BYTES {
        return Err("bundle is larger than 150 MB".to_string());
    }
    Ok(())
}

/// R8 mapping file that belongs to a bundle output directory.
///
/// A trailing separator is dropped so callers can pass either the directory
/// as printed by Gradle or one joined from a project path.
pub fn mapping_file(outputs_dir: &str) -> String {
    let dir = outputs_dir.trim_end_matches(|c| c == '/' || c == '\\');
    format!("{dir}/mapping/mapping.txt")
}

/// One-line result for the build log.
///
/// `aab` is the path found by [`find_aab`]; the summary shows only the file
/// name because the directory is already implied by the module and variant.
pub fn summary(module: &str, variant: &str, aab: Option<&str>) -> String {
    let module = module.trim_start_matches(':');
    match aab {
        Some(path) => {
            let name = path
                .rsplit(|c| c == '/' || c == '\\')
                .next()
                .unwrap_or(path);
            format!(":{module}:{variant}: {name}")
        }
        None => format!(":{module}:{variant}: no bundle found"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bundle_task_uses_gradle_naming() {
        assert_eq!(bundle_task("app", "Release"), ":app:bundleRelease");
    }

    #[test]
    fn bundle_task_normalizes_leading_colon() {
        assert_eq!(bundle_task(":app", "Release"), ":app:bundleRelease");
        assert_eq!(bundle_task("::app", "Debug"), ":app:bundleDebug");
    }

    #[test]
    fn parse_outputs_keeps_only_artifact_lines() {
        let log = "> Task :app:bundleRelease\n\
                   BUILD SUCCESSFUL in 12s\n\
                   \x20 app/build/outputs/bundle/release/app-release.aab \x20\n\
                   app/build/outputs/apk/release/app-release.apk\n\
                   mapping saved to app/build/outputs/mapping/mapping.txt\n";
        assert_eq!(
            parse_outputs(log),
            vec![
                "app/build/outputs/bundle/release/app-release.aab".to_string(),
                "app/build/outputs/apk/release/app-release.apk".to_string(),
            ]
        );
    }

    #[test]
    fn parse_outputs_dedupes_keeping_order() {
        let log = "a/one.aab\nb/two.apk\na/one.aab\n";
        assert_eq!(
            parse_outputs(log),
            vec!["a/one.aab".to_string(), "b/two.apk".to_string()]
        );
    }

    #[test]
    fn find_aab_matches_variant() {
        let outputs = vec![
            "app/build/outputs/apk/release/app-release.apk".to_string(),
            "app/build/outputs/bundle/release/app-release.aab".to_string(),
        ];
        assert_eq!(
            find_aab(&outputs, "app", "release"),
            Some("app/build/outputs/bundle/release/app-release.aab")
        );
    }

    #[test]
    fn find_aab_is_case_insensitive_for_variant() {
        let outputs = vec!["app/build/outputs/bundle/release/app-release.aab".to_string()];
        assert_eq!(find_aab(&outputs, "app", "Release"), Some(outputs[0].as_str()));
    }

    #[test]
    fn find_aab_missing_returns_none() {
        let outputs = vec![
            "app/build/outputs/bundle/debug/app-debug.aab".to_string(),
            "app/build/outputs/apk/release/app-release.apk".to_string(),
            "feature/build/outputs/bundle/release/feature-release.aab".to_string(),
        ];
        assert_eq!(find_aab(&outputs, "app", "release"), None);
    }

    #[test]
    fn find_aab_normalizes_windows_separators() {
        let outputs =
            vec![r"C:\work\app\build\outputs\bundle\release\app-release.aab".to_string()];
        assert_eq!(
            find_aab(&outputs, "app", "release"),
            Some(outputs[0].as_str())
        );
    }

    #[test]
    fn size_check_accepts_shippable_bundle() {
        assert_eq!(size_check("app-release.aab", 42 * 1024 * 1024), Ok(()));
        assert_eq!(size_check("app-release.aab", MAX_BUNDLE_BYTES), Ok(()));
    }

    #[test]
    fn size_check_rejects_empty_bundle() {
        assert_eq!(
            size_check("app-release.aab", 0),
            Err("bundle is empty".to_string())
        );
    }

    #[test]
    fn size_check_rejects_oversized_bundle() {
        assert_eq!(
            size_check("app-release.aab", MAX_BUNDLE_BYTES + 1),
            Err("bundle is larger than 150 MB".to_string())
        );
    }

    #[test]
    fn mapping_file_lives_under_outputs() {
        assert_eq!(
            mapping_file("app/build/outputs"),
            "app/build/outputs/mapping/mapping.txt"
        );
        assert_eq!(
            mapping_file("app/build/outputs/"),
            "app/build/outputs/mapping/mapping.txt"
        );
    }

    #[test]
    fn summary_names_the_bundle() {
        assert_eq!(
            summary(
                "app",
                "Release",
                Some("app/build/outputs/bundle/release/app-release.aab")
            ),
            ":app:Release: app-release.aab"
        );
        assert_eq!(
            summary(
                ":app",
                "Release",
                Some(r"C:\out\bundle\release\app-release.aab")
            ),
            ":app:Release: app-release.aab"
        );
    }

    #[test]
    fn summary_reports_missing_bundle() {
        assert_eq!(
            summary("app", "Release", None),
            ":app:Release: no bundle found"
        );
    }
}
