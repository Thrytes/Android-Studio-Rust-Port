//! Welcome screen model for empty startup (RS-420).
//!
//! Before any editor exists the IDE shows a welcome window: a first-run
//! greeting when no project has ever been opened, otherwise an invitation to
//! open a project or pick a recent one. The profile is the persisted recent
//! project list, most recent first. Everything is std only and free of crate
//! references, so the file can be compiled and tested on its own as a crate
//! root.

/// Persisted user profile; `projects` is most recent first.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Profile {
    /// Recently opened project paths.
    pub projects: Vec<String>,
}

/// True when no project was ever opened.
pub fn first_run(profile: &Profile) -> bool {
    profile.projects.is_empty()
}

/// True when startup should show the welcome window instead of an editor.
///
/// `first_run` only selects the welcome text; the window itself is decided by
/// whether a project is already open.
pub fn show_welcome(has_project: bool, _first_run: bool) -> bool {
    !has_project
}

/// Greeting shown at the top of the welcome window.
pub fn welcome_text(first_run: bool) -> &'static str {
    if first_run {
        "Welcome to Rust Studio"
    } else {
        "Open a project or a recent one"
    }
}

/// First `limit` recent projects, most recent first.
pub fn recent(profile: &Profile, limit: usize) -> Vec<String> {
    profile.projects.iter().take(limit).cloned().collect()
}

/// Record `path` as the most recent project.
///
/// Slashes are normalized so the same project written with either separator
/// stays one entry, and the old entry is dropped before it moves to the front.
pub fn open_project(profile: &Profile, path: &str) -> Profile {
    let path = normalize(path);
    let mut projects = Vec::with_capacity(profile.projects.len() + 1);
    projects.push(path.clone());
    projects.extend(
        profile
            .projects
            .iter()
            .filter(|existing| normalize(existing.as_str()) != path)
            .cloned(),
    );
    Profile { projects }
}

/// Profile without `path` in its recent list.
pub fn remove(profile: &Profile, path: &str) -> Profile {
    let path = normalize(path);
    Profile {
        projects: profile
            .projects
            .iter()
            .filter(|project| normalize(project.as_str()) != path)
            .cloned()
            .collect(),
    }
}

/// Profile keeping only projects that exist in `existing`.
///
/// Windows paths are case-insensitive, so the comparison ignores case.
pub fn remove_missing(profile: &Profile, existing: &[String]) -> Profile {
    Profile {
        projects: profile
            .projects
            .iter()
            .filter(|project| {
                existing
                    .iter()
                    .any(|path| path.eq_ignore_ascii_case(project.as_str()))
            })
            .cloned()
            .collect(),
    }
}

/// One-line count shown under the recent-project list.
pub fn summary(profile: &Profile) -> String {
    format!("{} recent project(s)", profile.projects.len())
}

/// Forward slashes are the canonical separator in the profile.
fn normalize(path: &str) -> String {
    path.replace('\\', "/")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn profile(paths: &[&str]) -> Profile {
        Profile {
            projects: paths.iter().map(|path| path.to_string()).collect(),
        }
    }

    #[test]
    fn first_run_is_true_without_projects() {
        assert!(first_run(&profile(&[])));
    }

    #[test]
    fn first_run_is_false_with_projects() {
        assert!(!first_run(&profile(&["C:/app"])));
    }

    #[test]
    fn welcome_shows_before_any_editor() {
        assert!(show_welcome(false, true));
        assert!(show_welcome(false, false));
    }

    #[test]
    fn welcome_hides_when_a_project_is_open() {
        assert!(!show_welcome(true, true));
        assert!(!show_welcome(true, false));
    }

    #[test]
    fn welcome_text_greets_on_first_run() {
        assert_eq!(welcome_text(true), "Welcome to Rust Studio");
    }

    #[test]
    fn welcome_text_offers_recent_projects_afterwards() {
        assert_eq!(welcome_text(false), "Open a project or a recent one");
    }

    #[test]
    fn recent_respects_the_limit() {
        let profile = profile(&["a", "b", "c"]);
        assert_eq!(recent(&profile, 2), vec!["a".to_string(), "b".to_string()]);
        assert_eq!(recent(&profile, 0), Vec::<String>::new());
        assert_eq!(recent(&profile, 9), profile.projects);
    }

    #[test]
    fn open_project_moves_to_front_and_dedupes() {
        let profile = profile(&["a", "b", "c"]);
        assert_eq!(open_project(&profile, "c").projects, vec!["c", "a", "b"]);
        assert_eq!(
            open_project(&profile, "d").projects,
            vec!["d", "a", "b", "c"]
        );
    }

    #[test]
    fn open_project_normalizes_slashes_before_deduping() {
        let profile = profile(&["C:/work/app"]);
        assert_eq!(
            open_project(&profile, "C:\\work\\app").projects,
            vec!["C:/work/app"]
        );
    }

    #[test]
    fn remove_drops_only_the_named_project() {
        let profile = profile(&["a", "b", "a"]);
        assert_eq!(remove(&profile, "a").projects, vec!["b"]);
        assert_eq!(remove(&profile, "z").projects, profile.projects);
    }

    #[test]
    fn remove_missing_keeps_existing_paths_case_insensitively() {
        let profile = profile(&["C:/one", "C:/Two", "C:/gone"]);
        let existing = vec!["c:/ONE".to_string(), "C:/two".to_string()];
        assert_eq!(
            remove_missing(&profile, &existing).projects,
            vec!["C:/one", "C:/Two"]
        );
    }

    #[test]
    fn summary_counts_projects() {
        assert_eq!(summary(&profile(&["a", "b", "c"])), "3 recent project(s)");
    }

    #[test]
    fn empty_profile_is_first_run_with_nothing_recent() {
        let profile = profile(&[]);
        assert!(first_run(&profile));
        assert!(recent(&profile, 5).is_empty());
        assert_eq!(summary(&profile), "0 recent project(s)");
    }
}
