//! `rstudio run` - build one Android variant with the project's own wrapper and
//! launch it on a device.
//!
//! Order is deliberate: build -> identify output -> deploy. Any failure stops
//! the chain, so a failed build never reaches `adb install` or `am start`.

mod build;

use rstudio::apk;
use rstudio::adb;
use std::path::PathBuf;

const USAGE: &str = "\
rstudio - Rust Studio (build-and-run slice)

USAGE:
    rstudio run --project <DIR> --task <GRADLE_TASK> [--module-dir <DIR>]
                 [--device <SERIAL>] [--adb <PATH>]

OPTIONS:
    --project <DIR>     Android project root containing gradlew.bat and settings.gradle[.kts]
    --task <TASK>       Module-qualified assemble task, e.g. :app:assembleFreeDebug
    --device <SERIAL>   Required when more than one authorized device is attached
    --module-dir <DIR>  Build output directory of the task's module (from project sync)
    --adb <PATH>        Override adb.exe (default: SDK from ANDROID_HOME/LOCALAPPDATA, then PATH)

EXIT CODES:
    0  built, installed and launched
    1  a step failed (the run stops at the failing step)
    2  bad usage
";

struct Args {
    project: PathBuf,
    task: String,
    module_dir: Option<PathBuf>,
    device: Option<String>,
    adb: Option<PathBuf>,
    offline: bool,
    rerun: bool,
}

fn parse_args(raw: Vec<String>) -> Result<Args, String> {
    let mut project: Option<PathBuf> = None;
    let mut task: Option<String> = None;
    let mut module_dir = None;
    let mut device = None;
    let mut adb = None;
    let mut offline = false;
    let mut rerun = false;

    let mut iter = raw.into_iter();
    while let Some(arg) = iter.next() {
        match arg.as_str() {
            "run" => {}
            "--offline" => offline = true,
            "--rerun" => rerun = true,
            "--project" | "-p" => {
                project = Some(PathBuf::from(
                    iter.next().ok_or("--project needs a directory")?,
                ))
            }
            "--task" | "-t" => task = Some(iter.next().ok_or("--task needs a task name")?),
            "--module-dir" => {
                module_dir = Some(PathBuf::from(
                    iter.next().ok_or("--module-dir needs a path")?,
                ))
            }
            "--device" | "-d" => device = Some(iter.next().ok_or("--device needs a serial")?),
            "--adb" => adb = Some(PathBuf::from(iter.next().ok_or("--adb needs a path")?)),
            other => return Err(format!("unknown argument `{other}`")),
        }
    }

    Ok(Args {
        project: project.ok_or("missing --project <DIR>")?,
        task: task.ok_or("missing --task <GRADLE_TASK>")?,
        module_dir,
        device,
        adb,
        offline,
        rerun,
    })
}

fn main() {
    let raw: Vec<String> = std::env::args().skip(1).collect();
    if raw.is_empty() || raw.iter().any(|a| a == "--help" || a == "-h") {
        print!("{USAGE}");
        std::process::exit(if raw.is_empty() { 2 } else { 0 });
    }

    let args = match parse_args(raw) {
        Ok(args) => args,
        Err(message) => {
            eprintln!("rstudio: {message}\n\n{USAGE}");
            std::process::exit(2);
        }
    };

    if !args.project.is_dir() {
        eprintln!(
            "rstudio: project directory does not exist: {}",
            args.project.display()
        );
        std::process::exit(2);
    }

    // Absolute from here on: the wrapper is spawned with the project as its
    // working directory, so a relative path would otherwise be resolved twice
    // (once here, once after the chdir). `absolute` keeps the path stable
    // without resolving symlinks.
    let project = match std::path::absolute(&args.project) {
        Ok(path) => path,
        Err(e) => {
            eprintln!(
                "rstudio: could not resolve project directory {}: {e}",
                args.project.display()
            );
            std::process::exit(2);
        }
    };

    // Validate the task before Gradle exists. An unsupported task must never
    // reach the wrapper: `clean` and friends delete build outputs on contact.
    let task_ref = match apk::validate_task(&args.task) {
        Ok(task_ref) => task_ref,
        Err(message) => {
            eprintln!("rstudio: {message}");
            eprintln!("rstudio: no build was started and nothing was installed or launched.");
            std::process::exit(2);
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
        std::process::exit(1);
    }

    // ---- identify the output from build metadata -------------------------
    let info = match apk::resolve_with(&project, &task_ref, args.module_dir.as_deref()) {
        Ok(info) => info,
        Err(message) => {
            eprintln!("rstudio: could not identify the APK: {message}");
            eprintln!("rstudio: nothing was installed or launched.");
            std::process::exit(1);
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
            std::process::exit(1);
        }
    };
    let devices = match adb::list_devices(&adb_path) {
        Ok(devices) => devices,
        Err(message) => {
            eprintln!("rstudio: {message}");
            std::process::exit(1);
        }
    };
    let serial = match adb::select_device(&devices, args.device.as_deref()) {
        Ok(serial) => serial,
        Err(message) => {
            eprintln!("rstudio: {message}");
            std::process::exit(1);
        }
    };

    println!();
    println!("==> deploy");
    println!("    adb    : {}", adb_path.display());
    println!("    device : {serial}");

    if let Err(message) = adb::install(&adb_path, &serial, &info.apk) {
        eprintln!("rstudio: {message}");
        eprintln!("rstudio: stopped after install; nothing was launched.");
        std::process::exit(1);
    }
    println!("    install: OK");

    let component = match adb::resolve_launcher(&adb_path, &serial, &info.application_id) {
        Ok(component) => component,
        Err(message) => {
            eprintln!("rstudio: {message}");
            eprintln!("rstudio: stopped; nothing was launched.");
            std::process::exit(1);
        }
    };
    println!("    activity: {component}");

    if let Err(message) = adb::launch(&adb_path, &serial, &component) {
        eprintln!("rstudio: {message}");
        std::process::exit(1);
    }

    println!();
    println!("==> result: OK");
    println!("    variant {} -> {} installed and launched on {serial}", info.variant, info.application_id);
}
