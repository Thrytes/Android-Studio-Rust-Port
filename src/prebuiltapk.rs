//! Debug a prebuilt APK by attaching its source and symbol mapping.
//!
//! A prebuilt APK was not produced by this checkout, so the IDE has no module
//! model to fall back on: the APK path, whether it is debuggable, and where its
//! sources live all have to be supplied explicitly. This module parses that
//! metadata, accumulates source roots, and turns it into the ordered attach
//! plan that ends with a mapped source line.

/// A packaged app plus the source roots used to map its frames.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Prebuilt {
    /// Path to the APK.
    pub apk: String,
    /// Whether the packaged manifest sets `android:debuggable="true"`.
    pub debuggable: bool,
    /// Directories that contain the original sources, in attach order.
    pub source_roots: Vec<String>,
}

/// Keys understood by [`parse_metadata`].
fn known_key(key: &str) -> bool {
    matches!(
        key,
        "apk"
            | "path"
            | "file"
            | "debuggable"
            | "debug"
            | "source"
            | "sources"
            | "src"
            | "sourceroot"
            | "source_root"
            | "source-root"
            | "sourceroots"
            | "source_roots"
    )
}

/// Parse an APK metadata file.
///
/// One `key = value` or `key: value` per line; `#` starts a comment. Unknown
/// keys are ignored so the same file can carry notes for other tools. Source
/// keys may repeat, and a value may list several roots separated by `;` or `,`.
pub fn parse_metadata(text: &str) -> Prebuilt {
    let mut prebuilt = Prebuilt {
        apk: String::new(),
        debuggable: false,
        source_roots: Vec::new(),
    };

    for raw in text.lines() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let Some((key, value)) = split_key_value(line) else {
            continue;
        };
        let key = key.trim().to_ascii_lowercase();
        let value = value.trim().trim_matches('"');
        if value.is_empty() {
            continue;
        }
        match key.as_str() {
            "apk" | "path" | "file" => prebuilt.apk = value.to_string(),
            "debuggable" | "debug" => prebuilt.debuggable = parse_bool(value),
            "source" | "sources" | "src" | "sourceroot" | "source_root" | "source-root"
            | "sourceroots" | "source_roots" => {
                for root in value.split([';', ',']) {
                    let root = root.trim();
                    if !root.is_empty()
                        && !prebuilt
                            .source_roots
                            .iter()
                            .any(|existing| normalize(existing) == normalize(root))
                    {
                        prebuilt.source_roots.push(root.to_string());
                    }
                }
            }
            _ => {}
        }
    }

    prebuilt
}

/// Split at `=`, or at `:` only when the left side is a known key.
///
/// The restriction matters on Windows: `apk=C:\build\app.apk` must not be
/// split at the drive-letter colon.
fn split_key_value(line: &str) -> Option<(&str, &str)> {
    if let Some(pair) = line.split_once('=') {
        return Some(pair);
    }
    let (key, value) = line.split_once(':')?;
    if known_key(key.trim().to_ascii_lowercase().as_str()) {
        Some((key, value))
    } else {
        None
    }
}

fn parse_bool(value: &str) -> bool {
    matches!(
        value.trim().to_ascii_lowercase().as_str(),
        "true" | "yes" | "1" | "on"
    )
}

/// Attach one source root, ignoring empty and already attached paths.
///
/// Comparison normalizes separators and trailing slashes: `src\main\java` and
/// `src/main/java/` are the same root on disk, and attaching both would make
/// the debugger search the same directory twice.
pub fn attach_sources(prebuilt: &Prebuilt, source: &str) -> Prebuilt {
    let mut next = prebuilt.clone();
    let source = source.trim();
    if !source.is_empty()
        && !next
            .source_roots
            .iter()
            .any(|existing| normalize(existing) == normalize(source))
    {
        next.source_roots.push(source.to_string());
    }
    next
}

fn normalize(path: &str) -> String {
    path.trim()
        .replace('\\', "/")
        .trim_end_matches('/')
        .to_string()
}

/// Ordered steps for attaching to the prebuilt APK.
///
/// Package, activity and PID are not known before the APK is inspected, so
/// they stay as placeholders; the plan is a checklist, not a script.
pub fn debug_plan(prebuilt: &Prebuilt) -> Vec<String> {
    let apk = prebuilt.apk.trim();
    if apk.is_empty() {
        return vec!["No APK selected: attach a prebuilt APK first".to_string()];
    }
    if !prebuilt.debuggable {
        return vec![format!(
            "Refusing to attach: {apk} is not debuggable (android:debuggable must be true)"
        )];
    }

    let mut plan = vec![
        format!("aapt dump badging {apk}  # resolve <package> and <activity>"),
        format!("adb install -r {apk}"),
        "adb shell am set-debug-app -w --persistent <package>".to_string(),
        "adb shell am start -D <package>/<activity>".to_string(),
        "adb jdwp  # pick the <pid> of <package>".to_string(),
        "adb forward tcp:8700 jdwp:<pid>".to_string(),
    ];
    if prebuilt.source_roots.is_empty() {
        plan.push(
            "Attach the debugger with the APK's symbol mapping (no source root attached)"
                .to_string(),
        );
    } else {
        plan.push(format!(
            "Attach the debugger and map frames with source roots: {}",
            prebuilt.source_roots.join(", ")
        ));
    }
    plan
}

/// Everything that blocks attaching this prebuilt app, empty when ready.
///
/// The checks mirror [`debug_plan`]'s refusals plus the source mapping the
/// debugger needs to stop at a meaningful line.
pub fn problems(prebuilt: &Prebuilt) -> Vec<String> {
    let mut problems = Vec::new();
    if prebuilt.apk.trim().is_empty() {
        problems.push("APK path is empty".to_string());
    }
    if !prebuilt.debuggable {
        problems.push("the APK is not debuggable (android:debuggable must be true)".to_string());
    }
    if prebuilt.source_roots.is_empty() {
        problems.push("no source roots attached: frames cannot be mapped".to_string());
    }
    problems
}

/// True when [`problems`] is empty.
pub fn ready(prebuilt: &Prebuilt) -> bool {
    problems(prebuilt).is_empty()
}

/// One-line description for the attach dialog.
pub fn summary(prebuilt: &Prebuilt) -> String {
    let apk = if prebuilt.apk.is_empty() {
        "<no APK>"
    } else {
        prebuilt.apk.as_str()
    };
    let debuggable = if prebuilt.debuggable {
        "debuggable"
    } else {
        "not debuggable"
    };
    let sources = match prebuilt.source_roots.as_slice() {
        [] => "no source roots".to_string(),
        [only] => format!("1 source root ({only})"),
        roots => format!("{} source roots", roots.len()),
    };
    format!("{apk}: {debuggable}, {sources}")
}

#[cfg(test)]
mod tests {
    use super::*;

    const METADATA: &str = "\
# prebuilt app
apk = libs/app-release.apk
debuggable: true
source = src/main/java
source: src/main/kotlin
source = src\\main\\java
note = ignored";

    #[test]
    fn parses_apk_debuggable_and_sources() {
        let prebuilt = parse_metadata(METADATA);
        assert_eq!(prebuilt.apk, "libs/app-release.apk");
        assert!(prebuilt.debuggable);
        // The Windows-style duplicate of the first root is dropped after
        // separator normalization.
        assert_eq!(
            prebuilt.source_roots,
            vec!["src/main/java".to_string(), "src/main/kotlin".to_string()]
        );
    }

    #[test]
    fn quoted_values_and_booleans() {
        let prebuilt = parse_metadata("apk: \"out/app.apk\"\ndebuggable: no\n");
        assert_eq!(prebuilt.apk, "out/app.apk");
        assert!(!prebuilt.debuggable);
        assert!(parse_bool("YES"));
        assert!(!parse_bool("false"));
    }

    #[test]
    fn windows_drive_letter_is_not_a_separator() {
        let prebuilt = parse_metadata("apk=C:\\build\\app.apk\n");
        assert_eq!(prebuilt.apk, "C:\\build\\app.apk");
    }

    #[test]
    fn attach_sources_adds_once() {
        let prebuilt = parse_metadata("apk = app.apk\n");
        let with = attach_sources(&prebuilt, "src/main/java/");
        assert_eq!(with.source_roots, vec!["src/main/java/".to_string()]);
        let again = attach_sources(&with, "src\\main\\java");
        assert_eq!(again.source_roots.len(), 1);
        let empty = attach_sources(&with, "  ");
        assert_eq!(empty, with);
    }

    #[test]
    fn debug_plan_refuses_a_non_debuggable_apk() {
        let prebuilt = parse_metadata("apk = app.apk\ndebuggable = false\n");
        let plan = debug_plan(&prebuilt);
        assert_eq!(plan.len(), 1);
        assert!(plan[0].contains("not debuggable"));
    }

    #[test]
    fn debug_plan_requires_an_apk() {
        let plan = debug_plan(&parse_metadata("debuggable = true\n"));
        assert_eq!(plan, vec!["No APK selected: attach a prebuilt APK first"]);
    }

    #[test]
    fn debug_plan_installs_and_maps_sources() {
        let prebuilt = parse_metadata(METADATA);
        let plan = debug_plan(&prebuilt);
        assert!(plan[1].starts_with("adb install -r libs/app-release.apk"));
        assert!(plan.iter().any(|step| step.contains("jdwp:<pid>")));
        assert!(plan
            .last()
            .unwrap()
            .contains("src/main/java, src/main/kotlin"));
    }

    #[test]
    fn debug_plan_without_sources_says_so() {
        let prebuilt = parse_metadata("apk = app.apk\ndebuggable = true\n");
        assert!(debug_plan(&prebuilt)
            .last()
            .unwrap()
            .contains("no source root attached"));
    }

    #[test]
    fn summary_reports_the_three_facts() {
        let prebuilt = parse_metadata(METADATA);
        assert_eq!(
            summary(&prebuilt),
            "libs/app-release.apk: debuggable, 2 source roots"
        );
        assert_eq!(
            summary(&parse_metadata("")),
            "<no APK>: not debuggable, no source roots"
        );
        assert_eq!(
            summary(&parse_metadata("apk=a.apk\nsource=s\n")),
            "a.apk: not debuggable, 1 source root (s)"
        );
    }

    #[test]
    fn problems_lists_each_missing_prerequisite() {
        let empty = parse_metadata("");
        assert_eq!(
            problems(&empty),
            vec![
                "APK path is empty".to_string(),
                "the APK is not debuggable (android:debuggable must be true)".to_string(),
                "no source roots attached: frames cannot be mapped".to_string(),
            ]
        );
        assert!(!ready(&empty));

        let ready_app = parse_metadata(METADATA);
        assert!(problems(&ready_app).is_empty());
        assert!(ready(&ready_app));

        let no_sources = parse_metadata("apk = app.apk\ndebuggable = true\n");
        assert_eq!(
            problems(&no_sources),
            vec!["no source roots attached: frames cannot be mapped".to_string()]
        );
    }
}
