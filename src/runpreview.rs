//! Run a Compose preview on a device, independently of the app entry point.
//!
//! Normally a preview only renders inside the IDE. Deploying it needs the same
//! pieces the studio uses: build the module, install the APK, then start the
//! activity with an extra naming the composable function so the activity can
//! render exactly that preview. This module assembles those steps; it does not
//! execute them.

/// One planned preview deployment: the Gradle task and the ordered shell steps.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PreviewRun {
    pub task: String,
    pub steps: Vec<String>,
}

/// The Gradle task that builds the module, e.g. `:app:assembleDebug`.
///
/// The module path already starts with `:`, so it is used verbatim; only the
/// variant is capitalized because Gradle task names are camel-cased.
pub fn assemble_task(module_path: &str, variant: &str) -> String {
    format!("{module_path}:assemble{}", capitalize(variant))
}

/// Arguments for `adb shell am start` that launch the activity for one composable.
///
/// The function name travels as a string extra named `composable`; the host
/// activity reads it to choose which preview to inflate.
pub fn am_args(application_id: &str, activity: &str, function: &str) -> Vec<String> {
    vec![
        "shell".to_string(),
        "am".to_string(),
        "start".to_string(),
        "-n".to_string(),
        format!("{application_id}/{activity}"),
        "--es".to_string(),
        "composable".to_string(),
        function.to_string(),
    ]
}

/// Build the full run plan: assemble, install on the chosen device, then start.
///
/// The APK is a placeholder path derived from the module and variant; the real
/// file only exists after the assemble step runs, which is why the plan is
/// produced up front and executed in order.
pub fn plan(
    module_path: &str,
    variant: &str,
    application_id: &str,
    activity: &str,
    function: &str,
    serial: &str,
) -> PreviewRun {
    let task = assemble_task(module_path, variant);
    let apk = apk_path(module_path, variant);
    let steps = vec![
        task.clone(),
        format!("adb -s {serial} install -r {apk}"),
        am_args(application_id, activity, function).join(" "),
    ];
    PreviewRun { task, steps }
}

/// Extract the composable function name from a Kotlin source line.
///
/// Handles both `fun MainScreen(` and annotation lines like
/// `@Preview ... fun Foo(`, because previews are often declared on one line.
/// Returns `None` when the line does not declare a function, so callers can
/// skip comments and prose that merely mention `fun`.
pub fn function_from_line(line: &str) -> Option<String> {
    let index = line.find("fun ")?;
    let rest = line[index + "fun ".len()..].trim_start();
    let name: String = rest
        .chars()
        .take_while(|c| c.is_alphanumeric() || *c == '_')
        .collect();
    if name.is_empty() {
        return None;
    }
    // A declaration is followed by a parameter list or type parameters; anything
    // else (e.g. `fun interface`) is not a function we can preview.
    let after = rest[name.len()..].trim_start();
    if !after.starts_with('(') && !after.starts_with('<') {
        return None;
    }
    Some(name)
}

/// The activity that hosts previews in the app: `<application_id>.MainActivity`.
pub fn activity_name(application_id: &str) -> String {
    format!("{application_id}.MainActivity")
}

/// Check that a run is executable: enough steps, and the first one builds.
pub fn validate(run: &PreviewRun) -> Result<(), String> {
    if run.steps.len() < 2 {
        return Err(format!(
            "preview run needs at least 2 steps, got {}",
            run.steps.len()
        ));
    }
    let first = &run.steps[0];
    if !first.contains("assemble") {
        return Err(format!("first step must assemble the APK, got `{first}`"));
    }
    Ok(())
}

/// The expected APK location for a module and variant.
///
/// The module name is the last path segment, matching Gradle's convention that
/// the artifact is named after the module directory.
fn apk_path(module_path: &str, variant: &str) -> String {
    let module = module_path
        .rsplit(':')
        .find(|segment| !segment.is_empty())
        .unwrap_or(module_path);
    format!("{module}/build/outputs/apk/{variant}/{module}-{variant}.apk")
}

/// Uppercase the first character, leaving the rest untouched.
fn capitalize(value: &str) -> String {
    let mut chars = value.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
        None => String::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn assemble_task_capitalizes_variant() {
        assert_eq!(assemble_task(":app", "debug"), ":app:assembleDebug");
        assert_eq!(assemble_task(":app", "release"), ":app:assembleRelease");
        assert_eq!(assemble_task(":feature:ui", "debug"), ":feature:ui:assembleDebug");
        // An already-capitalized variant is not double-capitalized.
        assert_eq!(assemble_task(":app", "Debug"), ":app:assembleDebug");
    }

    #[test]
    fn am_args_start_the_activity_with_the_composable_extra() {
        assert_eq!(
            am_args("com.example.app", ".MainActivity", "MainScreen"),
            vec![
                "shell",
                "am",
                "start",
                "-n",
                "com.example.app/.MainActivity",
                "--es",
                "composable",
                "MainScreen",
            ]
        );
    }

    #[test]
    fn plan_steps_are_ordered_build_install_start() {
        let run = plan(
            ":app",
            "debug",
            "com.example.app",
            ".MainActivity",
            "MainScreen",
            "emulator-5554",
        );
        assert_eq!(run.task, ":app:assembleDebug");
        assert_eq!(run.steps.len(), 3);
        assert_eq!(run.steps[0], ":app:assembleDebug");
        assert!(run.steps[1].starts_with("adb -s emulator-5554 install -r "));
        assert!(run.steps[2].contains("am start"));
        assert!(run.steps[2].ends_with("--es composable MainScreen"));
        assert_eq!(validate(&run), Ok(()));
    }

    #[test]
    fn plan_uses_module_name_in_apk_path() {
        let run = plan(
            ":feature:ui",
            "debug",
            "com.example.app",
            ".MainActivity",
            "Foo",
            "serial-1",
        );
        assert_eq!(
            run.steps[1],
            "adb -s serial-1 install -r ui/build/outputs/apk/debug/ui-debug.apk"
        );
    }

    #[test]
    fn function_from_line_reads_plain_declaration() {
        assert_eq!(
            function_from_line("fun MainScreen("),
            Some("MainScreen".to_string())
        );
        assert_eq!(
            function_from_line("fun MainScreen() {"),
            Some("MainScreen".to_string())
        );
        assert_eq!(
            function_from_line("private fun previewCard("),
            Some("previewCard".to_string())
        );
    }

    #[test]
    fn function_from_line_reads_annotation_line() {
        assert_eq!(
            function_from_line("@Preview(showBackground = true) fun Foo("),
            Some("Foo".to_string())
        );
    }

    #[test]
    fn function_from_line_rejects_non_functions() {
        assert_eq!(function_from_line("// no function here"), None);
        assert_eq!(function_from_line("fun interface Clickable"), None);
        assert_eq!(function_from_line("fun ("), None);
        assert_eq!(function_from_line(""), None);
    }

    #[test]
    fn activity_name_appends_main_activity() {
        assert_eq!(
            activity_name("com.example.app"),
            "com.example.app.MainActivity"
        );
    }

    #[test]
    fn validate_accepts_a_complete_run() {
        let run = plan(
            ":app",
            "debug",
            "com.example.app",
            ".MainActivity",
            "MainScreen",
            "emulator-5554",
        );
        assert_eq!(validate(&run), Ok(()));
    }

    #[test]
    fn validate_rejects_empty_run() {
        let empty = PreviewRun {
            task: String::new(),
            steps: Vec::new(),
        };
        assert!(validate(&empty).is_err());
    }

    #[test]
    fn validate_rejects_single_step_or_missing_assemble() {
        let one_step = PreviewRun {
            task: String::from(":app:assembleDebug"),
            steps: vec![String::from(":app:assembleDebug")],
        };
        assert!(validate(&one_step).is_err());

        let no_assemble = PreviewRun {
            task: String::from(":app:assembleDebug"),
            steps: vec![
                String::from("adb install -r app.apk"),
                String::from("shell am start"),
            ],
        };
        assert!(validate(&no_assemble).is_err());
    }
}
