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
    let mut rest = line[index + "fun ".len()..].trim_start();
    // Skip type parameters: `fun <T> name(`.
    while rest.starts_with('<') {
        let end = rest.find('>')?;
        rest = rest[end + 1..].trim_start();
    }
    let mut name = take_name(rest);
    if name.is_empty() {
        return None;
    }
    let mut after = rest[name.len()..].trim_start();
    // An extension receiver is not part of the name: `fun RowScope.Counter(`.
    while after.starts_with('.') {
        rest = after[1..].trim_start();
        name = take_name(rest);
        if name.is_empty() {
            return None;
        }
        after = rest[name.len()..].trim_start();
    }
    // A declaration is followed by a parameter list or type parameters; anything
    // else (e.g. `fun interface`) is not a function we can preview.
    if !after.starts_with('(') && !after.starts_with('<') {
        return None;
    }
    Some(name.to_string())
}

/// Identifier prefix of `text`: Kotlin names are letters, digits and `_`.
fn take_name(text: &str) -> &str {
    let end = text
        .find(|c: char| !(c.is_alphanumeric() || c == '_'))
        .unwrap_or(text.len());
    &text[..end]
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

/// One executable step of a preview deployment.
///
/// Each variant owns the exact command line it runs: the Gradle task for the
/// build, and adb invocations for install, launch and verification.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Step {
    Build(String),
    Install(String),
    Launch(String),
    Verify(String),
}

/// The real, ordered steps that deploy one preview: build, install, launch, verify.
///
/// Unlike [`plan`], which returns display strings, this plan keeps the step kind
/// so callers can execute each command and report which one failed. `apk` is the
/// artifact produced by the build step; `activity` is the preview host activity
/// (see [`activity_name`]) and `function` is the composable to render.
pub fn executable_plan(
    module_path: &str,
    variant: &str,
    application_id: &str,
    activity: &str,
    function: &str,
    serial: &str,
    apk: &str,
) -> Vec<Step> {
    let launch = am_args(application_id, activity, function).join(" ");
    vec![
        Step::Build(assemble_task(module_path, variant)),
        Step::Install(format!("adb -s {serial} install -r {apk}")),
        Step::Launch(format!("adb -s {serial} {launch}")),
        Step::Verify(format!("adb -s {serial} shell pidof {application_id}")),
    ]
}

/// The command line for one step: a Gradle task for [`Step::Build`], an adb
/// command for the rest.
pub fn step_command(step: &Step) -> String {
    match step {
        Step::Build(command)
        | Step::Install(command)
        | Step::Launch(command)
        | Step::Verify(command) => command.clone(),
    }
}

/// Overall state of a run: `"succeeded"`, `"running"`, or `"failed at step N"`.
///
/// `results` holds `(step index, succeeded)` pairs for the steps already run;
/// `total` is the planned step count. A failure wins over progress, and step
/// numbers are reported 1-based for the user. The function returns
/// `&'static str`, so the dynamic failure text is interned by leaking it once
/// per call, the same trade-off `apilevels::version_name` makes.
pub fn outcome(results: &[(usize, bool)], total: usize) -> &'static str {
    if let Some((index, _)) = results.iter().find(|(_, succeeded)| !succeeded) {
        return Box::leak(format!("failed at step {}", index + 1).into_boxed_str());
    }
    if results.len() < total {
        return "running";
    }
    "succeeded"
}

/// Human-readable run report: one line per planned step plus the overall outcome.
///
/// Steps without a result are marked `pending`; when a step ran more than once
/// the latest result wins.
pub fn summary(plan: &[Step], results: &[(usize, bool)]) -> String {
    let mut lines: Vec<String> = plan
        .iter()
        .enumerate()
        .map(|(index, step)| {
            let status = match results
                .iter()
                .rev()
                .find(|(step_index, _)| *step_index == index)
            {
                Some((_, true)) => "ok",
                Some((_, false)) => "failed",
                None => "pending",
            };
            format!(
                "{}. {} [{}]: {}",
                index + 1,
                step_label(step),
                status,
                step_command(step)
            )
        })
        .collect();
    lines.push(format!("outcome: {}", outcome(results, plan.len())));
    lines.join("\n")
}

/// Result of executing one step of a preview deployment.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StepResult {
    /// 0-based index into the executed plan.
    pub index: usize,
    /// True when the executor reported success.
    pub succeeded: bool,
    /// Error text from the executor, empty on success.
    pub message: String,
}

/// Execute a plan in order, stopping at the first failing step.
///
/// `execute` runs one step and returns `Ok(())` or an error message; the
/// caller owns process spawning and hidden-window policy. Stopping at the
/// first failure means a failed build never installs and a failed launch never
/// verifies. The results feed [`outcome_pairs`], then [`outcome`] and
/// [`summary`] unchanged.
pub fn run_steps(
    plan: &[Step],
    mut execute: impl FnMut(&Step) -> Result<(), String>,
) -> Vec<StepResult> {
    let mut results = Vec::new();
    for (index, step) in plan.iter().enumerate() {
        match execute(step) {
            Ok(()) => results.push(StepResult {
                index,
                succeeded: true,
                message: String::new(),
            }),
            Err(message) => {
                results.push(StepResult {
                    index,
                    succeeded: false,
                    message,
                });
                break;
            }
        }
    }
    results
}

/// `(index, succeeded)` pairs for [`outcome`] and [`summary`].
pub fn outcome_pairs(results: &[StepResult]) -> Vec<(usize, bool)> {
    results
        .iter()
        .map(|result| (result.index, result.succeeded))
        .collect()
}

/// Short kind name for a step, used in the run summary.
fn step_label(step: &Step) -> &'static str {
    match step {
        Step::Build(_) => "build",
        Step::Install(_) => "install",
        Step::Launch(_) => "launch",
        Step::Verify(_) => "verify",
    }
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
        assert_eq!(
            assemble_task(":feature:ui", "debug"),
            ":feature:ui:assembleDebug"
        );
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
    fn executable_plan_is_ordered_build_install_launch_verify() {
        let plan = executable_plan(
            ":app",
            "debug",
            "com.example.app",
            ".MainActivity",
            "MainScreen",
            "emulator-5554",
            "app/build/outputs/apk/debug/app-debug.apk",
        );
        assert_eq!(plan.len(), 4);
        assert!(matches!(plan[0], Step::Build(_)));
        assert!(matches!(plan[1], Step::Install(_)));
        assert!(matches!(plan[2], Step::Launch(_)));
        assert!(matches!(plan[3], Step::Verify(_)));
        assert_eq!(
            plan.iter().map(step_command).collect::<Vec<_>>(),
            vec![
                ":app:assembleDebug".to_string(),
                "adb -s emulator-5554 install -r app/build/outputs/apk/debug/app-debug.apk"
                    .to_string(),
                "adb -s emulator-5554 shell am start -n com.example.app/.MainActivity \
                 --es composable MainScreen"
                    .to_string(),
                "adb -s emulator-5554 shell pidof com.example.app".to_string(),
            ]
        );
    }

    #[test]
    fn executable_plan_matches_the_display_plan_commands() {
        let run = plan(
            ":app",
            "debug",
            "com.example.app",
            ".MainActivity",
            "MainScreen",
            "emulator-5554",
        );
        let steps = executable_plan(
            ":app",
            "debug",
            "com.example.app",
            ".MainActivity",
            "MainScreen",
            "emulator-5554",
            "app/build/outputs/apk/debug/app-debug.apk",
        );
        assert_eq!(step_command(&steps[0]), run.steps[0]);
        assert!(run.steps[1].starts_with(&step_command(&steps[1])));
        assert!(run.steps[2].ends_with("--es composable MainScreen"));
        assert_eq!(
            step_command(&steps[2]),
            format!("adb -s emulator-5554 {}", run.steps[2])
        );
    }

    #[test]
    fn step_command_reads_every_step_variant() {
        assert_eq!(
            step_command(&Step::Build(":app:assembleDebug".into())),
            ":app:assembleDebug"
        );
        assert_eq!(
            step_command(&Step::Install("adb install -r app.apk".into())),
            "adb install -r app.apk"
        );
        assert_eq!(
            step_command(&Step::Launch("adb shell am start".into())),
            "adb shell am start"
        );
        assert_eq!(
            step_command(&Step::Verify("adb shell pidof app".into())),
            "adb shell pidof app"
        );
    }

    #[test]
    fn outcome_is_running_until_every_step_has_a_result() {
        assert_eq!(outcome(&[], 4), "running");
        assert_eq!(outcome(&[(0, true)], 4), "running");
        assert_eq!(outcome(&[(0, true), (1, true)], 4), "running");
    }

    #[test]
    fn outcome_succeeds_when_all_steps_pass() {
        assert_eq!(
            outcome(&[(0, true), (1, true), (2, true), (3, true)], 4),
            "succeeded"
        );
    }

    #[test]
    fn outcome_reports_failure_at_one_based_step() {
        assert_eq!(outcome(&[(0, true), (1, false)], 4), "failed at step 2");
        assert_eq!(
            outcome(&[(0, true), (1, true), (2, true), (3, false)], 4),
            "failed at step 4"
        );
        // A failure is terminal even when later steps have no result yet.
        assert_eq!(outcome(&[(0, false)], 4), "failed at step 1");
    }

    #[test]
    fn summary_lists_each_step_with_status_and_outcome() {
        let plan = executable_plan(
            ":app",
            "debug",
            "com.example.app",
            ".MainActivity",
            "MainScreen",
            "serial-1",
            "app-debug.apk",
        );
        let text = summary(&plan, &[(0, true), (1, true), (2, false)]);
        assert!(text.contains("1. build [ok]: :app:assembleDebug"), "{text}");
        assert!(
            text.contains("2. install [ok]: adb -s serial-1 install -r app-debug.apk"),
            "{text}"
        );
        assert!(text.contains("3. launch [failed]:"), "{text}");
        assert!(text.contains("4. verify [pending]:"), "{text}");
        assert!(text.ends_with("outcome: failed at step 3"), "{text}");
    }

    #[test]
    fn summary_marks_every_step_pending_before_the_run_starts() {
        let plan = executable_plan(
            ":app",
            "debug",
            "com.example.app",
            ".MainActivity",
            "MainScreen",
            "serial-1",
            "app-debug.apk",
        );
        let text = summary(&plan, &[]);
        assert_eq!(text.matches("[pending]").count(), 4, "{text}");
        assert!(text.ends_with("outcome: running"), "{text}");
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

    #[test]
    fn function_from_line_reads_extension_and_generic_declarations() {
        assert_eq!(
            function_from_line("fun RowScope.Counter("),
            Some("Counter".to_string())
        );
        assert_eq!(
            function_from_line("fun <T> previewList(items: List<T>) {"),
            Some("previewList".to_string())
        );
        // A receiver without a function name is not a declaration.
        assert_eq!(function_from_line("fun RowScope."), None);
    }

    #[test]
    fn run_steps_executes_in_order_and_stops_at_failure() {
        let plan = executable_plan(
            ":app",
            "debug",
            "com.example.app",
            ".MainActivity",
            "MainScreen",
            "serial-1",
            "app-debug.apk",
        );
        let mut ran = Vec::new();
        let results = run_steps(&plan, |step| {
            ran.push(step_command(step));
            if matches!(step, Step::Launch(_)) {
                Err("Activity not found".to_string())
            } else {
                Ok(())
            }
        });

        // Build and install ran; launch failed; verify never ran.
        assert_eq!(ran.len(), 3);
        assert_eq!(results.len(), 3);
        assert!(results[0].succeeded && results[1].succeeded);
        assert!(!results[2].succeeded);
        assert_eq!(results[2].message, "Activity not found");
        let pairs = outcome_pairs(&results);
        assert_eq!(pairs, vec![(0, true), (1, true), (2, false)]);
        assert_eq!(outcome(&pairs, plan.len()), "failed at step 3");
    }

    #[test]
    fn run_steps_success_feeds_the_outcome() {
        assert!(run_steps(&[], |_| Ok(())).is_empty());
        let plan = vec![
            Step::Build(":app:assembleDebug".to_string()),
            Step::Install("adb install -r a.apk".to_string()),
        ];
        let results = run_steps(&plan, |_| Ok(()));
        assert!(results.iter().all(|result| result.succeeded));
        assert_eq!(outcome(&outcome_pairs(&results), plan.len()), "succeeded");
    }
}
