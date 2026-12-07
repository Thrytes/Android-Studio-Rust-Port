//! Rust Studio - native window.

use rstudio::gui::{apply_theme, StudioApp};
use rstudio::startup::{self, USAGE};
use rstudio::studio::{find_cli, Studio};

fn main() -> eframe::Result<()> {
    let startup = match startup::parse(std::env::args().skip(1)) {
        Ok(startup) => startup,
        Err(message) => {
            eprintln!("{message}\n\n{USAGE}");
            std::process::exit(2);
        }
    };
    if startup.help {
        print!("{USAGE}");
        return Ok(());
    }

    let mut studio = Studio::new(find_cli());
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
