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
//! `mcp` serves the same read-only operations over MCP stdio.

use rstudio::build;

use rstudio::adb;
use rstudio::apk;
use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};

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
    Sync { project: PathBuf, json: bool },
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
    Mcp,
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
    let mut offline = false;
    let mut rerun = false;
    let mut json = false;

    let mut iter = raw.into_iter();
    while let Some(arg) = iter.next() {
        match arg.as_str() {
            "run" | "open" | "sync" | "build" | "test" | "inspect" | "dependencies"
            | "profile" | "mcp" => {
                if command.is_some() {
                    return Err(format!("unexpected second command `{arg}`"));
                }
                command = Some(arg);
            }
            "--offline" => offline = true,
            "--rerun" => rerun = true,
            "--json" => json = true,
            "--graph" | "--problems" | "--memory" => {}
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
        "profile" => Ok(Command::Profile {
            project: need_project()?,
            file,
        }),
        _ => Ok(Command::Mcp),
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
        Command::Mcp => mcp_server(),
    };
    std::process::exit(code);
}

/// Validate and absolutise `--project`.
fn resolve_project(dir: &Path) -> Result<PathBuf, String> {
    if !dir.is_dir() {
        return Err(format!("project directory does not exist: {}", dir.display()));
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
            return 1;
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
        out.push_str(&format!("libraries: {}\n", model.library_modules.join(", ")));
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
                value["dependencies"] = serde_json::json!(
                    report
                        .dependencies
                        .iter()
                        .map(|dependency| serde_json::json!({
                            "owner": &dependency.owner,
                            "target": &dependency.target,
                            "project": dependency.project,
                            "label": dependency.label(),
                        }))
                        .collect::<Vec<_>>()
                );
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
                eprintln!("rstudio: unknown variant `{name}`; known: {}", known.join(", "));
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
            for line in failure.tail.iter().rev().take(20).collect::<Vec<_>>().iter().rev() {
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

/// Minimal MCP stdio server exposing the read-only headless operations.
fn mcp_server() -> i32 {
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
                "serverInfo": { "name": "rstudio", "version": "0.1.0" }
            })),
            "tools/list" => Ok(serde_json::json!({
                "tools": [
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
                    }
                ]
            })),
            "tools/call" => {
                let params = request.get("params").cloned().unwrap_or_default();
                mcp_call(&params)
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

fn mcp_call(params: &serde_json::Value) -> Result<serde_json::Value, (i32, String)> {
    let name = params
        .get("name")
        .and_then(|n| n.as_str())
        .ok_or((-32602, "missing tool name".to_string()))?;
    let arguments = params.get("arguments").cloned().unwrap_or_default();
    let project = arguments
        .get("project")
        .and_then(|p| p.as_str())
        .map(PathBuf::from)
        .ok_or((-32602, "missing project argument".to_string()))?;
    let text = match name {
        "workspace_sync" => {
            let project = resolve_project(&project).map_err(|m| (-32602, m))?;
            let model =
                rstudio::sync::sync_project(&project).map_err(|m| (-32603, format!("sync failed: {m}")))?;
            model_summary(&project, &model)
        }
        "inspect_problems" => {
            let project = resolve_project(&project).map_err(|m| (-32602, m))?;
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
            text
        }
        other => return Err((-32602, format!("unknown tool: {other}"))),
    };
    Ok(serde_json::json!({
        "content": [ { "type": "text", "text": text } ],
        "isError": false
    }))
}
