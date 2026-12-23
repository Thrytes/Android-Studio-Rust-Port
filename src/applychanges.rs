//! Apply Changes: classify edits and decide whether a running app can be patched.
//!
//! Android Studio can push some changes into a running app instead of doing a
//! full build and rerun. Resource edits are pushed, code edits are hot-swapped,
//! but manifest edits and anything that cannot be patched (for example a method
//! signature change) force a full rerun. This module is the classification
//! foundation: it maps each changed path to a [`ChangeKind`] and turns a list of
//! changes into a plan.

/// How one changed file can be applied to a running app.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChangeKind {
    /// A resource XML file under `res/`; pushed without recompiling code.
    Resource,
    /// Kotlin/Java code that the patcher supports; hot-swapped.
    Code,
    /// `AndroidManifest.xml`; the app has to be rebuilt and restarted.
    Manifest,
    /// Anything the patcher cannot apply; the caller must rerun.
    Unsupported,
}

/// Classify one changed path.
///
/// `patch_supported` says whether the code patcher can handle this file. It is
/// only consulted for Kotlin/Java sources: resources are pushed and the
/// manifest always needs a rerun. A Kotlin/Java file the patcher cannot handle
/// (for example a method signature change) is [`ChangeKind::Unsupported`]
/// because such a change cannot be hot-swapped.
pub fn classify(path: &str, patch_supported: bool) -> ChangeKind {
    let file = file_name(path);
    let lower = file.to_ascii_lowercase();

    if lower.ends_with(".xml") && in_res_dir(path) {
        return ChangeKind::Resource;
    }

    // Android requires the exact manifest name, so match it case-sensitively.
    if file == "AndroidManifest.xml" {
        return ChangeKind::Manifest;
    }

    if lower.ends_with(".kt") || lower.ends_with(".java") {
        return if patch_supported {
            ChangeKind::Code
        } else {
            ChangeKind::Unsupported
        };
    }

    ChangeKind::Unsupported
}

/// The first path that blocks Apply Changes, with a human-readable reason.
///
/// Returns `None` when every change can be applied to the running app.
pub fn requires_rerun(changes: &[(String, bool)]) -> Option<String> {
    changes
        .iter()
        .find_map(|(path, patch_supported)| rerun_reason(path, *patch_supported))
}

/// Why one change blocks Apply Changes, or `None` when it can be applied.
fn rerun_reason(path: &str, patch_supported: bool) -> Option<String> {
    match classify(path, patch_supported) {
        ChangeKind::Manifest => Some(format!("{path}: manifest changes need a full rerun")),
        ChangeKind::Unsupported => Some(format!("{path}: unsupported change needs a full rerun")),
        ChangeKind::Resource | ChangeKind::Code => None,
    }
}

/// Ordered steps to apply `changes` to a running app.
///
/// A blocking change wins: the plan is then a single rerun step, because
/// pushing or hot-swapping anything else on top of a stale manifest would be
/// misleading. Otherwise resources are pushed before code is swapped.
pub fn apply_plan(changes: &[(String, bool)]) -> Vec<String> {
    if let Some((path, _)) = changes.iter().find(|(path, patch_supported)| {
        matches!(
            classify(path, *patch_supported),
            ChangeKind::Manifest | ChangeKind::Unsupported
        )
    }) {
        return vec![format!("Full rerun required: {path}")];
    }

    let mut resources = 0usize;
    let mut code = 0usize;
    for (path, patch_supported) in changes {
        match classify(path, *patch_supported) {
            ChangeKind::Resource => resources += 1,
            ChangeKind::Code => code += 1,
            // Unreachable: blocking kinds returned above.
            ChangeKind::Manifest | ChangeKind::Unsupported => {}
        }
    }

    let mut steps = Vec::new();
    if resources > 0 {
        steps.push(format!("Push {resources} resource change(s)"));
    }
    if code > 0 {
        steps.push(format!("Hot-swap {code} code change(s)"));
    }
    steps
}

/// Compact count of the changes by kind, for status output.
pub fn summary(changes: &[(String, bool)]) -> String {
    let mut resources = 0usize;
    let mut code = 0usize;
    let mut manifests = 0usize;
    let mut unsupported = 0usize;
    for (path, patch_supported) in changes {
        match classify(path, *patch_supported) {
            ChangeKind::Resource => resources += 1,
            ChangeKind::Code => code += 1,
            ChangeKind::Manifest => manifests += 1,
            ChangeKind::Unsupported => unsupported += 1,
        }
    }

    let mut parts = Vec::new();
    if resources > 0 {
        parts.push(format!("{resources} resource"));
    }
    if code > 0 {
        parts.push(format!("{code} code"));
    }
    if manifests > 0 {
        parts.push(format!("{manifests} manifest"));
    }
    if unsupported > 0 {
        parts.push(format!("{unsupported} unsupported"));
    }

    if parts.is_empty() {
        format!("{} change(s)", changes.len())
    } else {
        format!("{} change(s): {}", changes.len(), parts.join(", "))
    }
}

/// Whether every change can be applied without a full rerun.
pub fn is_applyable(changes: &[(String, bool)]) -> bool {
    requires_rerun(changes).is_none()
}

/// What to do with a batch of changes for the app that is (or is not) running.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Decision {
    /// Whether [`Decision::steps`] can be applied to the running app as-is.
    pub applyable: bool,
    /// Ordered steps for the running app; empty when a rerun is required.
    pub steps: Vec<String>,
    /// Why Apply Changes cannot run, in input order.
    pub rerun_reasons: Vec<String>,
}

/// Decide how to apply `changes` to the app, explaining every blocker.
///
/// [`requires_rerun`] stops at the first blocking path and knows nothing about
/// whether the app is running; this reports all blockers plus the running
/// state, so the UI can explain the decision instead of only refusing.
pub fn decide(changes: &[(String, bool)], app_running: bool) -> Decision {
    if changes.is_empty() {
        return Decision {
            applyable: true,
            steps: Vec::new(),
            rerun_reasons: Vec::new(),
        };
    }
    if !app_running {
        return Decision {
            applyable: false,
            steps: Vec::new(),
            rerun_reasons: vec!["the app is not running: build, install and launch it".to_string()],
        };
    }
    let rerun_reasons: Vec<String> = changes
        .iter()
        .filter_map(|(path, patch_supported)| rerun_reason(path, *patch_supported))
        .collect();
    if rerun_reasons.is_empty() {
        Decision {
            applyable: true,
            steps: apply_plan(changes),
            rerun_reasons,
        }
    } else {
        // A rerun is the only step: pushing or hot-swapping on top of it
        // would be misleading, exactly as in `apply_plan`.
        Decision {
            applyable: false,
            steps: apply_plan(changes),
            rerun_reasons,
        }
    }
}

/// Last path segment, accepting both `/` and `\` separators.
fn file_name(path: &str) -> &str {
    path.rsplit(['/', '\\']).next().unwrap_or(path)
}

/// Whether `path` lives in a `res/` directory.
fn in_res_dir(path: &str) -> bool {
    // Normalize separators so Windows (`res\uio`) and Gradle (`res/values`)
    // paths behave the same.
    let normalized = path.replace('\\', "/");
    normalized.starts_with("res/") || normalized.contains("/res/")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn changes(items: &[(&str, bool)]) -> Vec<(String, bool)> {
        items
            .iter()
            .map(|(path, supported)| (path.to_string(), *supported))
            .collect()
    }

    #[test]
    fn classifies_each_kind() {
        assert_eq!(
            classify("app/src/main/res/values/strings.xml", false),
            ChangeKind::Resource
        );
        assert_eq!(
            classify("app/src/main/AndroidManifest.xml", false),
            ChangeKind::Manifest
        );
        assert_eq!(
            classify("app/src/main/java/MainActivity.kt", true),
            ChangeKind::Code
        );
        assert_eq!(
            classify("app/src/main/java/MainActivity.java", true),
            ChangeKind::Code
        );
        assert_eq!(
            classify("app/src/main/java/MainActivity.kt", false),
            ChangeKind::Unsupported
        );
        assert_eq!(classify("README.md", true), ChangeKind::Unsupported);
    }

    #[test]
    fn resource_needs_xml_under_res() {
        assert_eq!(
            classify("app/src/main/res/layout/main.xml", false),
            ChangeKind::Resource
        );
        // A Windows path must classify the same as its slash form.
        assert_eq!(
            classify(r"app\src\main\res\layout\main.xml", false),
            ChangeKind::Resource
        );
        // XML outside res/ is not a resource.
        assert_eq!(
            classify("config/settings.xml", false),
            ChangeKind::Unsupported
        );
        // Non-XML under res/ is not a resource either.
        assert_eq!(
            classify("app/src/main/res/raw/sound.ogg", false),
            ChangeKind::Unsupported
        );
    }

    #[test]
    fn manifest_always_requires_rerun() {
        // patch_supported = true must not make the manifest patchable.
        let list = changes(&[("app/src/main/AndroidManifest.xml", true)]);
        assert_eq!(
            requires_rerun(&list),
            Some(
                "app/src/main/AndroidManifest.xml: manifest changes need a full rerun".to_string()
            )
        );
        assert_eq!(
            apply_plan(&list),
            vec!["Full rerun required: app/src/main/AndroidManifest.xml".to_string()]
        );
        assert!(!is_applyable(&list));
    }

    #[test]
    fn unsupported_kotlin_requires_rerun() {
        // A signature change cannot be hot-swapped, so the patcher reports false.
        let list = changes(&[("app/src/main/java/MainActivity.kt", false)]);
        assert!(requires_rerun(&list).is_some());
        assert_eq!(
            apply_plan(&list),
            vec!["Full rerun required: app/src/main/java/MainActivity.kt".to_string()]
        );
        assert!(!is_applyable(&list));
    }

    #[test]
    fn apply_plan_for_mixed_supported() {
        let list = changes(&[
            ("app/src/main/res/values/strings.xml", false),
            ("app/src/main/res/layout/main.xml", false),
            ("app/src/main/java/MainActivity.kt", true),
        ]);
        assert_eq!(
            apply_plan(&list),
            vec![
                "Push 2 resource change(s)".to_string(),
                "Hot-swap 1 code change(s)".to_string(),
            ]
        );
        assert!(is_applyable(&list));
    }

    #[test]
    fn apply_plan_rerun_is_only_step() {
        let list = changes(&[
            ("app/src/main/res/values/strings.xml", false),
            ("app/src/main/AndroidManifest.xml", false),
            ("app/src/main/java/MainActivity.kt", true),
        ]);
        assert_eq!(
            apply_plan(&list),
            vec!["Full rerun required: app/src/main/AndroidManifest.xml".to_string()]
        );
    }

    #[test]
    fn summary_counts_kinds() {
        let list = changes(&[
            ("app/src/main/res/values/strings.xml", false),
            ("app/src/main/java/MainActivity.kt", true),
            ("app/src/main/java/Helper.java", true),
        ]);
        assert_eq!(summary(&list), "3 change(s): 1 resource, 2 code");

        let list = changes(&[("app/src/main/java/MainActivity.kt", false)]);
        assert_eq!(summary(&list), "1 change(s): 1 unsupported");
    }

    #[test]
    fn empty_changes_are_applyable() {
        let list: Vec<(String, bool)> = Vec::new();
        assert_eq!(requires_rerun(&list), None);
        assert_eq!(apply_plan(&list), Vec::<String>::new());
        assert_eq!(summary(&list), "0 change(s)");
        assert!(is_applyable(&list));
        // Nothing to do is applyable even when no app is running.
        assert_eq!(
            decide(&list, false),
            Decision {
                applyable: true,
                steps: Vec::new(),
                rerun_reasons: Vec::new(),
            }
        );
    }

    #[test]
    fn decide_applies_to_a_running_app() {
        let list = changes(&[
            ("app/src/main/res/values/strings.xml", false),
            ("app/src/main/java/MainActivity.kt", true),
        ]);
        let decision = decide(&list, true);
        assert!(decision.applyable);
        assert_eq!(
            decision.steps,
            vec![
                "Push 1 resource change(s)".to_string(),
                "Hot-swap 1 code change(s)".to_string(),
            ]
        );
        assert!(decision.rerun_reasons.is_empty());
    }

    #[test]
    fn decide_explains_every_blocker() {
        let list = changes(&[
            ("app/src/main/AndroidManifest.xml", false),
            ("app/src/main/java/MainActivity.kt", false),
        ]);
        let decision = decide(&list, true);
        assert!(!decision.applyable);
        assert_eq!(
            decision.steps,
            vec!["Full rerun required: app/src/main/AndroidManifest.xml".to_string()]
        );
        assert_eq!(
            decision.rerun_reasons,
            vec![
                "app/src/main/AndroidManifest.xml: manifest changes need a full rerun".to_string(),
                "app/src/main/java/MainActivity.kt: unsupported change needs a full rerun"
                    .to_string(),
            ]
        );
    }

    #[test]
    fn decide_refuses_without_a_running_app() {
        let list = changes(&[("app/src/main/res/values/strings.xml", false)]);
        let decision = decide(&list, false);
        assert!(!decision.applyable);
        assert!(decision.steps.is_empty());
        assert_eq!(
            decision.rerun_reasons,
            vec!["the app is not running: build, install and launch it".to_string()]
        );
    }
}
