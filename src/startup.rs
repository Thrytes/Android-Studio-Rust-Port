//! Startup routing for the window.
//!
//! With no arguments the window opens the Welcome screen. Only an explicit
//! `--open <DIR>` (or a bare directory path) opens a project directly. Keeping
//! this out of `main` makes the routing testable without a display, which is
//! what the launcher regression test needs.

use std::path::PathBuf;

pub const USAGE: &str = "\
Rust Studio

USAGE:
    rust-studio [--open <PROJECT_DIR>] [--sync] [--new-project]

OPTIONS:
    --open <DIR>   Open an Android project at startup; omit it to see Welcome
    --sync         Sync the opened project immediately (Gradle discovery)
    --new-project  Open the New Project wizard at startup
    --new-project-configure
                   Open the wizard on its configuration page
    --android-view Show the synced Android view after syncing
    --goto <NAME>  After sync, open a @string reference and jump to it
    --variant <NAME>
                   Select this build variant after sync (demo helper)
    --find <QUERY> Open Find in Files with this query (demo helper)
    -h, --help     Show this help

The window drives the `rstudio` CLI for builds and deployment. Set RSTUDIO_CLI
to point at a specific CLI binary; otherwise the one next to this executable is
used.
";

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Startup {
    pub project: Option<PathBuf>,
    /// Start Gradle discovery as soon as the project opens.
    pub sync: bool,
    /// Open the New Project wizard at startup.
    pub new_project: bool,
    /// Open the wizard on its configuration page (implies `new_project`).
    pub new_project_configure: bool,
    /// Writer helpers for demos/screenshots: Android view and a resource jump.
    pub android_view: bool,
    pub goto_resource: Option<String>,
    pub variant: Option<String>,
    pub find_in_files: Option<String>,
    /// True when `--help` was requested; nothing should be opened.
    pub help: bool,
}

/// Parse the window's arguments. A bare existing directory is accepted as a
/// convenience so dragging a folder onto the executable works.
pub fn parse<I: IntoIterator<Item = String>>(args: I) -> Result<Startup, String> {
    let mut startup = Startup::default();
    let mut iter = args.into_iter();
    while let Some(arg) = iter.next() {
        match arg.as_str() {
            "--open" | "-o" => {
                let dir = iter.next().ok_or("--open needs a directory")?;
                startup.project = Some(PathBuf::from(dir));
            }
            "--sync" => startup.sync = true,
            "--android-view" => startup.android_view = true,
            "--goto" => {
                startup.goto_resource = Some(iter.next().ok_or("--goto needs a resource name")?)
            }
            "--variant" => {
                startup.variant = Some(iter.next().ok_or("--variant needs a name")?)
            }
            "--find" => {
                startup.find_in_files = Some(iter.next().ok_or("--find needs a query")?)
            }
            "--new-project" => startup.new_project = true,
            "--new-project-configure" => {
                startup.new_project = true;
                startup.new_project_configure = true;
            }
            "--help" | "-h" => startup.help = true,
            other if !other.starts_with('-') => {
                let path = PathBuf::from(other);
                if path.is_dir() {
                    startup.project = Some(path);
                } else {
                    return Err(format!("not a project directory: {other}"));
                }
            }
            other => return Err(format!("unknown argument `{other}`")),
        }
    }
    Ok(startup)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_arguments_opens_welcome() {
        let startup = parse(Vec::new()).unwrap();
        assert_eq!(startup.project, None, "no arguments must not open a project");
    }

    #[test]
    fn explicit_open_opens_that_project() {
        let startup = parse(vec!["--open".into(), ".".into()]).unwrap();
        assert_eq!(startup.project, Some(PathBuf::from(".")));
    }

    #[test]
    fn sync_can_be_requested_at_startup() {
        let startup = parse(vec!["--open".into(), ".".into(), "--sync".into()]).unwrap();
        assert!(startup.sync);
        assert_eq!(startup.project, Some(PathBuf::from(".")));
    }

    #[test]
    fn the_new_project_wizard_can_be_requested_at_startup() {
        let startup = parse(vec!["--new-project-configure".into()]).unwrap();
        assert!(startup.new_project);
        assert!(startup.new_project_configure);
        assert_eq!(startup.project, None);
    }

    #[test]
    fn demo_helpers_parse() {
        let startup = parse(vec![
            "--open".into(),
            ".".into(),
            "--android-view".into(),
            "--goto".into(),
            "app_name".into(),
            "--variant".into(),
            "proDebug".into(),
        ])
        .unwrap();
        assert!(startup.android_view);
        assert_eq!(startup.goto_resource.as_deref(), Some("app_name"));
        assert_eq!(startup.variant.as_deref(), Some("proDebug"));
    }

    #[test]
    fn find_in_files_demo_flag_parses() {
        let startup = parse(vec![
            "--open".into(),
            ".".into(),
            "--find".into(),
            "needle".into(),
        ])
        .unwrap();
        assert_eq!(startup.find_in_files.as_deref(), Some("needle"));
    }

    #[test]
    fn help_requests_do_not_open_anything() {
        let startup = parse(vec!["--help".into()]).unwrap();
        assert!(startup.help);
        assert_eq!(startup.project, None);
    }

    #[test]
    fn unknown_arguments_are_rejected() {
        assert!(parse(vec!["--nope".into()]).is_err());
    }
}
