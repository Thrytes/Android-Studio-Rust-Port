//! Rust Studio - native window.

use std::path::PathBuf;

use rstudio::gui::{apply_theme, StudioApp};
use rstudio::studio::{find_cli, Studio};

const USAGE: &str = "\
Rust Studio

USAGE:
    rust-studio [--open <PROJECT_DIR>]

OPTIONS:
    --open <DIR>   Open an Android project at startup
    -h, --help     Show this help

The window drives the `rstudio` CLI for builds and deployment. Set RSTUDIO_CLI
to point at a specific CLI binary; otherwise the one next to this executable is
used.
";

fn main() -> eframe::Result<()> {
    let mut open: Option<PathBuf> = None;
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--open" | "-o" => match args.next() {
                Some(dir) => open = Some(PathBuf::from(dir)),
                None => {
                    eprintln!("--open needs a directory");
                    std::process::exit(2);
                }
            },
            "--help" | "-h" => {
                print!("{USAGE}");
                return Ok(());
            }
            other => {
                eprintln!("unknown argument `{other}`\n\n{USAGE}");
                std::process::exit(2);
            }
        }
    }

    let mut studio = Studio::new(find_cli());
    if let Some(dir) = open {
        studio.request_project(&dir);
    }

    let options = eframe::NativeOptions {
        viewport: eframe::egui::ViewportBuilder::default()
            .with_inner_size([1360.0, 860.0])
            .with_min_inner_size([960.0, 600.0])
            .with_title("Rust Studio"),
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
