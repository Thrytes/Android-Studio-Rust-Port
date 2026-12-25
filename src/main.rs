//! `rstudio` - the headless Rust Studio CLI.
//!
//! `run` builds one Android variant with the project's own wrapper and launches
//! it on a device. Order is deliberate: build -> identify output -> deploy. Any
//! failure stops the chain, so a failed build never reaches `adb install`.
//!
//! The other subcommands reuse the same library services as the GUI: `open` and
//! `sync` print the Gradle project model, `build` and `test` run wrapper tasks
//! without deploying, `inspect` runs the source inspections, `dependencies`
//! prints the parsed dependency tree, `profile` summarises a heap dump and
//! `mcp` serves inspection and direct control tools over MCP stdio (file writes,
//! hidden command execution and plugin management/runs) without the GUI.

use rstudio::build;

use rstudio::adb;
use rstudio::apk;
use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

const USAGE: &str = "\
rstudio - Rust Studio headless CLI

USAGE:
    rstudio run --project <DIR> --task <GRADLE_TASK> [--module-dir <DIR>]
                 [--device <SERIAL>] [--adb <PATH>]
    rstudio open --project <DIR> [--json]
    rstudio sync --project <DIR> [--json]
    rstudio build --project <DIR> (--variant <NAME> | --task <TASK>) [--offline] [--rerun]
    rstudio test --project <DIR> (--variant <NAME> | --task <TASK>) [--offline]
    rstudio inspect --project <DIR> [--problems] [--json]
    rstudio dependencies --project <DIR> [--graph] [--module <PATH>]
    rstudio profile --project <DIR> --memory [--file <HPROF>]
    rstudio mcp

OPTIONS:
    --project <DIR>     Android project root containing gradlew.bat and settings.gradle[.kts]
    --task <TASK>       Gradle task, e.g. :app:assembleFreeDebug or :app:testDebugUnitTest
    --variant <NAME>    Variant name from `rstudio sync`, e.g. freeDebug
    --module-dir <DIR>  Build output directory of the task's module (from project sync)
    --device <SERIAL>   Required when more than one authorized device is attached
    --adb <PATH>        Override adb.exe (default: SDK from ANDROID_HOME/LOCALAPPDATA, then PATH)
    --offline           Pass --offline to Gradle
    --rerun             Pass --rerun-tasks to Gradle
    --json              Machine-readable output
    --module <PATH>     Gradle path for dependencies (default: first app module)

EXIT CODES:
    0  the command completed
    1  a step failed (the run stops at the failing step)
    2  bad usage
    3  the command needs an environment that is not available (device, dump file)
";

struct RunArgs {
    project: PathBuf,
    task: String,
    module_dir: Option<PathBuf>,
    device: Option<String>,
    adb: Option<PathBuf>,
    offline: bool,
    rerun: bool,
}

enum Command {
    Run(RunArgs),
    Sync {
        project: PathBuf,
        json: bool,
    },
    Build {
        project: PathBuf,
        variant: Option<String>,
        task: Option<String>,
        offline: bool,
        rerun: bool,
    },
    Test {
        project: PathBuf,
        variant: Option<String>,
        task: Option<String>,
        offline: bool,
    },
    Inspect {
        project: PathBuf,
        json: bool,
    },
    Dependencies {
        project: PathBuf,
        module: Option<String>,
    },
    Profile {
        project: PathBuf,
        file: Option<PathBuf>,
    },
    Mcp {
        session: Option<PathBuf>,
        token: Option<String>,
    },
}

fn parse_args(raw: Vec<String>) -> Result<Command, String> {
    let mut command: Option<String> = None;
    let mut project: Option<PathBuf> = None;
    let mut task: Option<String> = None;
    let mut variant: Option<String> = None;
    let mut module_dir = None;
    let mut device = None;
    let mut adb = None;
    let mut module = None;
    let mut file = None;
    let mut session = None;
    let mut token = None;
    let mut offline = false;
    let mut rerun = false;
    let mut json = false;
    let mut memory = false;

    let mut iter = raw.into_iter();
    while let Some(arg) = iter.next() {
        match arg.as_str() {
            "run" | "open" | "sync" | "build" | "test" | "inspect" | "dependencies" | "profile"
            | "mcp" => {
                if command.is_some() {
                    return Err(format!("unexpected second command `{arg}`"));
                }
                command = Some(arg);
            }
            "--offline" => offline = true,
            "--rerun" => rerun = true,
            "--json" => json = true,
            "--memory" => memory = true,
            "--graph" | "--problems" => {}
            "--project" | "-p" => {
                project = Some(PathBuf::from(
                    iter.next().ok_or("--project needs a directory")?,
                ))
            }
            "--task" | "-t" => task = Some(iter.next().ok_or("--task needs a task name")?),
            "--variant" => variant = Some(iter.next().ok_or("--variant needs a name")?),
            "--module-dir" => {
                module_dir = Some(PathBuf::from(
                    iter.next().ok_or("--module-dir needs a path")?,
                ))
            }
            "--module" => module = Some(iter.next().ok_or("--module needs a Gradle path")?),
            "--file" => file = Some(PathBuf::from(iter.next().ok_or("--file needs a path")?)),
            "--session" => {
                session = Some(PathBuf::from(
                    iter.next().ok_or("--session needs a directory")?,
                ))
            }
            "--token" => token = Some(iter.next().ok_or("--token needs a value")?),
            "--device" | "-d" => device = Some(iter.next().ok_or("--device needs a serial")?),
            "--adb" => adb = Some(PathBuf::from(iter.next().ok_or("--adb needs a path")?)),
            other => return Err(format!("unknown argument `{other}`")),
        }
    }

    let command = command.ok_or("missing command")?;
    let need_project = || project.clone().ok_or("missing --project <DIR>");
    match command.as_str() {
        "run" => Ok(Command::Run(RunArgs {
            project: need_project()?,
            task: task.ok_or("missing --task <GRADLE_TASK>")?,
            module_dir,
            device,
            adb,
            offline,
            rerun,
        })),
        "open" | "sync" => Ok(Command::Sync {
            project: need_project()?,
            json,
        }),
        "build" => Ok(Command::Build {
            project: need_project()?,
            variant,
            task,
            offline,
            rerun,
        }),
        "test" => Ok(Command::Test {
            project: need_project()?,
            variant,
            task,
            offline,
        }),
        "inspect" => Ok(Command::Inspect {
            project: need_project()?,
            json,
        }),
        "dependencies" => Ok(Command::Dependencies {
            project: need_project()?,
            module,
        }),
        "profile" => {
            let project = need_project()?;
            if !memory {
                // The usage text lists --memory as required; ignoring it made
                // `profile --file dump` silently try to summarise a dump the
                // user never asked to inspect.
                return Err("profile needs --memory".to_string());
            }
            Ok(Command::Profile { project, file })
        }
        _ => Ok(Command::Mcp { session, token }),
    }
}

fn main() {
    let raw: Vec<String> = std::env::args().skip(1).collect();
    if raw.is_empty() || raw.iter().any(|a| a == "--help" || a == "-h") {
        print!("{USAGE}");
        std::process::exit(if raw.is_empty() { 2 } else { 0 });
    }

    let command = match parse_args(raw) {
        Ok(command) => command,
        Err(message) => {
            eprintln!("rstudio: {message}\n\n{USAGE}");
            std::process::exit(2);
        }
    };

    let code = match command {
        Command::Run(args) => run_deploy(args),
        Command::Sync { project, json } => sync_command(&project, json),
        Command::Build {
            project,
            variant,
            task,
            offline,
            rerun,
        } => task_command(&project, variant, task, offline, rerun, false),
        Command::Test {
            project,
            variant,
            task,
            offline,
        } => task_command(&project, variant, task, offline, false, true),
        Command::Inspect { project, json } => inspect_command(&project, json),
        Command::Dependencies { project, module } => dependencies_command(&project, module),
        Command::Profile { project, file } => profile_command(&project, file),
        Command::Mcp { session, token } => mcp_server(session.as_deref(), token.as_deref()),
    };
    std::process::exit(code);
}

/// Validate and absolutise `--project`.
fn resolve_project(dir: &Path) -> Result<PathBuf, String> {
    if !dir.is_dir() {
        return Err(format!(
            "project directory does not exist: {}",
            dir.display()
        ));
    }
    // Absolute from here on: the wrapper is spawned with the project as its
    // working directory, so a relative path would otherwise be resolved twice.
    std::path::absolute(dir)
        .map_err(|e| format!("could not resolve project directory {}: {e}", dir.display()))
}

/// `rstudio run`: build one variant, resolve its APK and launch it on a device.
fn run_deploy(args: RunArgs) -> i32 {
    let project = match resolve_project(&args.project) {
        Ok(project) => project,
        Err(message) => {
            eprintln!("rstudio: {message}");
            return 2;
        }
    };

    // Validate the task before Gradle exists. An unsupported task must never
    // reach the wrapper: `clean` and friends delete build outputs on contact.
    let task_ref = match apk::validate_task(&args.task) {
        Ok(task_ref) => task_ref,
        Err(message) => {
            eprintln!("rstudio: {message}");
            eprintln!("rstudio: no build was started and nothing was installed or launched.");
            return 2;
        }
    };

    if let Err(failure) = build::run_with_options(&project, &args.task, args.offline, args.rerun) {
        eprintln!();
        eprintln!("rstudio: {}", failure.reason);
        if !failure.tail.is_empty() {
            eprintln!();
            eprintln!("last {} lines of build output:", failure.tail.len());
            for line in &failure.tail {
                eprintln!("  {line}");
            }
        }
        eprintln!();
        eprintln!("rstudio: nothing was installed or launched.");
        return 1;
    }

    // ---- identify the output from build metadata -------------------------
    let info = match apk::resolve_with(&project, &task_ref, args.module_dir.as_deref()) {
        Ok(info) => info,
        Err(message) => {
            eprintln!("rstudio: could not identify the APK: {message}");
            eprintln!("rstudio: nothing was installed or launched.");
            return 1;
        }
    };

    let apk_bytes = std::fs::metadata(&info.apk).map(|m| m.len()).unwrap_or(0);
    println!();
    println!("==> artifact");
    println!("    module : {}", info.module);
    println!("    variant: {}", info.variant);
    println!("    apk    : {} ({} bytes)", info.apk.display(), apk_bytes);
    println!("    package: {}", info.application_id);

    // ---- deploy ----------------------------------------------------------
    let adb_path = match adb::locate(args.adb.as_deref()) {
        Ok(path) => path,
        Err(message) => {
            eprintln!("rstudio: {message}");
            return 1;
        }
    };
    let devices = match adb::list_devices(&adb_path) {
        Ok(devices) => devices,
        Err(message) => {
            eprintln!("rstudio: {message}");
            return 1;
        }
    };
    let serial = match adb::select_device(&devices, args.device.as_deref()) {
        Ok(serial) => serial,
        Err(message) => {
            eprintln!("rstudio: {message}");
            // The usage table reserves 3 for a missing environment (device).
            return 3;
        }
    };

    println!();
    println!("==> deploy");
    println!("    adb    : {}", adb_path.display());
    println!("    device : {serial}");

    if let Err(message) = adb::install(&adb_path, &serial, &info.apk) {
        eprintln!("rstudio: {message}");
        eprintln!("rstudio: stopped after install; nothing was launched.");
        return 1;
    }
    println!("    install: OK");

    let component = match adb::resolve_launcher(&adb_path, &serial, &info.application_id) {
        Ok(component) => component,
        Err(message) => {
            eprintln!("rstudio: {message}");
            eprintln!("rstudio: stopped; nothing was launched.");
            return 1;
        }
    };
    println!("    activity: {component}");

    if let Err(message) = adb::launch(&adb_path, &serial, &component) {
        eprintln!("rstudio: {message}");
        return 1;
    }

    println!();
    println!("==> result: OK");
    println!(
        "    variant {} -> {} installed and launched on {serial}",
        info.variant, info.application_id
    );
    0
}

/// Printable summary of a synced project model.
fn model_summary(project: &Path, model: &rstudio::sync::ProjectModel) -> String {
    let mut out = String::new();
    out.push_str(&format!("project: {}\n", project.display()));
    out.push_str(&format!("gradle : {}\n", model.gradle));
    if let Some(agp) = &model.agp {
        out.push_str(&format!("agp    : {agp}\n"));
    }
    out.push_str(&format!("variants: {}\n", model.variants.len()));
    for variant in &model.variants {
        out.push_str(&format!(
            "  {} -> {}  [{}]\n",
            variant.label(),
            variant.application_id,
            variant.task()
        ));
    }
    if !model.library_modules.is_empty() {
        out.push_str(&format!(
            "libraries: {}\n",
            model.library_modules.join(", ")
        ));
    }
    out
}

fn model_json(project: &Path, model: &rstudio::sync::ProjectModel) -> serde_json::Value {
    serde_json::json!({
        "project": project.display().to_string(),
        "gradle": model.gradle.clone(),
        "agp": model.agp.clone(),
        "variants": model.variants.iter().map(|v| serde_json::json!({
            "module": v.module_name.clone(),
            "modulePath": v.module_path.clone(),
            "name": v.name.clone(),
            "applicationId": v.application_id.clone(),
            "task": v.task(),
        })).collect::<Vec<_>>(),
        "libraries": model.library_modules.clone(),
    })
}

fn sync_command(dir: &Path, json: bool) -> i32 {
    let project = match resolve_project(dir) {
        Ok(project) => project,
        Err(message) => {
            eprintln!("rstudio: {message}");
            return 2;
        }
    };
    match rstudio::sync::sync_project_report(&project) {
        Ok(report) => {
            if json {
                let mut value = model_json(&project, &report.model);
                value["dependencies"] = serde_json::json!(report
                    .dependencies
                    .iter()
                    .map(|dependency| serde_json::json!({
                        "owner": &dependency.owner,
                        "target": &dependency.target,
                        "project": dependency.project,
                        "label": dependency.label(),
                    }))
                    .collect::<Vec<_>>());
                println!("{value}");
            } else {
                print!("{}", model_summary(&project, &report.model));
                for dependency in &report.dependencies {
                    println!("{}", dependency.label());
                }
            }
            0
        }
        Err(message) => {
            eprintln!("rstudio: sync failed: {message}");
            1
        }
    }
}

/// Resolve `--variant`/`--task` into one Gradle task and run it without deploying.
fn task_command(
    dir: &Path,
    variant: Option<String>,
    task: Option<String>,
    offline: bool,
    rerun: bool,
    testing: bool,
) -> i32 {
    let project = match resolve_project(dir) {
        Ok(project) => project,
        Err(message) => {
            eprintln!("rstudio: {message}");
            return 2;
        }
    };

    let task = match (variant, task) {
        (_, Some(task)) => {
            if task.contains("clean")
                || task.contains("install")
                || task.contains("uninstall")
                || task.contains("connected")
            {
                eprintln!("rstudio: refusing `{task}`: it can delete outputs or deploy");
                return 2;
            }
            if testing && !task.contains("test") {
                eprintln!("rstudio: test needs a test task, got `{task}`");
                return 2;
            }
            if !testing {
                match apk::validate_task(&task) {
                    Ok(_) => {}
                    Err(message) => {
                        eprintln!("rstudio: {message}");
                        return 2;
                    }
                }
            }
            task
        }
        (Some(name), None) => {
            let model = match rstudio::sync::sync_project(&project) {
                Ok(model) => model,
                Err(message) => {
                    eprintln!("rstudio: sync failed: {message}");
                    return 1;
                }
            };
            let Some(found) = model.variants.iter().find(|v| v.name == name) else {
                let known: Vec<&str> = model.variants.iter().map(|v| v.name.as_str()).collect();
                eprintln!(
                    "rstudio: unknown variant `{name}`; known: {}",
                    known.join(", ")
                );
                return 2;
            };
            if testing {
                let mut chars = found.name.chars();
                let cap = chars
                    .next()
                    .map(|c| c.to_uppercase().collect::<String>() + chars.as_str())
                    .unwrap_or_default();
                format!("{}:test{}UnitTest", found.module_path, cap)
            } else {
                found.task()
            }
        }
        (None, None) => {
            eprintln!("rstudio: pass --variant <NAME> or --task <TASK>");
            return 2;
        }
    };

    match build::run_with_options(&project, &task, offline, rerun) {
        Ok(()) => 0,
        Err(failure) => {
            eprintln!();
            eprintln!("rstudio: {}", failure.reason);
            for line in failure
                .tail
                .iter()
                .rev()
                .take(20)
                .collect::<Vec<_>>()
                .iter()
                .rev()
            {
                eprintln!("  {line}");
            }
            1
        }
    }
}

/// Directories that never contain hand-written sources.
fn skipped_dir(name: &str) -> bool {
    matches!(
        name,
        "build" | ".gradle" | ".git" | ".idea" | "node_modules" | "target" | ".kotlin"
    )
}

/// Collect Kotlin, Java, XML and Rust sources under `dir`.
fn collect_sources(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let mut entries: Vec<_> = entries.flatten().collect();
    entries.sort_by_key(|entry| entry.file_name());
    for entry in entries {
        let path = entry.path();
        let Ok(file_type) = entry.file_type() else {
            continue;
        };
        if file_type.is_dir() {
            if !skipped_dir(&entry.file_name().to_string_lossy()) {
                collect_sources(&path, out);
            }
        } else if matches!(
            path.extension().and_then(|e| e.to_str()),
            Some("kt" | "java" | "xml" | "rs")
        ) {
            out.push(path);
        }
    }
}

/// Run the source inspections over a whole project.
fn inspect_project(project: &Path) -> Vec<(PathBuf, rstudio::inspections::Finding)> {
    let mut files = Vec::new();
    collect_sources(project, &mut files);
    let mut findings = Vec::new();
    for file in files {
        let Ok(bytes) = std::fs::read(&file) else {
            continue;
        };
        let text = String::from_utf8_lossy(&bytes);
        let extension = file
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or_default()
            .to_string();
        for finding in rstudio::inspections::inspect(&text, &extension) {
            findings.push((file.clone(), finding));
        }
    }
    findings
}

fn severity_name(severity: rstudio::inspections::Severity) -> &'static str {
    use rstudio::inspections::Severity;
    match severity {
        Severity::Error => "error",
        Severity::Warning => "warning",
        Severity::WeakWarning => "weak",
        Severity::Hint => "hint",
    }
}

fn inspect_command(dir: &Path, json: bool) -> i32 {
    let project = match resolve_project(dir) {
        Ok(project) => project,
        Err(message) => {
            eprintln!("rstudio: {message}");
            return 2;
        }
    };
    let findings = inspect_project(&project);
    let errors = findings
        .iter()
        .filter(|(_, f)| f.severity == rstudio::inspections::Severity::Error)
        .count();
    if json {
        let items: Vec<serde_json::Value> = findings
            .iter()
            .map(|(path, f)| {
                serde_json::json!({
                    "file": path.display().to_string(),
                    "line": f.line,
                    "severity": severity_name(f.severity),
                    "rule": f.rule,
                    "message": f.message,
                })
            })
            .collect();
        println!(
            "{}",
            serde_json::json!({
                "findings": items,
                "errors": errors,
                "project": project.display().to_string(),
            })
        );
    } else {
        for (path, f) in &findings {
            println!(
                "{}:{}: {} [{}] {}",
                path.display(),
                f.line,
                severity_name(f.severity),
                f.rule,
                f.message
            );
        }
        println!(
            "{} finding(s), {errors} error(s) in {}",
            findings.len(),
            project.display()
        );
    }
    if errors > 0 {
        1
    } else {
        0
    }
}

fn dependencies_command(dir: &Path, module: Option<String>) -> i32 {
    let project = match resolve_project(dir) {
        Ok(project) => project,
        Err(message) => {
            eprintln!("rstudio: {message}");
            return 2;
        }
    };
    let gradlew = project.join("gradlew.bat");
    if !gradlew.is_file() {
        eprintln!(
            "rstudio: no Gradle wrapper found at {} - a project directory must contain gradlew.bat",
            gradlew.display()
        );
        return 1;
    }
    let module = module.unwrap_or_else(|| ":app".to_string());
    let mut cmd = std::process::Command::new("cmd.exe");
    cmd.arg("/C")
        .arg(".\\gradlew.bat")
        .arg("--console=plain")
        .arg(format!("{module}:dependencies"))
        .current_dir(&project)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped());
    rstudio::processext::hide_window(&mut cmd);
    let output = match cmd.output() {
        Ok(output) => output,
        Err(e) => {
            eprintln!("rstudio: could not start the Gradle wrapper: {e}");
            return 1;
        }
    };
    if !output.status.success() {
        eprintln!(
            "rstudio: `{module}:dependencies` failed ({}).",
            output
                .status
                .code()
                .map(|c| format!("exit code {c}"))
                .unwrap_or_else(|| "terminated".to_string())
        );
        let stderr = String::from_utf8_lossy(&output.stderr);
        let lines: Vec<&str> = stderr.lines().collect();
        for line in lines.iter().rev().take(20).rev() {
            eprintln!("  {line}");
        }
        return 1;
    }
    let text = String::from_utf8_lossy(&output.stdout);
    let tree = rstudio::dependencytree::parse(&text);
    for (depth, name) in rstudio::dependencytree::flatten(&tree) {
        println!("{}{}", "  ".repeat(depth), name);
    }
    0
}

fn profile_command(dir: &Path, file: Option<PathBuf>) -> i32 {
    let project = match resolve_project(dir) {
        Ok(project) => project,
        Err(message) => {
            eprintln!("rstudio: {message}");
            return 2;
        }
    };
    let Some(file) = file else {
        eprintln!(
            "rstudio: memory profiling needs a running app or a heap dump; \
             pass --file <HPROF> to summarise one"
        );
        return 3;
    };
    let bytes = match std::fs::read(&file) {
        Ok(bytes) => bytes,
        Err(e) => {
            eprintln!("rstudio: could not read {}: {e}", file.display());
            return 1;
        }
    };
    match rstudio::hprof::parse(&bytes) {
        Ok(summary) => {
            println!("heap dump: {} ({})", file.display(), project.display());
            println!("{summary:?}");
            0
        }
        Err(message) => {
            eprintln!("rstudio: {message}");
            1
        }
    }
}

/// MCP stdio server exposing inspection, editing, command and plugin tools.
fn mcp_server(session: Option<&Path>, token: Option<&str>) -> i32 {
    let stdin = std::io::stdin();
    let mut stdout = std::io::stdout();
    for line in stdin.lock().lines() {
        let Ok(line) = line else {
            break;
        };
        if line.trim().is_empty() {
            continue;
        }
        let Ok(request) = serde_json::from_str::<serde_json::Value>(&line) else {
            continue;
        };
        let method = request
            .get("method")
            .and_then(|m| m.as_str())
            .unwrap_or_default();
        // Notifications carry no id and get no response.
        let Some(id) = request.get("id").cloned() else {
            continue;
        };
        let result = match method {
            "initialize" => Ok(serde_json::json!({
                "protocolVersion": "2024-11-05",
                "capabilities": { "tools": {} },
                "serverInfo": { "name": "rstudio", "version": "0.2.0" },
                "instructions": "Rust Studio headless control. Inspect with workspace_sync/find_symbol/read_source/type_hierarchy/change_impact/inspect_problems, edit with write_source, run commands with run_command, and manage or run plugins with list_plugins/plugin_catalog/install_plugin/set_plugin_enabled/run_plugin. No GUI or mouse input is needed."
            })),
            "tools/list" => Ok(serde_json::json!({ "tools": mcp_tools() })),
            "tools/call" => {
                let params = request.get("params").cloned().unwrap_or_default();
                mcp_call_session(&params, session, token)
            }
            other => Err((-32601, format!("method not found: {other}"))),
        };
        let response = match result {
            Ok(result) => serde_json::json!({
                "jsonrpc": "2.0",
                "id": id,
                "result": result
            }),
            Err((code, message)) => serde_json::json!({
                "jsonrpc": "2.0",
                "id": id,
                "error": { "code": code, "message": message }
            }),
        };
        let _ = writeln!(stdout, "{response}");
        let _ = stdout.flush();
    }
    0
}

#[cfg(test)]
fn mcp_call(params: &serde_json::Value) -> Result<serde_json::Value, (i32, String)> {
    mcp_call_session(params, None, None)
}

/// Tool catalogue advertised by `tools/list`.
fn mcp_tools() -> serde_json::Value {
    serde_json::json!([
        {
            "name": "workspace_sync",
            "description": "Sync an Android project and return its modules and variants.",
            "inputSchema": {
                "type": "object",
                "properties": { "project": { "type": "string" } },
                "required": ["project"]
            }
        },
        {
            "name": "inspect_problems",
            "description": "Run Rust Studio source inspections over a project.",
            "inputSchema": {
                "type": "object",
                "properties": { "project": { "type": "string" } },
                "required": ["project"]
            }
        },
        {
            "name": "find_symbol",
            "description": "Find declarations by name in an Android project.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project": { "type": "string" },
                    "query": { "type": "string" }
                },
                "required": ["project", "query"]
            }
        },
        {
            "name": "read_source",
            "description": "Read numbered source lines around a 1-based line, inside the project root.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project": { "type": "string" },
                    "path": { "type": "string" },
                    "line": { "type": "integer", "minimum": 1 },
                    "context": { "type": "integer", "minimum": 0 }
                },
                "required": ["project", "path", "line"]
            }
        },
        {
            "name": "type_hierarchy",
            "description": "Summarise the supertype/subtype tree of a declared type.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project": { "type": "string" },
                    "type": { "type": "string" }
                },
                "required": ["project", "type"]
            }
        },
        {
            "name": "change_impact",
            "description": "List the files and lines a symbol change can reach.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project": { "type": "string" },
                    "symbol": { "type": "string" }
                },
                "required": ["project", "symbol"]
            }
        },
        {
            "name": "write_source",
            "description": "Create or overwrite a file inside the project root (creates parent folders). Lets an agent edit code without the GUI.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project": { "type": "string" },
                    "path": { "type": "string", "description": "File path inside the project root." },
                    "content": { "type": "string" }
                },
                "required": ["project", "path", "content"]
            }
        },
        {
            "name": "run_command",
            "description": "Run a command in the project root without the GUI and return its exit code, stdout and stderr. Pass argv (preferred, no shell) or a shell command line. The command runs hidden and is killed after timeout_secs.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project": { "type": "string" },
                    "argv": { "type": "array", "items": { "type": "string" }, "minItems": 1 },
                    "command": { "type": "string" },
                    "timeout_secs": { "type": "integer", "minimum": 1, "maximum": 600 }
                },
                "required": ["project"]
            }
        },
        {
            "name": "list_plugins",
            "description": "List installed plugins, their enabled state, contributions and registry errors. Defaults to the per-user plugin folder; pass plugins_dir to inspect another folder.",
            "inputSchema": {
                "type": "object",
                "properties": { "plugins_dir": { "type": "string" } }
            }
        },
        {
            "name": "plugin_catalog",
            "description": "List the built-in plugin catalog with installed state and whether each language server is on PATH.",
            "inputSchema": {
                "type": "object",
                "properties": { "plugins_dir": { "type": "string" } }
            }
        },
        {
            "name": "search_plugins",
            "description": "Search the marketplace (built-in catalog plus the external RUSTUDIO_MARKETPLACE listing) by name, id, publisher or tag, with installed state.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "query": { "type": "string", "description": "Search text; empty lists everything." },
                    "plugins_dir": { "type": "string" }
                }
            }
        },
        {
            "name": "install_plugin",
            "description": "Install one built-in catalog plugin manifest into the plugin folder.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "id": { "type": "string" },
                    "plugins_dir": { "type": "string" }
                },
                "required": ["id"]
            }
        },
        {
            "name": "set_plugin_enabled",
            "description": "Enable or disable an installed plugin by creating or removing its disabled marker.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "id": { "type": "string" },
                    "enabled": { "type": "boolean" },
                    "plugins_dir": { "type": "string" }
                },
                "required": ["id", "enabled"]
            }
        },
        {
            "name": "run_plugin",
            "description": "Run a plugin-contributed run configuration (for example flutter, python, typescript, go, cargo, cmake) headlessly in the project root. Pass placeholder values such as device or vm_service in values.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project": { "type": "string" },
                    "key": { "type": "string", "description": "Run configuration key from list_plugins." },
                    "plugin": { "type": "string", "description": "Optional plugin id when two plugins use the same key." },
                    "values": { "type": "object", "additionalProperties": { "type": "string" } },
                    "timeout_secs": { "type": "integer", "minimum": 1, "maximum": 600 },
                    "plugins_dir": { "type": "string" }
                },
                "required": ["project", "key"]
            }
        }
    ])
}

fn mcp_call_session(
    params: &serde_json::Value,
    session: Option<&Path>,
    token: Option<&str>,
) -> Result<serde_json::Value, (i32, String)> {
    let name = params
        .get("name")
        .and_then(|n| n.as_str())
        .ok_or((-32602, "missing tool name".to_string()))?;
    let arguments = params.get("arguments").cloned().unwrap_or_default();
    let (text, is_error) = match name {
        "workspace_sync" => {
            let project = mcp_project(&arguments)?;
            let text = match mcp_session_snapshot(&project, session, token)? {
                Some(snapshot) => format!(
                    "session {} ({} open document(s)):\n{}",
                    snapshot.info.pid,
                    snapshot.documents.len(),
                    snapshot
                        .documents
                        .iter()
                        .map(|(path, _)| path.as_str())
                        .collect::<Vec<_>>()
                        .join("\n")
                ),
                None => {
                    let model = rstudio::sync::sync_project(&project)
                        .map_err(|m| (-32603, format!("sync failed: {m}")))?;
                    model_summary(&project, &model)
                }
            };
            (text, false)
        }
        "inspect_problems" => {
            let project = mcp_project(&arguments)?;
            let findings = inspect_project(&project);
            let mut text = String::new();
            for (path, f) in &findings {
                text.push_str(&format!(
                    "{}:{}: {} [{}] {}\n",
                    path.display(),
                    f.line,
                    severity_name(f.severity),
                    f.rule,
                    f.message
                ));
            }
            text.push_str(&format!("{} finding(s)\n", findings.len()));
            (text, false)
        }
        "find_symbol" => (mcp_find_symbol(&arguments, session, token)?, false),
        "read_source" => (mcp_read_source(&arguments, session, token)?, false),
        "type_hierarchy" => (mcp_type_hierarchy(&arguments)?, false),
        "change_impact" => (mcp_change_impact(&arguments)?, false),
        "write_source" => (mcp_write_source(&arguments)?, false),
        "run_command" => mcp_run_command(&arguments)?,
        "list_plugins" => (mcp_list_plugins(&arguments)?, false),
        "plugin_catalog" => (mcp_plugin_catalog(&arguments)?, false),
        "search_plugins" => (mcp_search_plugins(&arguments)?, false),
        "install_plugin" => (mcp_install_plugin(&arguments)?, false),
        "set_plugin_enabled" => (mcp_set_plugin_enabled(&arguments)?, false),
        "run_plugin" => mcp_run_plugin(&arguments)?,
        other => return Err((-32602, format!("unknown tool: {other}"))),
    };
    Ok(serde_json::json!({
        "content": [ { "type": "text", "text": text } ],
        "isError": is_error
    }))
}

/// `write_source`: create or overwrite one file inside the project root.
fn mcp_write_source(arguments: &serde_json::Value) -> Result<String, (i32, String)> {
    let project = mcp_project(arguments)?;
    let root = std::fs::canonicalize(&project)
        .map_err(|error| (-32603, format!("could not resolve project root: {error}")))?;
    let requested = mcp_string(arguments, "path")?;
    if requested.trim().is_empty() {
        return Err((-32602, "path must not be empty".to_string()));
    }
    let content = mcp_string(arguments, "content")?;
    let candidate = if Path::new(&requested).is_absolute() {
        PathBuf::from(&requested)
    } else {
        root.join(&requested)
    };

    // Find the nearest existing path and verify it is inside the root before
    // creating anything. This catches `..` escapes and symlinks that leave the
    // project.
    let mut probe = candidate.clone();
    loop {
        if probe.exists() {
            break;
        }
        let Some(parent) = probe.parent() else {
            break;
        };
        if parent == probe {
            break;
        }
        probe = parent.to_path_buf();
    }
    let anchor = std::fs::canonicalize(&probe).map_err(|error| {
        (
            -32603,
            format!("could not resolve {}: {error}", probe.display()),
        )
    })?;
    if !anchor.starts_with(&root) {
        return Err((
            -32602,
            format!("path escapes the project root: {requested}"),
        ));
    }
    if candidate.is_dir() {
        return Err((-32602, format!("path is a directory: {requested}")));
    }
    let parent = candidate
        .parent()
        .ok_or((-32602, format!("path has no parent: {requested}")))?;
    if !parent.as_os_str().is_empty() {
        std::fs::create_dir_all(parent).map_err(|error| {
            (
                -32603,
                format!("could not create {}: {error}", parent.display()),
            )
        })?;
    }
    let canonical_parent = std::fs::canonicalize(parent).map_err(|error| {
        (
            -32603,
            format!("could not resolve {}: {error}", parent.display()),
        )
    })?;
    if !canonical_parent.starts_with(&root) {
        return Err((
            -32602,
            format!("path escapes the project root: {requested}"),
        ));
    }
    let file_name = candidate
        .file_name()
        .ok_or((-32602, format!("path has no file name: {requested}")))?;
    let target = canonical_parent.join(file_name);
    if target.is_dir() {
        return Err((-32602, format!("path is a directory: {requested}")));
    }
    std::fs::write(&target, content.as_bytes()).map_err(|error| {
        (
            -32603,
            format!("could not write {}: {error}", target.display()),
        )
    })?;
    let shown = target
        .strip_prefix(&root)
        .unwrap_or(&target)
        .display()
        .to_string()
        .replace('\\', "/");
    Ok(format!("wrote {} byte(s) to {shown}\n", content.len()))
}

/// `run_command`: run a direct or shell command in the project root.
fn mcp_run_command(arguments: &serde_json::Value) -> Result<(String, bool), (i32, String)> {
    let project = mcp_project(arguments)?;
    let timeout = mcp_timeout(arguments, 60)?;
    let has_argv = arguments.get("argv").is_some_and(|value| !value.is_null());
    let command_line = arguments.get("command").and_then(|value| value.as_str());
    if has_argv && command_line.is_some() {
        return Err((-32602, "pass either argv or command, not both".to_string()));
    }
    let (mut command, shown) = if has_argv {
        let items = arguments
            .get("argv")
            .and_then(|value| value.as_array())
            .ok_or((-32602, "argv must be an array of strings".to_string()))?;
        if items.is_empty() {
            return Err((-32602, "argv must not be empty".to_string()));
        }
        let mut parts = Vec::with_capacity(items.len());
        for item in items {
            parts.push(
                item.as_str()
                    .ok_or((-32602, "argv entries must be strings".to_string()))?
                    .to_string(),
            );
        }
        let command = rstudio::pluginlsp::command_for(&parts[0], &parts[1..]);
        (command, parts.join(" "))
    } else if let Some(line) = command_line {
        if line.trim().is_empty() {
            return Err((-32602, "command must not be empty".to_string()));
        }
        let command = if cfg!(windows) {
            let mut command = std::process::Command::new("cmd.exe");
            command.arg("/C").arg(line);
            command
        } else {
            let mut command = std::process::Command::new("sh");
            command.arg("-c").arg(line);
            command
        };
        (command, line.to_string())
    } else {
        return Err((-32602, "missing argv or command argument".to_string()));
    };
    let captured =
        run_captured(&mut command, &project, timeout).map_err(|message| (-32603, message))?;
    let failed = captured.timed_out || captured.code != Some(0);
    let text = format!("command: {shown}\n{}\n", captured.describe(timeout));
    Ok((text, failed))
}

/// Default plugin folder: `%APPDATA%\RustStudio\plugins`, or an explicit
/// `plugins_dir` argument for tests and other roots.
fn mcp_plugins_dir(arguments: &serde_json::Value) -> Result<PathBuf, (i32, String)> {
    if let Some(dir) = arguments
        .get("plugins_dir")
        .and_then(|value| value.as_str())
    {
        if dir.trim().is_empty() {
            return Err((-32602, "plugins_dir must not be empty".to_string()));
        }
        return std::path::absolute(PathBuf::from(dir))
            .map_err(|error| (-32602, format!("could not resolve plugins_dir: {error}")));
    }
    let base = std::env::var("APPDATA").map_err(|_| {
        (
            -32603,
            "APPDATA is not set, so there is no plugin folder; pass plugins_dir".to_string(),
        )
    })?;
    Ok(PathBuf::from(base).join("RustStudio").join("plugins"))
}

fn mcp_quote(part: &str) -> String {
    if part.is_empty() || part.chars().any(char::is_whitespace) {
        format!("\"{}\"", part.replace('"', "\\\""))
    } else {
        part.to_string()
    }
}

fn mcp_command_line(command: &str, args: &[String]) -> String {
    std::iter::once(command)
        .chain(args.iter().map(String::as_str))
        .map(mcp_quote)
        .collect::<Vec<_>>()
        .join(" ")
}

/// `list_plugins`: installed plugins, contributions and registry errors.
fn mcp_list_plugins(arguments: &serde_json::Value) -> Result<String, (i32, String)> {
    let dir = mcp_plugins_dir(arguments)?;
    let installed = rstudio::plugininstall::list(&dir);
    let mut out = String::new();
    out.push_str(&format!("plugin directory: {}\n", dir.display()));
    out.push_str(&format!(
        "installed: {}\n",
        rstudio::plugininstall::summary(&installed)
    ));
    for item in &installed {
        out.push_str(&format!(
            "{} {} {}\n",
            item.id,
            item.version,
            if item.enabled { "enabled" } else { "disabled" }
        ));
    }
    if !dir.is_dir() {
        out.push_str("registry: not loaded (plugin directory does not exist)\n");
        return Ok(out);
    }
    let mut registry = rstudio::pluginregistry::Registry::new();
    registry.load_dir(&dir);
    out.push_str(&format!("registry: {}\n", registry.summary()));
    for error in registry.errors() {
        out.push_str(&format!("error: {error}\n"));
    }
    for item in &installed {
        let Ok(text) = std::fs::read_to_string(item.dir.join("plugin.toml")) else {
            continue;
        };
        let Ok(manifest) = rstudio::pluginmanifest::parse(&text) else {
            continue;
        };
        out.push_str(&format!(
            "plugin {} - {} {} ({}):\n",
            manifest.id,
            manifest.name,
            manifest.version,
            if item.enabled { "enabled" } else { "disabled" }
        ));
        for lsp in &manifest.lsp {
            out.push_str(&format!(
                "  lsp {}: {}\n",
                lsp.language,
                mcp_command_line(&lsp.command, &lsp.args)
            ));
        }
        for dap in &manifest.dap {
            out.push_str(&format!(
                "  dap {}: {}\n",
                dap.language,
                mcp_command_line(&dap.command, &dap.args)
            ));
        }
        for run in &manifest.runs {
            let requires = if run.requires.is_empty() {
                String::new()
            } else {
                format!(" requires [{}]", run.requires.join(", "))
            };
            out.push_str(&format!(
                "  run {} (\"{}\"){}: {}\n",
                run.key, run.label, requires, run.command
            ));
        }
        for template in &manifest.templates {
            out.push_str(&format!(
                "  template {} (\"{}\"): {}\n",
                template.key, template.label, template.command
            ));
        }
        for window in &manifest.toolwindows {
            let requires = if window.requires.is_empty() {
                String::new()
            } else {
                format!(" requires [{}]", window.requires.join(", "))
            };
            out.push_str(&format!(
                "  toolwindow {} (\"{}\"){}: {}\n",
                window.key, window.label, requires, window.command
            ));
        }
        for command in &manifest.commands {
            out.push_str(&format!(
                "  command {} (\"{}\"): {}\n",
                command.key, command.label, command.command
            ));
        }
        for (extension, language) in &manifest.filetypes {
            out.push_str(&format!("  filetype .{extension} -> {language}\n"));
        }
        for setting in &manifest.settings {
            out.push_str(&format!(
                "  setting {} ({}): default \"{}\"\n",
                setting.key,
                setting.kind.name(),
                setting.default
            ));
        }
        for grammar in &manifest.grammars {
            out.push_str(&format!(
                "  grammar {} (comment {}): {} keyword(s)\n",
                grammar.language,
                grammar.comment.name(),
                grammar.keywords.len()
            ));
        }
    }
    Ok(out)
}

/// `search_plugins`: marketplace search with installed state.
fn mcp_search_plugins(arguments: &serde_json::Value) -> Result<String, (i32, String)> {
    let dir = mcp_plugins_dir(arguments)?;
    let installed: Vec<String> = rstudio::plugininstall::list(&dir)
        .into_iter()
        .map(|item| item.id)
        .collect();
    let query = arguments
        .get("query")
        .and_then(|value| value.as_str())
        .unwrap_or_default();
    let entries = rstudio::marketplace::load_default();
    let hits = rstudio::marketplace::search(&entries, query);
    let mut out = String::new();
    out.push_str(&format!("{} match(es) for \"{query}\"\n", hits.len()));
    for entry in hits {
        let state = if installed.iter().any(|id| id == &entry.id) {
            "installed"
        } else {
            "not installed"
        };
        out.push_str(&format!(
            "{} - {} ({} {}) [{}]: {}\n",
            entry.id, entry.name, entry.publisher, entry.version, state, entry.description
        ));
        if !entry.tags.is_empty() {
            out.push_str(&format!("  tags: {}\n", entry.tags.join(", ")));
        }
    }
    Ok(out)
}

/// `plugin_catalog`: built-in catalog entries with install and server state.
fn mcp_plugin_catalog(arguments: &serde_json::Value) -> Result<String, (i32, String)> {
    let dir = mcp_plugins_dir(arguments)?;
    let installed: Vec<String> = rstudio::plugininstall::list(&dir)
        .into_iter()
        .map(|item| item.id)
        .collect();
    let mut out = String::new();
    for entry in rstudio::plugincatalog::entries() {
        let state = if installed.iter().any(|id| id == entry.id) {
            "installed"
        } else {
            "not installed"
        };
        let server = if rstudio::plugincatalog::server_available(entry) {
            format!("{} on PATH", entry.server)
        } else {
            format!("{} missing - {}", entry.server, entry.hint)
        };
        out.push_str(&format!(
            "{} - {} ({}) [{}]: {}\n",
            entry.id, entry.name, entry.language, state, server
        ));
    }
    Ok(out)
}

/// `install_plugin`: install one built-in catalog manifest.
fn mcp_install_plugin(arguments: &serde_json::Value) -> Result<String, (i32, String)> {
    let id = mcp_string(arguments, "id")?;
    let dir = mcp_plugins_dir(arguments)?;
    let entry = rstudio::plugincatalog::entry(&id)
        .ok_or((-32602, format!("unknown catalog plugin: {id}")))?;
    let target = dir.join(entry.id);
    let manifest_path = target.join("plugin.toml");
    if manifest_path.exists() {
        return Err((-32603, format!("{} is already installed.", entry.name)));
    }
    std::fs::create_dir_all(&target).map_err(|error| {
        (
            -32603,
            format!("could not create {}: {error}", target.display()),
        )
    })?;
    std::fs::write(&manifest_path, entry.manifest).map_err(|error| {
        (
            -32603,
            format!("could not write {}: {error}", manifest_path.display()),
        )
    })?;
    Ok(format!("Installed {} ({}).\n", entry.name, entry.id))
}

/// `set_plugin_enabled`: toggle the `disabled` marker of an installed plugin.
fn mcp_set_plugin_enabled(arguments: &serde_json::Value) -> Result<String, (i32, String)> {
    let id = mcp_string(arguments, "id")?;
    let enabled = arguments
        .get("enabled")
        .and_then(|value| value.as_bool())
        .ok_or((
            -32602,
            "missing enabled argument (true or false)".to_string(),
        ))?;
    let dir = mcp_plugins_dir(arguments)?;
    rstudio::plugininstall::set_enabled(&dir, &id, enabled).map_err(|message| (-32603, message))?;
    Ok(format!(
        "{} plugin '{}'.\n",
        if enabled { "Enabled" } else { "Disabled" },
        id
    ))
}

/// `run_plugin`: run a plugin-contributed run configuration headlessly.
fn mcp_run_plugin(arguments: &serde_json::Value) -> Result<(String, bool), (i32, String)> {
    let project = mcp_project(arguments)?;
    let key = mcp_string(arguments, "key")?;
    let plugin = arguments
        .get("plugin")
        .and_then(|value| value.as_str())
        .map(str::to_string);
    let dir = mcp_plugins_dir(arguments)?;
    if !dir.is_dir() {
        return Err((
            -32603,
            format!("plugin directory does not exist: {}", dir.display()),
        ));
    }
    let mut registry = rstudio::pluginregistry::Registry::new();
    registry.load_dir(&dir);
    let matches: Vec<_> = registry
        .runs
        .iter()
        .filter(|run| run.key == key && plugin.as_deref().is_none_or(|wanted| run.plugin == wanted))
        .cloned()
        .collect();
    let run = match matches.len() {
        0 => {
            let available = registry
                .runs
                .iter()
                .map(|run| format!("{}:{}", run.plugin, run.key))
                .collect::<Vec<_>>()
                .join(", ");
            return Err((
                -32602,
                format!("no run configuration '{key}'; available: {available}"),
            ));
        }
        1 => matches[0].clone(),
        _ => {
            let available = matches
                .iter()
                .map(|run| format!("{}:{}", run.plugin, run.key))
                .collect::<Vec<_>>()
                .join(", ");
            return Err((
                -32602,
                format!("run configuration '{key}' is ambiguous; pass plugin ({available})"),
            ));
        }
    };
    let mut values: Vec<(String, String)> =
        vec![("project".to_string(), project.display().to_string())];
    if let Some(object) = arguments.get("values") {
        let map = object
            .as_object()
            .ok_or((-32602, "values must be an object of strings".to_string()))?;
        for (name, value) in map {
            let value = value
                .as_str()
                .ok_or((-32602, format!("values.{name} must be a string")))?;
            if let Some(slot) = values.iter_mut().find(|(known, _)| known == name) {
                slot.1 = value.to_string();
            } else {
                values.push((name.clone(), value.to_string()));
            }
        }
    }
    for requirement in &run.requires {
        let available = values
            .iter()
            .find(|(name, _)| name == requirement)
            .is_some_and(|(_, value)| !value.is_empty());
        if !available {
            let help = match requirement.as_str() {
                "device" => "pass values.device (or select a device in the GUI)",
                "vm_service" => "pass values.vm_service (the Dart VM service URI)",
                _ => "pass it in values",
            };
            return Err((
                -32602,
                format!("{} needs '{}': {help}", run.label, requirement),
            ));
        }
    }
    let borrowed: Vec<(&str, &str)> = values
        .iter()
        .map(|(name, value)| (name.as_str(), value.as_str()))
        .collect();
    let expanded = rstudio::pluginrun::expand(&run.command, &borrowed).map_err(|message| {
        (
            -32602,
            format!("{}: {message} (pass placeholders in values)", run.label),
        )
    })?;
    let (program, args) =
        rstudio::pluginrun::parts(&run.command, &borrowed).map_err(|message| (-32602, message))?;
    let timeout = mcp_timeout(arguments, 60)?;
    let mut command = rstudio::pluginlsp::command_for(&program, &args);
    let captured =
        run_captured(&mut command, &project, timeout).map_err(|message| (-32603, message))?;
    let failed = captured.timed_out || captured.code != Some(0);
    let text = format!(
        "plugin: {}\nrun: {} ({})\ncommand: {expanded}\n{}\n",
        run.plugin,
        run.key,
        run.label,
        captured.describe(timeout)
    );
    Ok((text, failed))
}

/// Parse `timeout_secs` (1..=600) with a default.
fn mcp_timeout(
    arguments: &serde_json::Value,
    default_secs: u64,
) -> Result<Duration, (i32, String)> {
    let secs = match arguments.get("timeout_secs") {
        None | Some(serde_json::Value::Null) => default_secs,
        Some(value) => value.as_u64().ok_or((
            -32602,
            "timeout_secs must be a positive integer".to_string(),
        ))?,
    };
    if secs == 0 || secs > 600 {
        return Err((-32602, "timeout_secs must be between 1 and 600".to_string()));
    }
    Ok(Duration::from_secs(secs))
}

const MCP_OUTPUT_LIMIT: usize = 64 * 1024;

/// Output bytes rendered with CRLF folded to LF and bounded so one command
/// cannot flood a client's context.
fn mcp_output_text(bytes: &[u8]) -> String {
    let text = String::from_utf8_lossy(bytes).replace("\r\n", "\n");
    if text.len() <= MCP_OUTPUT_LIMIT {
        return text.trim_end_matches('\n').to_string();
    }
    let mut end = MCP_OUTPUT_LIMIT;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    format!(
        "{}\n... truncated ({} bytes total)",
        &text[..end],
        bytes.len()
    )
}

struct McpCaptured {
    code: Option<i32>,
    stdout: String,
    stderr: String,
    timed_out: bool,
}

impl McpCaptured {
    fn describe(&self, timeout: Duration) -> String {
        let status = if self.timed_out {
            format!("timed out after {}s", timeout.as_secs())
        } else {
            match self.code {
                Some(code) => format!("exit code: {code}"),
                None => "terminated without an exit code".to_string(),
            }
        };
        let stream = |label: &str, text: &str| {
            if text.trim().is_empty() {
                format!("--- {label} ---\n(empty)")
            } else {
                format!("--- {label} ---\n{text}")
            }
        };
        format!(
            "{status}\n{}\n{}",
            stream("stdout", &self.stdout),
            stream("stderr", &self.stderr)
        )
    }
}

/// Run one hidden child in `cwd`, capture bounded stdout/stderr and kill the
/// process tree when the timeout expires.
fn run_captured(
    command: &mut std::process::Command,
    cwd: &Path,
    timeout: Duration,
) -> Result<McpCaptured, String> {
    use std::io::Read;
    use std::process::Stdio;

    command
        .current_dir(cwd)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    rstudio::processext::hide_window(command);
    let mut child = command
        .spawn()
        .map_err(|error| format!("could not start command: {error}"))?;
    let out_pipe = child.stdout.take().map(|mut pipe| {
        std::thread::spawn(move || {
            let mut bytes = Vec::new();
            let _ = pipe.read_to_end(&mut bytes);
            bytes
        })
    });
    let err_pipe = child.stderr.take().map(|mut pipe| {
        std::thread::spawn(move || {
            let mut bytes = Vec::new();
            let _ = pipe.read_to_end(&mut bytes);
            bytes
        })
    });
    let deadline = Instant::now() + timeout;
    let mut status = None;
    let mut timed_out = false;
    loop {
        match child.try_wait() {
            Ok(Some(finished)) => {
                status = Some(finished);
                break;
            }
            Ok(None) => {}
            Err(error) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(format!("could not wait for command: {error}"));
            }
        }
        if Instant::now() >= deadline {
            timed_out = true;
            break;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    if timed_out {
        kill_process_tree(&mut child);
        let _ = child.wait();
    }
    let stdout = out_pipe
        .and_then(|handle| handle.join().ok())
        .unwrap_or_default();
    let stderr = err_pipe
        .and_then(|handle| handle.join().ok())
        .unwrap_or_default();
    Ok(McpCaptured {
        code: status.and_then(|finished| finished.code()),
        stdout: mcp_output_text(&stdout),
        stderr: mcp_output_text(&stderr),
        timed_out,
    })
}

fn kill_process_tree(child: &mut std::process::Child) {
    #[cfg(windows)]
    {
        let pid = child.id().to_string();
        let mut kill = std::process::Command::new("taskkill");
        kill.args(["/PID", &pid, "/T", "/F"])
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null());
        rstudio::processext::hide_window(&mut kill);
        let _ = kill.status();
    }
    let _ = child.kill();
}

/// The validated project root argument shared by every MCP tool.
fn mcp_project(arguments: &serde_json::Value) -> Result<PathBuf, (i32, String)> {
    let project = arguments
        .get("project")
        .and_then(|p| p.as_str())
        .map(PathBuf::from)
        .ok_or((-32602, "missing project argument".to_string()))?;
    resolve_project(&project).map_err(|message| (-32602, message))
}

/// The live session snapshot for `project`, when a session was requested.
///
/// `Missing` means no session is publishing there, so the caller falls back
/// to disk. A wrong token, a stale heartbeat or an outside root is an error:
/// silently using the disk would hide that the live state was not trusted.
fn mcp_session_snapshot(
    project: &Path,
    session: Option<&Path>,
    token: Option<&str>,
) -> Result<Option<rstudio::sessionbridge::Snapshot>, (i32, String)> {
    let Some(dir) = session else {
        return Ok(None);
    };
    let token = token.ok_or((-32602, "missing --token for --session".to_string()))?;
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_millis() as u64)
        .unwrap_or(0);
    match rstudio::sessionbridge::read_snapshot(
        dir,
        token,
        &project.display().to_string(),
        now,
        30_000,
    ) {
        Ok(snapshot) => Ok(Some(snapshot)),
        Err(rstudio::sessionbridge::Denial::Missing) => Ok(None),
        Err(denial) => Err((-32603, format!("session: {denial}"))),
    }
}

/// Project sources with the live session's unsaved buffers winning.
fn mcp_sources(
    project: &Path,
    session: Option<&Path>,
    token: Option<&str>,
) -> Result<Vec<(String, String)>, (i32, String)> {
    let mut files = project_sources(project);
    let Some(snapshot) = mcp_session_snapshot(project, session, token)? else {
        return Ok(files);
    };
    for (path, text) in snapshot.documents {
        let normalized = path.replace('\\', "/");
        match files
            .iter_mut()
            .find(|(known, _)| known.replace('\\', "/").eq_ignore_ascii_case(&normalized))
        {
            Some((_, slot)) => *slot = text,
            None => files.push((path, text)),
        }
    }
    Ok(files)
}

/// A required string argument.
fn mcp_string(arguments: &serde_json::Value, key: &str) -> Result<String, (i32, String)> {
    arguments
        .get(key)
        .and_then(|value| value.as_str())
        .map(str::to_string)
        .ok_or((-32602, format!("missing {key} argument")))
}

/// Every source file under `project` as `(path, text)`, read-only.
fn project_sources(project: &Path) -> Vec<(String, String)> {
    let mut paths = Vec::new();
    collect_sources(project, &mut paths);
    paths
        .into_iter()
        .filter_map(|path| {
            let bytes = std::fs::read(&path).ok()?;
            Some((
                path.display().to_string(),
                String::from_utf8_lossy(&bytes).into_owned(),
            ))
        })
        .collect()
}

/// `find_symbol`: best project-index matches as `name [kind] path:line`.
fn mcp_find_symbol(
    arguments: &serde_json::Value,
    session: Option<&Path>,
    token: Option<&str>,
) -> Result<String, (i32, String)> {
    let project = mcp_project(arguments)?;
    let query = mcp_string(arguments, "query")?;
    let files = mcp_sources(&project, session, token)?;
    let borrowed: Vec<(String, &str)> = files
        .iter()
        .map(|(path, text)| (path.clone(), text.as_str()))
        .collect();
    let index = rstudio::project_index::ProjectIndex::build(&borrowed);
    let matches = index.query(&query);

    let mut out = String::new();
    for entry in matches.iter().take(50) {
        out.push_str(&format!(
            "{} [{}] {}:{}\n",
            entry.name, entry.suffix, entry.path, entry.line
        ));
    }
    if matches.is_empty() {
        out.push_str(&format!("no symbol matching {query}\n"));
    } else if matches.len() > 50 {
        out.push_str(&format!("... {} more\n", matches.len() - 50));
    }
    Ok(out)
}

/// `read_source`: numbered lines around a 1-based line, inside the project root.
fn mcp_read_source(
    arguments: &serde_json::Value,
    session: Option<&Path>,
    token: Option<&str>,
) -> Result<String, (i32, String)> {
    let project = mcp_project(arguments)?;
    let requested = mcp_string(arguments, "path")?;
    let line = arguments
        .get("line")
        .and_then(|value| value.as_u64())
        .ok_or((-32602, "missing line argument".to_string()))?;
    let line = usize::try_from(line).map_err(|_| (-32602, "line is too large".to_string()))?;
    if line == 0 {
        return Err((-32602, "line must be 1 or greater".to_string()));
    }
    let context = arguments
        .get("context")
        .and_then(|value| value.as_u64())
        .unwrap_or(3)
        .min(1000) as usize;

    let files = mcp_sources(&project, session, token)?;
    let root = std::fs::canonicalize(&project)
        .map_err(|e| (-32603, format!("could not resolve project root: {e}")))?;
    let candidate = if Path::new(&requested).is_absolute() {
        PathBuf::from(&requested)
    } else {
        project.join(&requested)
    };
    let normalized = candidate.display().to_string().replace('\\', "/");
    let resolved = std::fs::canonicalize(&candidate);
    if let Ok(resolved) = &resolved {
        if !resolved.starts_with(&root) {
            return Err((
                -32602,
                format!("path escapes the project root: {requested}"),
            ));
        }
    }
    // A live session's unsaved text wins over the (possibly older) disk file.
    let text = files
        .iter()
        .find(|(path, _)| path.replace('\\', "/").eq_ignore_ascii_case(&normalized))
        .map(|(_, text)| text.clone())
        .or_else(|| {
            resolved
                .ok()
                .and_then(|path| std::fs::read_to_string(path).ok())
        })
        .ok_or_else(|| (-32603, format!("could not read {requested}")))?;

    let lines: Vec<&str> = text.lines().collect();
    if line > lines.len() {
        return Err((
            -32602,
            format!(
                "line {line} is past the end of {requested} ({} lines)",
                lines.len()
            ),
        ));
    }
    let start = line.saturating_sub(context).max(1);
    let end = line.saturating_add(context).min(lines.len());
    let shown = candidate
        .strip_prefix(&root)
        .unwrap_or(&candidate)
        .display()
        .to_string()
        .replace('\\', "/");

    let mut out = format!("{shown}:{line} (lines {start}-{end} of {})\n", lines.len());
    for (index, content) in lines
        .iter()
        .enumerate()
        .skip(start - 1)
        .take(end - start + 1)
    {
        out.push_str(&format!("{}: {content}\n", index + 1));
    }
    Ok(out)
}

/// `type_hierarchy`: parsed type declarations as a summary plus tree nodes.
fn mcp_type_hierarchy(arguments: &serde_json::Value) -> Result<String, (i32, String)> {
    let project = mcp_project(arguments)?;
    let wanted = mcp_string(arguments, "type")?;
    let files = project_sources(&project);
    let mut declarations = Vec::new();
    for (path, text) in &files {
        declarations.extend(rstudio::typehierarchy::parse_declarations(path, text));
    }

    let mut out = rstudio::typehierarchy::summary(&declarations, &wanted);
    for node in rstudio::typehierarchy::tree(&declarations, &wanted) {
        out.push('\n');
        out.push_str(&"  ".repeat(node.depth));
        out.push_str(&node.name);
        if let Some(parent) = &node.parent {
            out.push_str(&format!(" <- {parent}"));
        }
    }
    Ok(out)
}

/// `change_impact`: impact summary plus every dependent reference.
fn mcp_change_impact(arguments: &serde_json::Value) -> Result<String, (i32, String)> {
    let project = mcp_project(arguments)?;
    let symbol = mcp_string(arguments, "symbol")?;
    let owned = project_sources(&project);
    let files: Vec<(String, &str)> = owned
        .iter()
        .map(|(path, text)| (path.clone(), text.as_str()))
        .collect();
    let impact = rstudio::impact::analyze(&files, &symbol, None);

    let mut out = impact.summary();
    for reference in &impact.references {
        out.push_str(&format!(
            "\n{}:{} [{}] {}",
            reference.path, reference.line, reference.kind, reference.text
        ));
    }
    if !impact.tests.is_empty() {
        out.push_str(&format!("\ntests: {}", impact.tests.join(", ")));
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// Fresh project directory under the system temp folder.
    fn temp_project(label: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("rstudio-mcp-{}-{label}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn text_of(result: &serde_json::Value) -> &str {
        result["content"][0]["text"].as_str().unwrap()
    }

    #[test]
    fn read_source_returns_a_numbered_window() {
        let project = temp_project("read-window");
        let file = project.join("src").join("Main.kt");
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(&file, "a\nb\nc\nd\ne\n").unwrap();

        let result = mcp_call(&json!({
            "name": "read_source",
            "arguments": {
                "project": project.display().to_string(),
                "path": "src/Main.kt",
                "line": 3,
                "context": 1
            }
        }))
        .unwrap();
        let text = text_of(&result);
        assert!(text.contains("src/Main.kt:3"), "{text}");
        assert!(text.contains("2: b"), "{text}");
        assert!(text.contains("3: c"), "{text}");
        assert!(text.contains("4: d"), "{text}");
        assert!(!text.contains("1: a"), "{text}");
        assert!(!text.contains("5: e"), "{text}");

        let _ = std::fs::remove_dir_all(&project);
    }

    #[test]
    fn read_source_refuses_paths_outside_the_project() {
        let project = temp_project("read-scope");
        let outside = project
            .parent()
            .unwrap()
            .join(format!("outside-{}.txt", std::process::id()));
        std::fs::write(&outside, "secret\n").unwrap();

        let relative = mcp_call(&json!({
            "name": "read_source",
            "arguments": {
                "project": project.display().to_string(),
                "path": format!("../{}", outside.file_name().unwrap().to_string_lossy()),
                "line": 1
            }
        }))
        .unwrap_err();
        assert_eq!(relative.0, -32602);
        assert!(relative.1.contains("escapes"), "{relative:?}");

        let absolute = mcp_call(&json!({
            "name": "read_source",
            "arguments": {
                "project": project.display().to_string(),
                "path": outside.display().to_string(),
                "line": 1
            }
        }))
        .unwrap_err();
        assert_eq!(absolute.0, -32602);

        let _ = std::fs::remove_file(&outside);
        let _ = std::fs::remove_dir_all(&project);
    }

    #[test]
    fn read_source_rejects_bad_lines_and_missing_arguments() {
        let project = temp_project("read-lines");
        std::fs::write(project.join("one.txt"), "only\n").unwrap();

        for line in [0, 2] {
            let error = mcp_call(&json!({
                "name": "read_source",
                "arguments": {
                    "project": project.display().to_string(),
                    "path": "one.txt",
                    "line": line
                }
            }))
            .unwrap_err();
            assert_eq!(error.0, -32602, "{error:?}");
        }

        let error = mcp_call(&json!({
            "name": "read_source",
            "arguments": { "project": project.display().to_string(), "path": "one.txt" }
        }))
        .unwrap_err();
        assert_eq!(error.0, -32602);

        let _ = std::fs::remove_dir_all(&project);
    }

    #[test]
    fn unknown_tool_and_missing_project_are_bad_arguments() {
        let error = mcp_call(&json!({"name": "nope", "arguments": {}})).unwrap_err();
        assert_eq!(error.0, -32602);
        assert!(error.1.contains("unknown tool"), "{error:?}");

        let error =
            mcp_call(&json!({"name": "find_symbol", "arguments": {"query": "Foo"}})).unwrap_err();
        assert_eq!(error.0, -32602);
        assert!(error.1.contains("project"), "{error:?}");
    }

    #[test]
    fn missing_project_directory_is_a_bad_argument() {
        let missing = std::env::temp_dir().join("rstudio-mcp-does-not-exist");
        let error = mcp_call(&json!({
            "name": "find_symbol",
            "arguments": { "project": missing.display().to_string(), "query": "Foo" }
        }))
        .unwrap_err();
        assert_eq!(error.0, -32602);
        assert!(error.1.contains("does not exist"), "{error:?}");
    }

    #[test]
    fn find_symbol_returns_indexed_declarations() {
        let project = temp_project("find-symbol");
        std::fs::write(
            project.join("App.kt"),
            "package demo\nclass Foo\nfun bar() {}\n",
        )
        .unwrap();

        let result = mcp_call(&json!({
            "name": "find_symbol",
            "arguments": { "project": project.display().to_string(), "query": "Foo" }
        }))
        .unwrap();
        let text = text_of(&result);
        assert!(text.contains("Foo [class]"), "{text}");
        assert!(text.contains("App.kt:2"), "{text}");

        let _ = std::fs::remove_dir_all(&project);
    }

    #[test]
    fn type_hierarchy_returns_the_tree_summary() {
        let project = temp_project("type-hierarchy");
        std::fs::write(
            project.join("Types.kt"),
            "open class Base\nclass Child : Base()\n",
        )
        .unwrap();

        let result = mcp_call(&json!({
            "name": "type_hierarchy",
            "arguments": { "project": project.display().to_string(), "type": "Base" }
        }))
        .unwrap();
        let text = text_of(&result);
        assert!(
            text.contains("Base: 0 supertype(s), 1 subtype(s)"),
            "{text}"
        );
        assert!(text.contains("Child"), "{text}");

        let _ = std::fs::remove_dir_all(&project);
    }

    #[test]
    fn change_impact_lists_dependents() {
        let project = temp_project("change-impact");
        std::fs::write(project.join("A.kt"), "class Foo\n").unwrap();
        std::fs::write(project.join("B.kt"), "val x = Foo()\n").unwrap();

        let result = mcp_call(&json!({
            "name": "change_impact",
            "arguments": { "project": project.display().to_string(), "symbol": "Foo" }
        }))
        .unwrap();
        let text = text_of(&result);
        assert!(text.contains("Foo:"), "{text}");
        assert!(text.contains("B.kt"), "{text}");
        assert!(text.contains("[reference]"), "{text}");

        let _ = std::fs::remove_dir_all(&project);
    }

    #[test]
    fn profile_requires_the_memory_flag() {
        let project = temp_project("profile-flag");
        let dir = project.display().to_string();

        let error = match parse_args(vec![
            "profile".to_string(),
            "--project".to_string(),
            dir.clone(),
            "--file".to_string(),
            "dump.hprof".to_string(),
        ]) {
            Err(message) => message,
            Ok(_) => panic!("profile without --memory must be a usage error"),
        };
        assert!(error.contains("--memory"), "{error}");

        let command = parse_args(vec![
            "profile".to_string(),
            "--project".to_string(),
            dir,
            "--memory".to_string(),
            "--file".to_string(),
            "dump.hprof".to_string(),
        ])
        .expect("profile with --memory parses");
        assert!(matches!(command, Command::Profile { file: Some(_), .. }));

        let _ = std::fs::remove_dir_all(&project);
    }

    /// A deploy that cannot get a device is an environment problem (3), not a
    /// failed step (1).
    #[cfg(windows)]
    #[test]
    fn missing_device_is_an_environment_exit() {
        let project = temp_project("deploy-no-device");
        let output = project.join("app/build/outputs/apk/free/debug");
        std::fs::create_dir_all(&output).unwrap();
        std::fs::write(
            output.join("output-metadata.json"),
            r#"{"version":3,"artifactType":{"type":"APK","kind":"Directory"},"applicationId":"dev.rstudio.fixture.free","variantName":"freeDebug","elements":[{"type":"SINGLE","filters":[],"outputFile":"app-free-debug.apk"}]}"#,
        )
        .unwrap();
        std::fs::write(output.join("app-free-debug.apk"), "fake").unwrap();
        std::fs::write(project.join("gradlew.bat"), "@echo off\r\nexit /b 0\r\n").unwrap();
        // An adb stand-in that lists no attached devices.
        let adb = project.join("noadb.bat");
        std::fs::write(
            &adb,
            "@echo off\r\necho List of devices attached\r\nexit /b 0\r\n",
        )
        .unwrap();

        let code = run_deploy(RunArgs {
            project: project.clone(),
            task: ":app:assembleFreeDebug".to_string(),
            module_dir: None,
            device: None,
            adb: Some(adb),
            offline: false,
            rerun: false,
        });
        assert_eq!(code, 3);

        let _ = std::fs::remove_dir_all(&project);
    }

    #[test]
    fn write_source_creates_nested_files_and_refuses_escapes() {
        let project = temp_project("write-source");
        let result = mcp_call(&json!({
            "name": "write_source",
            "arguments": {
                "project": project.display().to_string(),
                "path": "lib/main.py",
                "content": "print('hello')\n"
            }
        }))
        .unwrap();
        assert!(text_of(&result).contains("lib/main.py"), "{result}");
        assert_eq!(
            std::fs::read_to_string(project.join("lib").join("main.py")).unwrap(),
            "print('hello')\n"
        );

        let outside = mcp_call(&json!({
            "name": "write_source",
            "arguments": {
                "project": project.display().to_string(),
                "path": "../escape-mcp.txt",
                "content": "no"
            }
        }))
        .unwrap_err();
        assert_eq!(outside.0, -32602);
        assert!(outside.1.contains("escapes"), "{outside:?}");
        assert!(!project.parent().unwrap().join("escape-mcp.txt").exists());

        std::fs::create_dir_all(project.join("folder")).unwrap();
        let directory = mcp_call(&json!({
            "name": "write_source",
            "arguments": {
                "project": project.display().to_string(),
                "path": "folder",
                "content": "no"
            }
        }))
        .unwrap_err();
        assert_eq!(directory.0, -32602);
        assert!(directory.1.contains("directory"), "{directory:?}");

        let _ = std::fs::remove_dir_all(&project);
    }

    #[cfg(windows)]
    #[test]
    fn run_command_captures_output_and_failure() {
        let project = temp_project("run-command");
        let ok = mcp_call(&json!({
            "name": "run_command",
            "arguments": {
                "project": project.display().to_string(),
                "argv": ["cmd", "/C", "echo mcp-command-ok"]
            }
        }))
        .unwrap();
        assert_eq!(ok["isError"], false, "{ok}");
        assert!(text_of(&ok).contains("mcp-command-ok"), "{ok}");
        assert!(text_of(&ok).contains("exit code: 0"), "{ok}");

        let shell = mcp_call(&json!({
            "name": "run_command",
            "arguments": {
                "project": project.display().to_string(),
                "command": "echo mcp-shell-ok"
            }
        }))
        .unwrap();
        assert!(text_of(&shell).contains("mcp-shell-ok"), "{shell}");

        let failed = mcp_call(&json!({
            "name": "run_command",
            "arguments": {
                "project": project.display().to_string(),
                "argv": ["cmd", "/C", "exit 3"]
            }
        }))
        .unwrap();
        assert_eq!(failed["isError"], true, "{failed}");
        assert!(text_of(&failed).contains("exit code: 3"), "{failed}");

        let timeout = mcp_call(&json!({
            "name": "run_command",
            "arguments": {
                "project": project.display().to_string(),
                "argv": ["cmd", "/C", "ping", "-n", "4", "127.0.0.1"],
                "timeout_secs": 1
            }
        }))
        .unwrap();
        assert_eq!(timeout["isError"], true, "{timeout}");
        assert!(
            text_of(&timeout).contains("timed out after 1s"),
            "{timeout}"
        );

        let _ = std::fs::remove_dir_all(&project);
    }

    #[cfg(windows)]
    #[test]
    fn plugin_tools_list_install_toggle_and_run() {
        let project = temp_project("plugin-tools-project");
        let root = temp_project("plugin-tools-plugins");
        let echo = root.join("echo-plugin");
        std::fs::create_dir_all(&echo).unwrap();
        std::fs::write(
            echo.join("plugin.toml"),
            "id = \"echo-plugin\"\nname = \"Echo\"\nversion = \"0.1.0\"\napi = 305\n\
             [contributes.run.echo]\nlabel = \"Echo\"\ncommand = \"cmd /C echo plugin-run-ok\"\n\
             [contributes.filetypes]\nfoo = \"foo\"\n",
        )
        .unwrap();
        let plugins_dir = root.display().to_string();

        let listed = mcp_call(&json!({
            "name": "list_plugins",
            "arguments": { "plugins_dir": plugins_dir }
        }))
        .unwrap();
        let text = text_of(&listed);
        assert!(text.contains("echo-plugin"), "{text}");
        assert!(text.contains("run echo"), "{text}");
        assert!(text.contains("filetype .foo -> foo"), "{text}");

        let installed = mcp_call(&json!({
            "name": "install_plugin",
            "arguments": { "id": "python-lsp", "plugins_dir": plugins_dir }
        }))
        .unwrap();
        assert!(text_of(&installed).contains("Python"), "{installed}");
        assert!(root.join("python-lsp").join("plugin.toml").is_file());

        let catalog = mcp_call(&json!({
            "name": "plugin_catalog",
            "arguments": { "plugins_dir": plugins_dir }
        }))
        .unwrap();
        let catalog_text = text_of(&catalog);
        assert!(catalog_text.contains("python-lsp"), "{catalog_text}");
        assert!(catalog_text.contains("[installed]"), "{catalog_text}");

        let disabled = mcp_call(&json!({
            "name": "set_plugin_enabled",
            "arguments": { "id": "echo-plugin", "enabled": false, "plugins_dir": plugins_dir }
        }))
        .unwrap();
        assert!(text_of(&disabled).contains("Disabled"), "{disabled}");
        assert!(echo.join("disabled").is_file());
        let relisted = mcp_call(&json!({
            "name": "list_plugins",
            "arguments": { "plugins_dir": plugins_dir }
        }))
        .unwrap();
        assert!(
            text_of(&relisted).contains("echo-plugin 0.1.0 disabled"),
            "{relisted}"
        );

        let enabled = mcp_call(&json!({
            "name": "set_plugin_enabled",
            "arguments": { "id": "echo-plugin", "enabled": true, "plugins_dir": plugins_dir }
        }))
        .unwrap();
        assert!(text_of(&enabled).contains("Enabled"), "{enabled}");
        assert!(!echo.join("disabled").exists());

        let ran = mcp_call(&json!({
            "name": "run_plugin",
            "arguments": {
                "project": project.display().to_string(),
                "key": "echo",
                "plugins_dir": plugins_dir
            }
        }))
        .unwrap();
        let run_text = text_of(&ran);
        assert_eq!(ran["isError"], false, "{ran}");
        assert!(run_text.contains("plugin-run-ok"), "{run_text}");
        assert!(run_text.contains("exit code: 0"), "{run_text}");

        let _ = std::fs::remove_dir_all(&project);
        let _ = std::fs::remove_dir_all(&root);
    }
}
