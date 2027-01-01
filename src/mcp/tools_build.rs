//! Gradle, build, test and background job MCP tools.

use serde_json::{json, Value};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::AtomicBool;
use std::sync::Arc;
use std::time::{Duration, Instant};

use super::jobs::{self, Job, JobStatus};
use super::state::*;

pub fn dispatch(
    state: &mut McpState,
    name: &str,
    args: &Value,
    cancel: &AtomicBool,
) -> Option<ToolOut> {
    let result = match name {
        "gradle_list_tasks" => gradle_list_tasks(state, args, cancel),
        "gradle_get_model" => gradle_get_model(state, args),
        "gradle_sync" => gradle_sync(state, args),
        "gradle_run_task" => gradle_run_task(state, args),
        "build_project" => build_project(state, args),
        "clean_project" => clean_project(state, args),
        "run_tests" => run_tests(state, args),
        "get_test_results" => get_test_results(state, args),
        "get_build_diagnostics" => get_build_diagnostics(state, args),
        "job_get_status" => job_get_status(state, args),
        "job_get_output" => job_get_output(state, args),
        "job_cancel" => job_cancel(state, args),
        "job_list" => job_list(state, args),
        _ => return None,
    };
    Some(result)
}

fn wrapper_command(root: &Path, args: &[String]) -> Result<(Command, String), ToolErr> {
    let has_bat = root.join("gradlew.bat").is_file();
    let has_sh = root.join("gradlew").is_file();
    if !has_bat && !has_sh {
        return Err((
            -32603,
            format!(
                "no Gradle wrapper found at {} - a project directory must contain gradlew.bat",
                root.join("gradlew.bat").display()
            ),
        ));
    }
    #[cfg(windows)]
    let command = {
        let mut command = Command::new("cmd.exe");
        command.arg("/C").arg(".\\gradlew.bat").args(args);
        command
    };
    #[cfg(not(windows))]
    let command = {
        let mut command = Command::new("./gradlew");
        command.args(args);
        command
    };
    let shown = format!("gradlew.bat {}", args.join(" "));
    Ok((command, shown))
}

fn validate_task_arg(task: &str) -> Result<(), ToolErr> {
    if task.is_empty()
        || task.starts_with('-')
        || !task
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, ':' | '_' | '-' | '.'))
    {
        return Err((
            -32602,
            format!(
                "invalid Gradle task `{task}`; use a task name such as :app:assembleDebug"
            ),
        ));
    }
    Ok(())
}

fn validate_extra_arg(arg: &str) -> Result<(), ToolErr> {
    if arg.is_empty()
        || !arg.chars().all(|c| {
            c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | ':' | '.' | '=' | '/' | '\\' | '+' | ',')
        })
    {
        return Err((
            -32602,
            format!("invalid extra Gradle argument `{arg}`; use simple option/value tokens"),
        ));
    }
    Ok(())
}

fn parse_extra_args(args: &Value) -> Result<Vec<String>, ToolErr> {
    let Some(value) = args.get("extra_args").or_else(|| args.get("args")) else {
        return Ok(Vec::new());
    };
    if value.is_null() {
        return Ok(Vec::new());
    }
    let items = value
        .as_array()
        .ok_or((-32602, "extra_args must be an array of strings".to_string()))?;
    let mut out = Vec::with_capacity(items.len());
    for item in items {
        let text = item
            .as_str()
            .ok_or((-32602, "extra_args entries must be strings".to_string()))?;
        validate_extra_arg(text)?;
        out.push(text.to_string());
    }
    Ok(out)
}

fn job_start_outcome(job: &Arc<Job>, extra: Value) -> Outcome {
    let mut structured = job.status_value();
    if let (Some(object), Some(extra)) = (structured.as_object_mut(), extra.as_object()) {
        for (key, value) in extra {
            object.insert(key.clone(), value.clone());
        }
    }
    Outcome::ok(
        format!("started job {} ({})\n", job.id, job.command),
        structured,
    )
}

fn wait_for_job(job: &Arc<Job>, limit: Duration) {
    let deadline = Instant::now() + limit;
    loop {
        if job.status_value()["done"].as_bool() == Some(true) || Instant::now() >= deadline {
            return;
        }
        std::thread::sleep(Duration::from_millis(25));
    }
}

fn start_gradle_job(
    state: &mut McpState,
    index: usize,
    root: &Path,
    kind: &str,
    label: &str,
    task: &str,
    extra_args: Vec<String>,
    offline: bool,
    rerun: bool,
    timeout: Duration,
) -> Result<Arc<Job>, ToolErr> {
    let mut gradle_args = crate::build::gradle_args(task, offline, rerun);
    gradle_args.extend(extra_args);
    let (command, shown) = wrapper_command(root, &gradle_args)?;
    let workspace = state.workspaces[index].id.clone();
    jobs::spawn_process_job(
        &mut state.jobs,
        kind,
        label,
        Some(root.to_path_buf()),
        Some(workspace),
        command,
        root,
        shown,
        Some(timeout),
    )
}

// -------------------------------------------------------- task listing

fn gradle_list_tasks(state: &mut McpState, args: &Value, cancel: &AtomicBool) -> ToolOut {
    let (index, root) = state.root_for_args(args)?;
    let query = arg_str(args, "query").unwrap_or_default();
    let max = opt_u64(args, "max", 500)?.min(5000) as usize;
    let offline = opt_bool(args, "offline", false)?;
    let timeout = mcp_timeout(args, 120)?;
    let _ = index;
    let mut gradle_args = vec!["--console=plain".to_string()];
    if offline {
        gradle_args.push("--offline".to_string());
    }
    gradle_args.push("--all".to_string());
    gradle_args.push("tasks".to_string());
    let (mut command, shown) = wrapper_command(&root, &gradle_args)?;
    let captured =
        run_captured(&mut command, &root, timeout, Some(cancel)).map_err(|message| (-32603, message))?;
    if captured.timed_out || captured.cancelled || captured.code != Some(0) {
        let described = captured.describe(timeout);
        let detail = if !captured.stderr.is_empty() {
            &captured.stderr
        } else {
            &captured.stdout
        };
        return Err((
            -32603,
            format!("gradle tasks failed ({described})\n{detail}"),
        ));
    }
    let combined = format!("{}\n{}", captured.stdout, captured.stderr);
    let tasks = crate::gradletasks::parse_tasks(&combined);
    let matched = crate::gradletasks::matching(&tasks, &query);
    let total = matched.len();
    let shown_tasks: Vec<Value> = matched
        .iter()
        .take(max)
        .map(|task| {
            json!({
                "name": task.name,
                "description": task.description,
                "group": task.group,
            })
        })
        .collect();
    let mut text = String::new();
    for task in &shown_tasks {
        text.push_str(&format!(
            "{} - {}\n",
            task["name"].as_str().unwrap_or_default(),
            task["description"].as_str().unwrap_or_default()
        ));
    }
    if total == 0 {
        text.push_str(&format!("no Gradle tasks matching {query}\n"));
    } else if total > max {
        text.push_str(&format!("... {} more\n", total - max));
    }
    text.push_str(&format!("{total} task(s) from {shown}\n"));
    Ok(Outcome::ok(
        text,
        json!({
            "workspace": state.workspaces[index].id,
            "command": shown,
            "query": query,
            "tasks": shown_tasks,
            "total": total,
            "count": shown_tasks.len(),
            "truncated": total > max,
        }),
    ))
}

// ------------------------------------------------------------- model/sync

fn gradle_get_model(state: &mut McpState, args: &Value) -> ToolOut {
    let (index, root) = state.root_for_args(args)?;
    let refresh = opt_bool(args, "refresh", false)?;
    let (model, structured) = if refresh {
        let report = crate::sync::sync_project_report(&root)
            .map_err(|message| (-32603, format!("gradle sync failed: {message}")))?;
        let structured = sync_report_json(&root, &report);
        let model = report.model.clone();
        if let Some(workspace) = state.workspaces.get_mut(index) {
            if let Ok(mut slot) = workspace.sync.lock() {
                *slot = Some(report);
            }
            workspace.sync_ms = Some(now_ms());
        }
        (model, structured)
    } else {
        let workspace = &state.workspaces[index];
        let report = workspace
            .sync
            .lock()
            .ok()
            .and_then(|slot| slot.clone())
            .ok_or((
                -32603,
                format!(
                    "workspace {} has no synced Gradle model; call gradle_sync first",
                    workspace.id
                ),
            ))?;
        (report.model.clone(), sync_report_json(&root, &report))
    };
    let text = super::tools_workspace::model_summary(&root, &model);
    Ok(Outcome::ok(text, structured))
}

fn gradle_sync(state: &mut McpState, args: &Value) -> ToolOut {
    let (index, root) = state.root_for_args(args)?;
    let wait = opt_bool(args, "wait", false)?;
    let slot = state.workspaces[index].sync.clone();
    let workspace_id = state.workspaces[index].id.clone();
    let job_root = root.clone();
    let timeout = mcp_timeout(args, 240)?;
    let command = "gradlew sync (sync_project_report)".to_string();
    let job = jobs::spawn_thread_job(
        &mut state.jobs,
        "gradle_sync",
        "Gradle sync",
        Some(root.clone()),
        Some(workspace_id),
        command,
        move |job| {
            if job.is_cancelled() {
                job.finish(
                    JobStatus::Cancelled,
                    None,
                    Some("cancelled before Gradle sync started".to_string()),
                );
                return;
            }
            let started = Instant::now();
            match crate::sync::sync_project_report(&job_root) {
                Ok(report) => {
                    if job.is_cancelled() {
                        job.finish(
                            JobStatus::Cancelled,
                            None,
                            Some("cancelled while Gradle sync was running".to_string()),
                        );
                        return;
                    }
                    job.append_line(format!(
                        "sync completed in {} ms: gradle {}, {} variant(s), {} library module(s)",
                        started.elapsed().as_millis(),
                        report.model.gradle,
                        report.model.variants.len(),
                        report.model.library_modules.len()
                    ));
                    for variant in &report.model.variants {
                        job.append_line(format!(
                            "  {} -> {} [{}]",
                            variant.label(),
                            variant.application_id,
                            variant.task()
                        ));
                    }
                    let result = sync_report_json(&job_root, &report);
                    if let Ok(mut guard) = slot.lock() {
                        *guard = Some(report);
                    }
                    job.set_result(result);
                    job.finish(JobStatus::Succeeded, Some(0), None);
                }
                Err(message) => {
                    job.append_line(format!("sync failed: {message}"));
                    job.finish(JobStatus::Failed, None, Some(message));
                }
            }
        },
    );
    if wait {
        wait_for_job(&job, timeout);
        populate_job_result(&job);
        let status = job.status_value();
        let mut text = job.status_text();
        text.push('\n');
        if let Some(result) = status.get("result") {
            if let Some(variants) = result.get("variants").and_then(Value::as_array) {
                text.push_str(&format!(
                    "model: gradle {}, {} variant(s)\n",
                    result
                        .get("gradle")
                        .and_then(Value::as_str)
                        .unwrap_or("unknown"),
                    variants.len()
                ));
            }
        }
        return Ok(Outcome {
            text,
            structured: status,
            is_error: job.status_value()["status"].as_str() != Some("succeeded"),
        });
    }
    Ok(job_start_outcome(&job, json!({"tool": "gradle_sync"})))
}

// ------------------------------------------------------- running tasks

fn task_timeout(args: &Value, default: u64) -> Result<Duration, ToolErr> {
    let secs = mcp_timeout_secs(args, default, 7200)?;
    Ok(Duration::from_secs(secs))
}

fn gradle_run_task(state: &mut McpState, args: &Value) -> ToolOut {
    let (index, root) = state.root_for_args(args)?;
    let task = req_str(args, "task")?;
    validate_task_arg(&task)?;
    let extra_args = parse_extra_args(args)?;
    let offline = opt_bool(args, "offline", false)?;
    let rerun = opt_bool(args, "rerun", false)?;
    let timeout = task_timeout(args, 1800)?;
    let job = start_gradle_job(
        state,
        index,
        &root,
        "gradle",
        &format!("Gradle task {task}"),
        &task,
        extra_args,
        offline,
        rerun,
        timeout,
    )?;
    Ok(job_start_outcome(
        &job,
        json!({"tool": "gradle_run_task", "task": task}),
    ))
}

pub(super) fn pick_variant(
    model: &crate::sync::ProjectModel,
    module: Option<&str>,
    variant: Option<&str>,
) -> Result<crate::sync::Variant, ToolErr> {
    let module_matches = |candidate: &crate::sync::Variant| match module {
        None => true,
        Some(module) => {
            let wanted = module.trim().trim_start_matches(':');
            candidate.module_path.trim_start_matches(':') == wanted
                || candidate.module_name == module
                || candidate.module_name == wanted
        }
    };
    let available = || {
        model
            .variants
            .iter()
            .map(|variant| variant.label())
            .collect::<Vec<_>>()
            .join(", ")
    };
    match variant {
        Some(name) => model
            .variants
            .iter()
            .filter(|candidate| module_matches(candidate))
            .find(|candidate| {
                candidate.name.eq_ignore_ascii_case(name)
                    || candidate
                        .label()
                        .eq_ignore_ascii_case(name)
                    || format!("{}{}", candidate.module_path, candidate.name)
                        .eq_ignore_ascii_case(name)
                    || candidate
                        .task()
                        .eq_ignore_ascii_case(&format!(":{}", name.trim_start_matches(':')))
            })
            .cloned()
            .ok_or((
                -32602,
                format!(
                    "no variant `{name}` in the synced Gradle model (available: {})",
                    available()
                ),
            )),
        None => model
            .variants
            .iter()
            .find(|candidate| module_matches(candidate))
            .cloned()
            .ok_or((
                -32602,
                format!(
                    "no variant found for module `{}` in the synced Gradle model (available: {})",
                    module.unwrap_or("(any)"),
                    available()
                ),
            )),
    }
}

fn build_project(state: &mut McpState, args: &Value) -> ToolOut {
    let (index, root) = state.root_for_args(args)?;
    let offline = opt_bool(args, "offline", false)?;
    let rerun = opt_bool(args, "rerun", false)?;
    let extra_args = parse_extra_args(args)?;
    let timeout = task_timeout(args, 1800)?;
    let task = if let Some(task) = arg_str(args, "task") {
        crate::apk::validate_task(&task).map_err(|message| (-32602, message))?;
        task
    } else {
        let module = arg_str(args, "module");
        let variant_name = arg_str(args, "variant");
        let model = workspace_model(state, index, false)?;
        let variant = pick_variant(&model, module.as_deref(), variant_name.as_deref())?;
        variant.task()
    };
    let job = start_gradle_job(
        state,
        index,
        &root,
        "build",
        &format!("Build {task}"),
        &task,
        extra_args,
        offline,
        rerun,
        timeout,
    )?;
    Ok(job_start_outcome(
        &job,
        json!({"tool": "build_project", "task": task}),
    ))
}

fn clean_project(state: &mut McpState, args: &Value) -> ToolOut {
    let (index, root) = state.root_for_args(args)?;
    let offline = opt_bool(args, "offline", false)?;
    let timeout = task_timeout(args, 900)?;
    let job = start_gradle_job(
        state,
        index,
        &root,
        "clean",
        "Gradle clean (deletes build outputs)",
        "clean",
        Vec::new(),
        offline,
        false,
        timeout,
    )?;
    Ok(job_start_outcome(
        &job,
        json!({"tool": "clean_project", "task": "clean", "destructive": true}),
    ))
}

// --------------------------------------------------------------- tests

fn run_tests(state: &mut McpState, args: &Value) -> ToolOut {
    let (index, root) = state.root_for_args(args)?;
    let offline = opt_bool(args, "offline", false)?;
    let rerun = opt_bool(args, "rerun", false)?;
    let timeout = task_timeout(args, 1800)?;
    let extra_args = parse_extra_args(args)?;
    let task = if let Some(task) = arg_str(args, "task") {
        validate_task_arg(&task)?;
        task
    } else {
        let module = arg_str(args, "module");
        let variant_name = arg_str(args, "variant");
        let model = workspace_model(state, index, false)?;
        let variant = pick_variant(&model, module.as_deref(), variant_name.as_deref())?;
        crate::testrunner::unit_test_task(&variant.module_path, &variant.name)
    };
    let mut wrapper_extra = extra_args;
    if let Some(pattern) = arg_str(args, "filter").or_else(|| {
        arg_str(args, "class").map(|class| match arg_str(args, "method") {
            Some(method) if !method.is_empty() => format!("{class}.{method}"),
            _ => class,
        })
    }) {
        if pattern.is_empty()
            || !pattern
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '$' | '*'))
        {
            return Err((-32602, format!("invalid test filter `{pattern}`")));
        }
        wrapper_extra.push("--tests".to_string());
        wrapper_extra.push(pattern);
    }
    if opt_bool(args, "info", false)? {
        wrapper_extra.push("--info".to_string());
    }
    let job = start_gradle_job(
        state,
        index,
        &root,
        "test",
        &format!("Tests {task}"),
        &task,
        wrapper_extra,
        offline,
        rerun,
        timeout,
    )?;
    Ok(job_start_outcome(
        &job,
        json!({"tool": "run_tests", "task": task}),
    ))
}

fn collect_xml_files(dir: &Path, depth: usize, out: &mut Vec<PathBuf>) {
    if depth > 2 || out.len() >= 500 {
        return;
    }
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    let mut entries: Vec<_> = entries.flatten().collect();
    entries.sort_by_key(|entry| entry.file_name());
    for entry in entries {
        if out.len() >= 500 {
            return;
        }
        let path = entry.path();
        let Ok(file_type) = entry.file_type() else {
            continue;
        };
        if file_type.is_dir() {
            collect_xml_files(&path, depth + 1, out);
        } else if path
            .extension()
            .and_then(|extension| extension.to_str())
            .is_some_and(|extension| extension.eq_ignore_ascii_case("xml"))
        {
            out.push(path);
        }
    }
}

fn load_suites_from_dirs(dirs: &[PathBuf]) -> (Vec<crate::testreport::TestSuite>, Vec<String>) {
    let mut files = Vec::new();
    for dir in dirs {
        collect_xml_files(dir, 0, &mut files);
    }
    files.sort();
    files.dedup();
    let mut suites = Vec::new();
    let mut reports = Vec::new();
    for path in files.into_iter().take(500) {
        let Ok(text) = fs::read_to_string(&path) else {
            continue;
        };
        let parsed = crate::testreport::parse_junit(&text);
        if parsed.is_empty() {
            continue;
        }
        reports.push(display_path(&path));
        suites.extend(parsed);
    }
    (suites, reports)
}

fn scan_result_dirs(root: &Path, dir: &Path, depth: usize, out: &mut Vec<PathBuf>) {
    if out.len() >= 50 {
        return;
    }
    if dir.join("build").join("test-results").is_dir() {
        out.push(dir.join("build").join("test-results"));
    }
    if depth > 3 {
        return;
    }
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    let mut entries: Vec<_> = entries.flatten().collect();
    entries.sort_by_key(|entry| entry.file_name());
    for entry in entries {
        let path = entry.path();
        if !path.is_dir() {
            continue;
        }
        let name = entry.file_name().to_string_lossy().to_string();
        if matches!(
            name.as_str(),
            "build"
                | ".gradle"
                | ".git"
                | ".idea"
                | "node_modules"
                | "target"
                | ".kotlin"
                | ".cxx"
                | ".externalNativeBuild"
        ) {
            continue;
        }
        scan_result_dirs(root, &path, depth + 1, out);
    }
}

fn test_result_dirs_for_project(root: &Path) -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    scan_result_dirs(root, root, 0, &mut dirs);
    dirs
}

fn test_result_dirs(
    state: &McpState,
    index: usize,
    module: Option<&str>,
    variant: Option<&str>,
) -> Result<Vec<PathBuf>, ToolErr> {
    let workspace = &state.workspaces[index];
    let root = workspace.root.clone();
    if module.is_none() && variant.is_none() {
        return Ok(test_result_dirs_for_project(&root));
    }
    let report = workspace.sync.lock().ok().and_then(|slot| slot.clone());
    if let Some(report) = report {
        let matching: Vec<&crate::sync::Variant> = report
            .model
            .variants
            .iter()
            .filter(|candidate| {
                let module_ok = match module {
                    None => true,
                    Some(module) => {
                        let wanted = module.trim().trim_start_matches(':');
                        candidate.module_path.trim_start_matches(':') == wanted
                            || candidate.module_name == module
                            || candidate.module_name == wanted
                    }
                };
                let variant_ok = match variant {
                    None => true,
                    Some(name) => candidate.name.eq_ignore_ascii_case(name),
                };
                module_ok && variant_ok
            })
            .collect();
        if !matching.is_empty() {
            let mut dirs: Vec<PathBuf> = matching
                .iter()
                .map(|variant| variant.module_dir.join("build").join("test-results"))
                .collect();
            dirs.sort();
            dirs.dedup();
            return Ok(dirs);
        }
        if variant.is_some() && module.is_none() {
            return Err((
                -32602,
                format!(
                    "no variant `{}` in the synced Gradle model; pass module or run gradle_sync",
                    variant.unwrap_or_default()
                ),
            ));
        }
    } else if variant.is_some() && module.is_none() {
        return Err((
            -32602,
            "variant selection needs a synced Gradle model; call gradle_sync or pass module".to_string(),
        ));
    }
    if let Some(module) = module {
        let module_dir = root.join(module.trim().trim_start_matches(':').replace(':', "/"));
        return Ok(vec![module_dir.join("build").join("test-results")]);
    }
    Ok(test_result_dirs_for_project(&root))
}

fn cap_text(text: &str, max: usize) -> (String, bool) {
    if text.len() <= max {
        return (text.to_string(), false);
    }
    let mut end = max;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    (format!("{}... (truncated)", &text[..end]), true)
}

fn summarize_suites(suites: &[crate::testreport::TestSuite], reports: &[String]) -> Value {
    let (passed, failed, skipped) = crate::testreport::totals(suites);
    let failures = crate::testreport::failed(suites);
    let suites_json: Vec<Value> = suites
        .iter()
        .map(|suite| {
            json!({
                "name": suite.name,
                "timestamp": suite.timestamp,
                "cases": suite.cases.iter().map(|case| {
                    let (failure, failure_truncated) = match &case.failure {
                        Some(failure) => {
                            let (text, truncated) = cap_text(failure, 4000);
                            (Some(text), truncated)
                        }
                        None => (None, false),
                    };
                    let (output, output_truncated) = cap_text(&case.output, 2000);
                    json!({
                        "class": case.class,
                        "name": case.name,
                        "identity": crate::testreport::identity(case),
                        "status": match case.status {
                            crate::testreport::TestStatus::Passed => "passed",
                            crate::testreport::TestStatus::Failed => "failed",
                            crate::testreport::TestStatus::Skipped => "skipped",
                        },
                        "duration_ms": case.duration_ms,
                        "failure": failure,
                        "failure_truncated": failure_truncated,
                        "output": output,
                        "output_truncated": output_truncated,
                    })
                }).collect::<Vec<_>>(),
            })
        })
        .collect();
    json!({
        "available": !suites.is_empty(),
        "total": passed + failed + skipped,
        "passed": passed,
        "failed": failed,
        "skipped": skipped,
        "failures": failures,
        "reports": reports,
        "suites": suites_json,
    })
}

fn test_results_text(summary: &Value) -> String {
    if summary["available"].as_bool() != Some(true) {
        return "no test reports found\n".to_string();
    }
    let mut out = format!(
        "tests: {} total, {} passed, {} failed, {} skipped\n",
        summary["total"].as_u64().unwrap_or(0),
        summary["passed"].as_u64().unwrap_or(0),
        summary["failed"].as_u64().unwrap_or(0),
        summary["skipped"].as_u64().unwrap_or(0),
    );
    if let Some(suites) = summary["suites"].as_array() {
        for suite in suites {
            if let Some(cases) = suite["cases"].as_array() {
                for case in cases {
                    out.push_str(&format!(
                        "{} {} ({} ms)\n",
                        case["status"].as_str().unwrap_or("unknown"),
                        case["identity"].as_str().unwrap_or_default(),
                        case["duration_ms"].as_u64().unwrap_or(0)
                    ));
                    if let Some(failure) = case["failure"].as_str() {
                        let first_line = failure.lines().next().unwrap_or(failure);
                        out.push_str(&format!("  {first_line}\n"));
                    }
                }
            }
        }
    }
    out
}

fn get_test_results(state: &mut McpState, args: &Value) -> ToolOut {
    let index = state.ensure_workspace(args)?;
    let root = state.workspaces[index].root.clone();
    if let Some(report) = arg_str(args, "report") {
        let path = resolve_in_project(&root, &report)?;
        if !path.is_file() {
            return Err((
                -32603,
                format!("test report not found: {report}"),
            ));
        }
        let suites = crate::testreport::load(&path).map_err(|message| (-32603, message))?;
        let summary = summarize_suites(&suites, &[relative_display(&root, &path)]);
        let text = test_results_text(&summary);
        return Ok(Outcome {
            text,
            structured: summary,
            is_error: false,
        });
    }
    let module = arg_str(args, "module");
    let variant = arg_str(args, "variant");
    let dirs = test_result_dirs(state, index, module.as_deref(), variant.as_deref())?;
    let (suites, reports) = load_suites_from_dirs(&dirs);
    let mut summary = summarize_suites(&suites, &reports);
    if suites.is_empty() {
        summary["reason"] = json!(format!(
            "no JUnit XML reports under {}",
            dirs.iter()
                .map(|dir| display_path(dir))
                .collect::<Vec<_>>()
                .join(", ")
        ));
        summary["searched_directories"] = json!(dirs.iter().map(|dir| display_path(dir)).collect::<Vec<_>>());
    }
    let text = if suites.is_empty() {
        format!("{}\n", summary["reason"].as_str().unwrap_or("no test reports found"))
    } else {
        let mut out = test_results_text(&summary);
        out.push_str(&format!(
            "{} report file(s) under {}\n",
            reports.len(),
            dirs.iter()
                .map(|dir| display_path(dir))
                .collect::<Vec<_>>()
                .join(", ")
        ));
        out
    };
    Ok(Outcome {
        text,
        structured: summary,
        is_error: false,
    })
}

// ------------------------------------------------------- build diagnostics

fn parse_build_diagnostics(lines: &[String]) -> Vec<Value> {
    let mut diagnostics: Vec<Value> = Vec::new();
    let mut seen: Vec<(String, usize, Option<usize>, String)> = Vec::new();
    for line in lines {
        let Some(issue) = crate::builderror::parse_line(line) else {
            continue;
        };
        let key = (
            issue.path.clone(),
            issue.line,
            issue.column,
            issue.message.clone(),
        );
        if seen.contains(&key) {
            continue;
        }
        seen.push(key);
        diagnostics.push(json!({
            "file": issue.path,
            "line": issue.line,
            "column": issue.column,
            "severity": match issue.severity {
                crate::builderror::Severity::Error => "error",
                crate::builderror::Severity::Warning => "warning",
            },
            "message": issue.message,
        }));
    }
    diagnostics
}

fn populate_job_result(job: &Arc<Job>) {
    let status = job.status_value();
    if status["done"].as_bool() != Some(true) || !status["result"].is_null() {
        return;
    }
    let kind = job.kind.as_str();
    let mut result = json!({"kind": kind});
    if matches!(kind, "gradle" | "build" | "clean" | "test") {
        let output = job.output_value(Some(0), Some(20_000), Some(2 * 1024 * 1024));
        let lines: Vec<String> = output["lines"]
            .as_array()
            .map(|lines| {
                lines
                    .iter()
                    .filter_map(|line| line.as_str().map(str::to_string))
                    .collect()
            })
            .unwrap_or_default();
        result["build_diagnostics"] = json!(parse_build_diagnostics(&lines));
    }
    if kind == "test" && status["status"].as_str() == Some("succeeded") {
        if let Some(root) = job.project.as_deref() {
            let dirs = test_result_dirs_for_project(root);
            let (suites, reports) = load_suites_from_dirs(&dirs);
            result["test_results"] = summarize_suites(&suites, &reports);
        }
    }
    job.set_result(result);
}

fn get_build_diagnostics(state: &mut McpState, args: &Value) -> ToolOut {
    let (workspace_id, job) = if args.get("job_id").is_some_and(|value| !value.is_null()) {
        let job = find_job(state, args, "job_id")?;
        let workspace_id = job
            .workspace
            .clone()
            .or_else(|| arg_str(args, "workspace"))
            .unwrap_or_default();
        (workspace_id, job)
    } else {
        let index = state.ensure_workspace(args)?;
        let workspace_id = state.workspaces[index].id.clone();
        let mut jobs = state.jobs.list(Some(&workspace_id), None);
        jobs.reverse();
        match jobs
            .into_iter()
            .find(|job| matches!(job.kind.as_str(), "gradle" | "build" | "clean" | "test"))
        {
            Some(job) => (workspace_id, job),
            None => {
                return Ok(Outcome::ok(
                    "no build jobs found for this workspace; run gradle_run_task or build_project first\n",
                    json!({
                        "workspace": workspace_id,
                        "job_id": null,
                        "diagnostics": [],
                        "count": 0,
                    }),
                ));
            }
        }
    };
    populate_job_result(&job);
    let output = job.output_value(Some(0), Some(20_000), Some(2 * 1024 * 1024));
    let lines: Vec<String> = output["lines"]
        .as_array()
        .map(|lines| {
            lines
                .iter()
                .filter_map(|line| line.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default();
    let diagnostics = parse_build_diagnostics(&lines);
    let status = job.status_value();
    let mut text = String::new();
    for diagnostic in &diagnostics {
        let file = diagnostic["file"].as_str().unwrap_or_default();
        let line = diagnostic["line"].as_u64().unwrap_or(0);
        let location = match diagnostic["column"].as_u64() {
            Some(column) => format!("{file}:{line}:{column}"),
            None => format!("{file}:{line}"),
        };
        text.push_str(&format!(
            "{location}: {}: {}\n",
            diagnostic["severity"].as_str().unwrap_or("error"),
            diagnostic["message"].as_str().unwrap_or_default(),
        ));
    }
    if diagnostics.is_empty() {
        text.push_str("no build diagnostics reported\n");
    }
    text.push_str(&format!(
        "{} diagnostic(s) from job {} ({})\n",
        diagnostics.len(),
        job.id,
        status["status"].as_str().unwrap_or("unknown")
    ));
    Ok(Outcome::ok(
        text,
        json!({
            "workspace": workspace_id,
            "job_id": job.id,
            "job_status": status["status"],
            "done": status["done"],
            "exit_code": status["exit_code"],
            "diagnostics": diagnostics,
            "count": diagnostics.len(),
        }),
    ))
}

// ---------------------------------------------------------------- jobs

fn job_get_status(state: &mut McpState, args: &Value) -> ToolOut {
    let job = find_job(state, args, "job_id")?;
    populate_job_result(&job);
    let status = job.status_value();
    Ok(Outcome::ok(format!("{}\n", job.status_text()), status))
}

fn job_get_output(state: &mut McpState, args: &Value) -> ToolOut {
    let job = find_job(state, args, "job_id")?;
    let cursor = match args.get("cursor") {
        None | Some(Value::Null) => None,
        Some(value) => Some(
            value
                .as_u64()
                .ok_or((-32602, "cursor must be a non-negative integer".to_string()))?,
        ),
    };
    let max_lines = opt_u64(args, "max_lines", 500)?.clamp(1, 5000) as usize;
    let max_bytes = opt_u64(args, "max_bytes", 65_536)?.clamp(256, 1_048_576) as usize;
    populate_job_result(&job);
    let value = job.output_value(cursor, Some(max_lines), Some(max_bytes));
    let text = job.output_text(&value);
    Ok(Outcome::ok(text, value))
}

fn job_cancel(state: &mut McpState, args: &Value) -> ToolOut {
    let job = find_job(state, args, "job_id")?;
    let before = job.status_value();
    if before["done"].as_bool() == Some(true) {
        return Ok(Outcome::ok(
            format!("job {} already {}\n", job.id, before["status"].as_str().unwrap_or("done")),
            json!({
                "job_id": job.id,
                "cancel_requested": false,
                "already_done": true,
                "job": before,
            }),
        ));
    }
    job.cancel();
    let after = job.status_value();
    Ok(Outcome::ok(
        format!("cancel requested for job {}\n", job.id),
        json!({
            "job_id": job.id,
            "cancel_requested": true,
            "already_done": false,
            "job": after,
        }),
    ))
}

fn job_list(state: &mut McpState, args: &Value) -> ToolOut {
    let workspace = arg_str(args, "workspace");
    let project = if args.get("project").is_some_and(|value| !value.is_null()) {
        Some(project_from_args(args)?)
    } else {
        None
    };
    let jobs = state.jobs.list(workspace.as_deref(), project.as_deref());
    let statuses: Vec<Value> = jobs.iter().map(|job| job.status_value()).collect();
    let running = statuses
        .iter()
        .filter(|status| status["done"].as_bool() == Some(false))
        .count();
    let mut text = String::new();
    for status in &statuses {
        text.push_str(&format!(
            "{} [{}] {}{} - {}\n",
            status["job_id"].as_str().unwrap_or_default(),
            status["kind"].as_str().unwrap_or_default(),
            status["status"].as_str().unwrap_or("unknown"),
            status["exit_code"]
                .as_i64()
                .map(|code| format!(" (exit {code})"))
                .unwrap_or_default(),
            status["label"].as_str().unwrap_or_default()
        ));
        if let Some(error) = status["error"].as_str() {
            text.push_str(&format!("  error: {error}\n"));
        }
    }
    if statuses.is_empty() {
        text.push_str("no jobs\n");
    }
    Ok(Outcome::ok(
        text,
        json!({
            "jobs": statuses,
            "count": statuses.len(),
            "running": running,
        }),
    ))
}
