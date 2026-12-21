//! Long-running stability ("soak") cycle for the headless Studio.
//!
//! Runs as `cargo bench --bench soak -- [--seconds N] [--json]`. Each cycle is
//! a realistic headless unit of work:
//!
//! 1. open `fixtures/variants-app` into a fresh `Studio` with session restore off,
//! 2. edit the active buffer as one undoable command,
//! 3. refresh highlighting,
//! 4. rebuild the project index from the fixture sources,
//! 5. undo the edit,
//! 6. switch to another tab and refresh it,
//! 7. drop the `Studio`.
//!
//! Every 10 cycles the process working set is sampled and printed as one JSON
//! line; a final summary reports cycles, errors and first/last/peak memory.
//! This is a smoke-level memory check, not a proof for an 8-hour run.

use std::path::Path;
use std::time::{Duration, Instant};

use rstudio::{project_index, studio};

/// Source files under `root`, skipping generated directories, sorted by path.
fn source_files(root: &Path) -> Vec<(String, String)> {
    fn walk(dir: &Path, out: &mut Vec<(String, String)>) {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
        let mut entries: Vec<_> = entries.filter_map(Result::ok).collect();
        entries.sort_by_key(|entry| entry.path());
        for entry in entries {
            let path = entry.path();
            let name = entry.file_name();
            let name = name.to_string_lossy();
            if path.is_dir() {
                if matches!(name.as_ref(), "build" | ".gradle" | ".idea" | "target") {
                    continue;
                }
                walk(&path, out);
            } else if matches!(
                path.extension().and_then(|ext| ext.to_str()),
                Some("kt" | "java" | "kts" | "gradle" | "xml")
            ) {
                if let Ok(text) = std::fs::read_to_string(&path) {
                    out.push((path.to_string_lossy().into_owned(), text));
                }
            }
        }
    }
    let mut files = Vec::new();
    walk(root, &mut files);
    files
}

/// Working set of this process in bytes.
///
/// The repository has no process-memory FFI, so this asks PowerShell for the
/// current process (`$PID` would be the child's own id, hence the explicit
/// parent id). The child is created without a window.
fn working_set_bytes() -> Option<u64> {
    if !cfg!(windows) {
        return None;
    }
    let script = format!("(Get-Process -Id {}).WorkingSet64", std::process::id());
    let mut command = std::process::Command::new("powershell");
    command
        .args(["-NoProfile", "-NonInteractive", "-Command", &script])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    let output = command.output().ok()?;
    String::from_utf8_lossy(&output.stdout).trim().parse().ok()
}

/// One open/edit/highlight/index/undo/tab-switch/drop cycle.
fn cycle(cli: &Path, fixture: &Path, fixture_files: &[(String, String)]) -> Result<(), String> {
    let mut studio = studio::Studio::new(cli.to_path_buf());
    studio.restore_session = false;
    studio.load_project(fixture);
    if studio.tabs.is_empty() {
        if let Some((path, _)) = fixture_files.first() {
            studio.request_file(Path::new(path));
        }
    }

    // 1. Edit the active buffer as one undoable command.
    {
        let document = studio.doc_mut().ok_or("no active document")?;
        let before_text = document.text.clone();
        let before_caret = document.caret_state();
        document.text.push_str("\n// soak edit\n");
        let end = document.text.chars().count();
        document.set_caret(end, end);
        document.record_command(&before_text, before_caret, document.caret_state());
    }

    // 2. Refresh highlighting for the edited buffer.
    studio.refresh_highlight();

    // 3. Rebuild the project index from the fixture sources.
    let inputs: Vec<(String, &str)> = fixture_files
        .iter()
        .map(|(path, text)| (path.clone(), text.as_str()))
        .collect();
    std::hint::black_box(project_index::ProjectIndex::build(&inputs));

    // 4. Undo the edit.
    if !studio.undo() {
        return Err("undo did not revert the edit".to_string());
    }

    // 5. Switch tabs and refresh the newly active buffer.
    if studio.tabs.len() > 1 {
        studio.active_tab = (studio.active_tab + 1) % studio.tabs.len();
        studio.refresh_highlight();
    }

    // 6. Drop the Studio at the end of the cycle.
    drop(studio);
    Ok(())
}

fn main() {
    let mut seconds = 60u64;
    let mut json = false;
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--seconds" => {
                seconds = args
                    .next()
                    .and_then(|value| value.parse().ok())
                    .unwrap_or(60)
                    .max(1)
            }
            "--json" => json = true,
            // Cargo passes the harness mode through; this executable is the
            // harness, so the flag carries no extra meaning.
            "--bench" | "--test" => {}
            other => {
                eprintln!("unknown argument `{other}`");
                std::process::exit(2);
            }
        }
    }

    // Keep Studio's settings and Local History writes out of the user profile.
    let appdata = std::env::temp_dir().join(format!("rstudio-soak-appdata-{}", std::process::id()));
    let _ = std::fs::create_dir_all(&appdata);
    std::env::set_var("APPDATA", &appdata);

    let cli = std::path::PathBuf::from("does-not-exist-rstudio.exe");
    let fixture = Path::new("fixtures/variants-app");
    let fixture_files = source_files(fixture);

    let started = Instant::now();
    let limit = Duration::from_secs(seconds);
    let mut cycles = 0u64;
    let mut errors = 0u64;
    let mut samples: Vec<u64> = Vec::new();

    let sample = |cycles: u64, samples: &mut Vec<u64>| {
        let Some(bytes) = working_set_bytes() else {
            return;
        };
        samples.push(bytes);
        println!(
            "{}",
            serde_json::json!({
                "sample": samples.len(),
                "cycle": cycles,
                "elapsedMs": started.elapsed().as_millis() as u64,
                "workingSetBytes": bytes,
            })
        );
    };

    sample(0, &mut samples);
    while started.elapsed() < limit {
        cycles += 1;
        if let Err(message) = cycle(&cli, fixture, &fixture_files) {
            errors += 1;
            eprintln!("cycle {cycles}: {message}");
        }
        if cycles.is_multiple_of(10) {
            sample(cycles, &mut samples);
        }
    }
    sample(cycles, &mut samples);

    let first = samples.first().copied().unwrap_or(0);
    let last = samples.last().copied().unwrap_or(0);
    let peak = samples.iter().copied().max().unwrap_or(0);
    let elapsed_ms = started.elapsed().as_millis() as u64;

    if json {
        println!(
            "{}",
            serde_json::json!({
                "summary": true,
                "seconds": seconds,
                "elapsedMs": elapsed_ms,
                "cycles": cycles,
                "errors": errors,
                "samples": samples.len(),
                "firstBytes": first,
                "lastBytes": last,
                "peakBytes": peak,
            })
        );
    } else {
        println!(
            "summary: {cycles} cycles in {:.1}s, {errors} errors, memory first {first} / last {last} / peak {peak} bytes ({} samples)",
            elapsed_ms as f64 / 1000.0,
            samples.len()
        );
    }

    if errors > 0 {
        std::process::exit(1);
    }
}
