//! Rust Studio - native window.

// The GUI never needs a console window. `--help` and argument errors still
// reach the terminal that started it through `attach_parent_console`.
#![cfg_attr(windows, windows_subsystem = "windows")]

use rstudio::gui::{apply_theme, StudioApp};
use rstudio::startup::{self, USAGE};
use rstudio::studio::{find_cli, Studio};

/// Attach this GUI process to the console that started it, when there is one.
///
/// A `windows` subsystem binary has no console of its own, so `--help` and
/// argument errors would be invisible when run from a terminal. Attaching to
/// the parent console and pointing the standard handles at `CONOUT$` lets the
/// text reach that terminal. Launched from Explorer nothing is attached and
/// the GUI simply starts.
#[cfg(windows)]
fn attach_parent_console() {
    use std::os::windows::io::AsRawHandle;

    const ATTACH_PARENT_PROCESS: u32 = u32::MAX; // (DWORD)-1
    const STD_OUTPUT_HANDLE: u32 = -11i32 as u32;
    const STD_ERROR_HANDLE: u32 = -12i32 as u32;

    #[link(name = "kernel32")]
    extern "system" {
        fn AttachConsole(process_id: u32) -> i32;
        fn SetStdHandle(handle: u32, value: *mut std::ffi::c_void) -> i32;
    }

    // SAFETY: both calls are plain Win32 handle operations with no aliasing or
    // lifetime requirements. The console handle stays valid because the file
    // is leaked for the lifetime of the process.
    unsafe {
        if AttachConsole(ATTACH_PARENT_PROCESS) == 0 {
            return;
        }
        if let Ok(file) = std::fs::OpenOptions::new().write(true).open("CONOUT$") {
            let handle = file.as_raw_handle();
            SetStdHandle(STD_OUTPUT_HANDLE, handle);
            SetStdHandle(STD_ERROR_HANDLE, handle);
            std::mem::forget(file);
        }
    }
}

#[cfg(not(windows))]
fn attach_parent_console() {}

fn main() -> eframe::Result<()> {
    let startup = match startup::parse(std::env::args().skip(1)) {
        Ok(startup) => startup,
        Err(message) => {
            attach_parent_console();
            eprintln!("{message}\n\n{USAGE}");
            std::process::exit(2);
        }
    };
    if startup.help {
        attach_parent_console();
        print!("{USAGE}");
        return Ok(());
    }

    let mut studio = Studio::new(find_cli());
    studio.load_default_plugins();
    // No argument means Welcome: the window never reopens a project on its own.
    if let Some(dir) = startup.project {
        studio.request_project(&dir);
        if startup.sync {
            studio.start_sync();
        }
    }
    studio.demo_android_view = startup.android_view;
    studio.demo_goto = startup.goto_resource;
    studio.demo_variant = startup.variant;
    if let Some(query) = startup.find_in_files {
        studio.open_find_in_files_with(&query);
    }
    if startup.new_project {
        studio.start_new_project();
        if startup.new_project_configure {
            if let Some(wizard) = studio.new_project.as_mut() {
                wizard.next();
            }
        }
    }

    let options = eframe::NativeOptions {
        viewport: eframe::egui::ViewportBuilder::default()
            .with_inner_size([1360.0, 860.0])
            .with_min_inner_size([960.0, 600.0])
            .with_title("Rust Studio")
            .with_icon(eframe::egui::IconData {
                rgba: include_bytes!("../../assets/branding/rust-studio-64.rgba").to_vec(),
                width: 64,
                height: 64,
            }),
        ..Default::default()
    };

    eframe::run_native(
        "Rust Studio",
        options,
        Box::new(|cc| {
            apply_theme(&cc.egui_ctx);
            Ok(Box::new(StudioApp::new(studio)))
        }),
    )
}
