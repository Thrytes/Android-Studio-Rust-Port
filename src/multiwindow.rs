//! Multi-window model (RS-010, model half).
//!
//! Opening a project in another window means keeping several roots alive at
//! once, each with its own window state, instead of replacing the current
//! workspace. This module is the pure model behind that: it decides which
//! window exists, which one has focus and what closing one does. The eframe
//! viewport wiring (one native window per `WindowState`) lives in the GUI.

use std::path::{Path, PathBuf};

/// One top-level window and the project root it shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WindowState {
    pub id: u32,
    pub project: Option<String>,
    pub focused: bool,
}

/// Open `project`, or focus the window that already shows it.
///
/// A second window for the same root would give the project two independent
/// editors and two sets of settings, which is exactly what RS-010 wants to
/// avoid. Ids grow from the current maximum so they stay unique while windows
/// are open; a closed window's id may be reused later.
pub fn open(windows: &[WindowState], project: &str) -> Vec<WindowState> {
    if let Some(existing) = windows
        .iter()
        .find(|window| window.project.as_deref() == Some(project))
    {
        return focus(windows, existing.id);
    }

    let next_id = windows
        .iter()
        .map(|window| window.id)
        .max()
        .unwrap_or(0)
        .saturating_add(1);

    let mut opened = refocus(windows, None);
    opened.push(WindowState {
        id: next_id,
        project: Some(project.to_string()),
        focused: true,
    });
    opened
}

/// Give focus to window `id`, clearing it everywhere else.
///
/// An unknown id leaves the set untouched: the caller may have closed the
/// window between the click and the state update.
pub fn focus(windows: &[WindowState], id: u32) -> Vec<WindowState> {
    if !windows.iter().any(|window| window.id == id) {
        return windows.to_vec();
    }
    refocus(windows, Some(id))
}

/// Close window `id`.
///
/// When the focused window closes, focus moves to the newest remaining window
/// (the highest id) so the application never ends up with every window
/// unfocused. Closing a background window keeps the current focus.
pub fn close(windows: &[WindowState], id: u32) -> Vec<WindowState> {
    let was_focused = windows
        .iter()
        .any(|window| window.id == id && window.focused);
    let remaining: Vec<WindowState> = windows
        .iter()
        .filter(|window| window.id != id)
        .cloned()
        .collect();

    if !was_focused || remaining.is_empty() {
        return remaining;
    }

    let next = remaining
        .iter()
        .map(|window| window.id)
        .max()
        .unwrap_or(0);
    refocus(&remaining, Some(next))
}

/// The focused window, if any.
pub fn active(windows: &[WindowState]) -> Option<&WindowState> {
    windows.iter().find(|window| window.focused)
}

/// One-line state, e.g. `2 window(s), active: app`.
pub fn summary(windows: &[WindowState]) -> String {
    match active(windows) {
        Some(window) => {
            let name = window.project.as_deref().unwrap_or("untitled");
            format!("{} window(s), active: {}", windows.len(), name)
        }
        None => format!("{} window(s), no active window", windows.len()),
    }
}

/// Environment variable that points a window at its own settings file.
///
/// The main window keeps the historical `%APPDATA%\RustStudio\workspace.json`;
/// a window opened for another project gets a separate file, so the two
/// windows never overwrite each other's persisted state.
pub const WORKSPACE_ENV: &str = "RUSTSTUDIO_WORKSPACE";

/// Settings file for the window showing `project`, under `app_data`.
///
/// The name carries a CRC-32 of the project path: reopening the same project
/// in a second window restores the same settings, while two different
/// projects stay independent even when their folder names collide.
pub fn settings_file(app_data: &Path, project: &Path) -> PathBuf {
    let key = crate::crc32::crc32_hex(project.to_string_lossy().as_bytes());
    app_data
        .join("RustStudio")
        .join(format!("workspace-{key}.json"))
}

/// Command-line arguments for a second window process showing `project`.
///
/// `--open` is the documented startup route, and the path stays one argument
/// so spaces in the project directory survive.
pub fn spawn_args(project: &Path) -> Vec<String> {
    vec![
        "--open".to_string(),
        project.display().to_string(),
    ]
}

/// Clone `windows` with focus on `id` (or nowhere when `id` is `None`).
fn refocus(windows: &[WindowState], id: Option<u32>) -> Vec<WindowState> {
    windows
        .iter()
        .map(|window| WindowState {
            focused: Some(window.id) == id,
            ..window.clone()
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn window(id: u32, project: &str, focused: bool) -> WindowState {
        WindowState {
            id,
            project: Some(project.to_string()),
            focused,
        }
    }

    #[test]
    fn opening_the_first_project_creates_a_focused_window() {
        let windows = open(&[], "app");
        assert_eq!(windows, vec![window(1, "app", true)]);
    }

    #[test]
    fn opening_another_project_adds_a_window_and_moves_focus() {
        let windows = open(&open(&[], "app"), "lib");
        assert_eq!(windows.len(), 2);
        assert_eq!(windows[1], window(2, "lib", true));
        assert!(!windows[0].focused);
    }

    #[test]
    fn opening_an_already_open_project_focuses_instead() {
        let windows = open(&open(&[], "app"), "lib");
        let again = open(&windows, "app");

        assert_eq!(again.len(), 2);
        assert_eq!(again[0], window(1, "app", true));
        assert!(!again[1].focused);
    }

    #[test]
    fn focus_moves_between_windows() {
        let windows = open(&open(&[], "app"), "lib");
        let focused = focus(&windows, 1);

        assert!(focused[0].focused);
        assert!(!focused[1].focused);
    }

    #[test]
    fn focus_unknown_id_is_a_no_op() {
        let windows = open(&[], "app");
        assert_eq!(focus(&windows, 99), windows);
    }

    #[test]
    fn closing_the_focused_window_moves_focus_to_the_newest() {
        let windows = open(&open(&open(&[], "app"), "lib"), "tools");
        let closed = close(&windows, 3);

        assert_eq!(closed.len(), 2);
        assert!(closed[1].focused, "highest remaining id takes focus");
        assert_eq!(active(&closed).unwrap().id, 2);
    }

    #[test]
    fn closing_a_background_window_keeps_focus() {
        let windows = open(&open(&[], "app"), "lib");
        let closed = close(&windows, 1);

        assert_eq!(closed.len(), 1);
        assert!(closed[0].focused);
        assert_eq!(closed[0].id, 2);
    }

    #[test]
    fn closing_the_last_window_leaves_none_active() {
        let closed = close(&open(&[], "app"), 1);
        assert!(closed.is_empty());
        assert!(active(&closed).is_none());
    }

    #[test]
    fn active_returns_the_focused_window() {
        let windows = open(&open(&[], "app"), "lib");
        assert_eq!(active(&windows).unwrap().project.as_deref(), Some("lib"));

        let unfocused: Vec<WindowState> = windows
            .into_iter()
            .map(|mut window| {
                window.focused = false;
                window
            })
            .collect();
        assert!(active(&unfocused).is_none());
    }

    #[test]
    fn summary_names_the_active_project() {
        let windows = open(&open(&[], "app"), "lib");
        assert_eq!(summary(&windows), "2 window(s), active: lib");
        assert_eq!(summary(&[]), "0 window(s), no active window");
    }

    #[test]
    fn settings_file_is_stable_and_project_specific() {
        let app_data = Path::new("C:/Users/me/AppData/Roaming");
        let app = settings_file(app_data, Path::new("D:/work/app"));
        assert_eq!(app, settings_file(app_data, Path::new("D:/work/app")));
        assert_ne!(app, settings_file(app_data, Path::new("D:/work/lib")));
        assert!(app.starts_with(app_data.join("RustStudio")));
        assert_eq!(app.extension().and_then(|e| e.to_str()), Some("json"));
    }

    #[test]
    fn spawn_args_keep_a_spaced_path_in_one_argument() {
        let args = spawn_args(Path::new("D:/Android Studio Projects/My App"));
        assert_eq!(
            args,
            vec![
                "--open".to_string(),
                "D:/Android Studio Projects/My App".to_string()
            ]
        );
    }
}
