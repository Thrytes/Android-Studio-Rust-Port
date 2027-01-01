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
    rstudio plugin <subcommand> [args...]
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

    if raw.first().map(String::as_str) == Some("plugin") {
        std::process::exit(plugin_sdk_cli(&raw[1..]));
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
fn plugin_sdk_cli(args: &[String]) -> i32 {
    use rstudio::pluginlifecycle::HOST_PLUGIN_API;
    let default_plugins_dir = || -> PathBuf {
        let home = std::env::var_os("APPDATA")
            .or_else(|| std::env::var_os("HOME"))
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("."));
        rstudio::plugininstall::plugins_dir(&home)
    };
    let default_repos_path = || -> PathBuf {
        let home = std::env::var_os("APPDATA")
            .or_else(|| std::env::var_os("HOME"))
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("."));
        rstudio::pluginrepo::repos_config_path(&home)
    };
    let flag_val = |flag: &str| -> Option<String> {
        args.windows(2)
            .find(|w| w[0] == flag)
            .map(|w| w[1].clone())
    };
    let print_plugin_usage = || {
        "rstudio plugin commands:\n  \
         new <id> --out <dir> [--name <name>] [--template basic-tool|lsp|theme-pack|rust-cli] [--force]\n  \
         validate <dir-or-package> | check <dir-or-package> | test <dir>\n  \
         pack <dir> <out.rstudio-plugin> | inspect <file.rstudio-plugin>\n  \
         install <dir-or-package> | update <file.rstudio-plugin> | uninstall <id>\n  \
         enable <id> | disable <id> | list\n  \
         repo add|remove|list|browse|install"
    };
    let Some(sub) = args.first().map(String::as_str) else {
        eprintln!("missing plugin subcommand\n\n{}", print_plugin_usage());
        return 2;
    };
    match sub {
        "help" | "--help" | "-h" => {
            println!("{}", print_plugin_usage());
            0
        }
        "new" => {
            let Some(id) = args.get(1) else {
                eprintln!("usage: rstudio plugin new <id> --out <dir> [--name <name>] [--template basic-tool|lsp|theme-pack|rust-cli] [--force]");
                return 2;
            };
            let out = PathBuf::from(flag_val("--out").unwrap_or_else(|| id.clone()));
            let name = flag_val("--name").unwrap_or_else(|| id.clone());
            let tpl_name = flag_val("--template").unwrap_or_else(|| "basic-tool".to_string());
            let overwrite = args.iter().any(|a| a == "--force" || a == "-f");
            let Some(tpl) = rstudio::pluginsdk::PluginTemplate::parse(&tpl_name) else {
                eprintln!("unknown template `{tpl_name}` (expected basic-tool, lsp, theme-pack, rust-cli)");
                return 2;
            };
            match rstudio::pluginsdk::scaffold_plugin_with_overwrite(&out, id, &name, tpl, overwrite) {
                Ok(files) => {
                    println!("created plugin `{id}` ({}) with {} file(s):", tpl.name(), files.len());
                    for f in files {
                        println!("  {}", f.display());
                    }
                    0
                }
                Err(e) => {
                    eprintln!("rstudio plugin new: {e}");
                    1
                }
            }
        }
        "validate" | "check" => {
            let Some(path_str) = args.get(1) else {
                eprintln!("usage: rstudio plugin {sub} <dir-or-package>");
                return 2;
            };
            let path = Path::new(path_str);
            let report = if path.is_dir() {
                rstudio::pluginsdk::validate_dir(path, HOST_PLUGIN_API)
            } else {
                rstudio::pluginsdk::validate_package(path, HOST_PLUGIN_API)
            };
            println!(
                "{}: {} v{} (api {}, compatible={})",
                if report.valid { "OK" } else { "INVALID" },
                report.id,
                report.version,
                report.api,
                report.compatible
            );
            println!("  summary: {}", report.summary);
            for w in &report.warnings {
                println!("  warning: {w}");
            }
            for e in &report.errors {
                eprintln!("  error: {e}");
            }
            if report.valid { 0 } else { 1 }
        }
        "test" => {
            let Some(path_str) = args.get(1) else {
                eprintln!("usage: rstudio plugin test <dir>");
                return 2;
            };
            match rstudio::pluginsdk::test_plugin_dir(Path::new(path_str), HOST_PLUGIN_API) {
                Ok(msg) => {
                    println!("{msg}");
                    0
                }
                Err(e) => {
                    eprintln!("FAIL: {e}");
                    1
                }
            }
        }
        "pack" => {
            let (Some(src), Some(out)) = (args.get(1), args.get(2)) else {
                eprintln!("usage: rstudio plugin pack <dir> <out.rstudio-plugin>");
                return 2;
            };
            match rstudio::pluginpackage::pack(Path::new(src), Path::new(out)) {
                Ok(header) => {
                    println!(
                        "packed {} v{} ({} file(s), sha256={}) -> {}",
                        header.id,
                        header.version,
                        header.files.len(),
                        header.payload_sha256,
                        out
                    );
                    0
                }
                Err(e) => {
                    eprintln!("rstudio plugin pack: {e}");
                    1
                }
            }
        }
        "inspect" => {
            let Some(pkg) = args.get(1) else {
                eprintln!("usage: rstudio plugin inspect <file.rstudio-plugin>");
                return 2;
            };
            match rstudio::pluginpackage::inspect(Path::new(pkg)) {
                Ok(inspected) => {
                    println!(
                        "{} v{} (api {}, {} file(s), sha256={})",
                        inspected.header.id,
                        inspected.header.version,
                        inspected.header.api,
                        inspected.header.files.len(),
                        inspected.header.payload_sha256
                    );
                    println!("  {}", rstudio::pluginmanifest::summary(&inspected.manifest));
                    0
                }
                Err(e) => {
                    eprintln!("rstudio plugin inspect: {e}");
                    1
                }
            }
        }
        "install" => {
            let Some(src_str) = args.get(1) else {
                eprintln!("usage: rstudio plugin install <dir-or-package> [--plugins-dir <dir>]");
                return 2;
            };
            let dir = flag_val("--plugins-dir")
                .map(PathBuf::from)
                .unwrap_or_else(default_plugins_dir);
            let src = Path::new(src_str);
            let res = if src.is_dir() {
                rstudio::plugininstall::install_from(&dir, src)
                    .map(|id| format!("installed plugin '{id}' from {}", src.display()))
            } else {
                rstudio::pluginpackage::install_package(&dir, src)
            };
            match res {
                Ok(msg) => {
                    println!("{msg}");
                    0
                }
                Err(e) => {
                    eprintln!("rstudio plugin install: {e}");
                    1
                }
            }
        }
        "update" => {
            let Some(pkg_str) = args.get(1) else {
                eprintln!("usage: rstudio plugin update <file.rstudio-plugin> [--plugins-dir <dir>]");
                return 2;
            };
            let dir = flag_val("--plugins-dir")
                .map(PathBuf::from)
                .unwrap_or_else(default_plugins_dir);
            match rstudio::pluginpackage::update_from_package(&dir, Path::new(pkg_str), HOST_PLUGIN_API) {
                Ok(msg) => {
                    println!("{msg}");
                    0
                }
                Err(e) => {
                    eprintln!("rstudio plugin update: {e}");
                    1
                }
            }
        }
        "uninstall" => {
            let Some(id) = args.get(1) else {
                eprintln!("usage: rstudio plugin uninstall <id> [--plugins-dir <dir>]");
                return 2;
            };
            let dir = flag_val("--plugins-dir")
                .map(PathBuf::from)
                .unwrap_or_else(default_plugins_dir);
            match rstudio::plugininstall::uninstall(&dir, id) {
                Ok(msg) => {
                    println!("{msg}");
                    0
                }
                Err(e) => {
                    eprintln!("rstudio plugin uninstall: {e}");
                    1
                }
            }
        }
        "enable" | "disable" => {
            let Some(id) = args.get(1) else {
                eprintln!("usage: rstudio plugin {sub} <id> [--plugins-dir <dir>]");
                return 2;
            };
            let dir = flag_val("--plugins-dir")
                .map(PathBuf::from)
                .unwrap_or_else(default_plugins_dir);
            match rstudio::plugininstall::set_enabled(&dir, id, sub == "enable") {
                Ok(()) => {
                    println!("{sub}d plugin '{id}'");
                    0
                }
                Err(e) => {
                    eprintln!("rstudio plugin {sub}: {e}");
                    1
                }
            }
        }
        "list" => {
            let dir = flag_val("--plugins-dir")
                .map(PathBuf::from)
                .unwrap_or_else(default_plugins_dir);
            let items = rstudio::plugininstall::list(&dir);
            println!("{}", rstudio::plugininstall::summary(&items));
            for item in items {
                println!(
                    "  {} {} {}",
                    item.id,
                    item.version,
                    if item.enabled { "enabled" } else { "disabled" }
                );
            }
            0
        }
        "repo" => {
            let Some(action) = args.get(1).map(String::as_str) else {
                eprintln!("missing repo action\nusage: rstudio plugin repo add|remove|list|browse|install ...");
                return 2;
            };
            let cfg = flag_val("--config")
                .map(PathBuf::from)
                .unwrap_or_else(default_repos_path);
            let dir = flag_val("--plugins-dir")
                .map(PathBuf::from)
                .unwrap_or_else(default_plugins_dir);
            match action {
                "add" => {
                    let (Some(name), Some(url)) = (args.get(2), args.get(3)) else {
                        eprintln!("usage: rstudio plugin repo add <name> <path-or-url> [--config <file>]");
                        return 2;
                    };
                    match rstudio::pluginrepo::add_repo(&cfg, name, url) {
                        Ok(list) => {
                            println!("saved {} repository(s) to {}", list.len(), cfg.display());
                            0
                        }
                        Err(e) => {
                            eprintln!("rstudio plugin repo add: {e}");
                            1
                        }
                    }
                }
                "remove" => {
                    let Some(name) = args.get(2) else {
                        eprintln!("usage: rstudio plugin repo remove <name> [--config <file>]");
                        return 2;
                    };
                    match rstudio::pluginrepo::remove_repo(&cfg, name) {
                        Ok(list) => {
                            println!("removed '{name}'; {} remaining", list.len());
                            0
                        }
                        Err(e) => {
                            eprintln!("rstudio plugin repo remove: {e}");
                            1
                        }
                    }
                }
                "browse" | "list" => {
                    let repos = match rstudio::pluginrepo::load_repos(&cfg) {
                        Ok(r) => r,
                        Err(e) => {
                            eprintln!("rstudio plugin repo {action}: {e}");
                            return 1;
                        }
                    };
                    if action == "list" {
                        for r in &repos {
                            println!("  {} -> {} ({})", r.name, r.url, if r.enabled { "enabled" } else { "disabled" });
                        }
                        return 0;
                    }
                    let (entries, errors) = rstudio::pluginrepo::browse(&repos, &dir, HOST_PLUGIN_API);
                    for e in entries {
                        println!(
                            "  [{}] {} v{} (compatible={}, update={})",
                            e.repo_name, e.plugin.id, e.plugin.version, e.compatible, e.update_available
                        );
                    }
                    for err in errors {
                        eprintln!("  warning: {err}");
                    }
                    0
                }
                "install" => {
                    let (Some(repo), Some(id)) = (args.get(2), args.get(3)) else {
                        eprintln!("usage: rstudio plugin repo install <repo-path> <plugin-id> [--plugins-dir <dir>]");
                        return 2;
                    };
                    match rstudio::pluginrepo::install_from_repo(repo, id, &dir, HOST_PLUGIN_API) {
                        Ok(msg) => {
                            println!("{msg}");
                            0
                        }
                        Err(e) => {
                            eprintln!("rstudio plugin repo install: {e}");
                            1
                        }
                    }
                }
                _ => {
                    eprintln!("usage: rstudio plugin repo add|remove|list|browse|install ...");
                    2
                }
            }
        }
        other => {
            eprintln!("unknown plugin subcommand `{other}`\n\n{}", print_plugin_usage());
            2
        }
    }
}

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

/// MCP stdio server; the implementation lives in the library `mcp` module.
fn mcp_server(session: Option<&Path>, token: Option<&str>) -> i32 {
    rstudio::mcp::run_stdio(rstudio::mcp::McpConfig {
        session: session.map(Path::to_path_buf),
        token: token.map(str::to_string),
    })
}

#[cfg(test)]
fn mcp_call(params: &serde_json::Value) -> Result<serde_json::Value, (i32, String)> {
    rstudio::mcp::call_for_tests(params)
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
