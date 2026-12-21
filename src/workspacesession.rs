//! Workspace session persistence.
//!
//! A session is stored as a small line-oriented text file so it stays readable
//! and can be recovered even after an editor upgrade. The parser is deliberately
//! tolerant of unknown lines, while still refusing a session that has no
//! workspace root or no open tabs.

/// A restorable workspace session.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Session {
    /// Workspace root directory.
    pub root: String,
    /// Open document paths, in tab order.
    pub tabs: Vec<String>,
    /// Index into `tabs` for the active document.
    pub active: usize,
    /// Tool-window name and whether it was visible.
    pub panes: Vec<(String, bool)>,
}

/// Parse a persisted session.
///
/// Returns `None` when the text has no workspace root or no tabs; those are the
/// two pieces needed for a meaningful restoration.
pub fn parse(text: &str) -> Option<Session> {
    let mut root = None;
    let mut tabs = Vec::new();
    let mut active = 0;
    let mut panes = Vec::new();

    for line in text.lines() {
        if line.is_empty() {
            continue;
        }

        if let Some(value) = line.strip_prefix("root=") {
            root = Some(value.to_string());
        } else if let Some(value) = line.strip_prefix("tab=") {
            tabs.push(value.to_string());
        } else if let Some(value) = line.strip_prefix("active=") {
            // A malformed active line should not discard the rest of the
            // session; the first tab remains a safe default.
            if let Ok(index) = value.trim().parse::<usize>() {
                active = index;
            }
        } else if let Some(value) = line.strip_prefix("pane=") {
            // Tool-window names may contain ':' (for example a drive path), so
            // the shown/hidden suffix is separated from the right.
            if let Some((name, state)) = value.rsplit_once(':') {
                match state {
                    "shown" => panes.push((name.to_string(), true)),
                    "hidden" => panes.push((name.to_string(), false)),
                    _ => {}
                }
            }
        }
    }

    match root {
        Some(root) if !tabs.is_empty() => Some(Session {
            root,
            tabs,
            active,
            panes,
        }),
        _ => None,
    }
}

/// Serialize a session in the format understood by [`parse`].
pub fn serialize(session: &Session) -> String {
    let mut text = String::new();

    text.push_str("root=");
    text.push_str(&session.root);
    text.push('\n');

    for tab in &session.tabs {
        text.push_str("tab=");
        text.push_str(tab);
        text.push('\n');
    }

    text.push_str("active=");
    text.push_str(&session.active.to_string());
    text.push('\n');

    for (name, visible) in &session.panes {
        text.push_str("pane=");
        text.push_str(name);
        text.push(':');
        text.push_str(if *visible { "shown" } else { "hidden" });
        text.push('\n');
    }

    text
}

/// Restore the parts of a session that still exist on disk.
///
/// Restored tabs, active index, `(path, dirty)` list and missing paths.
pub type RestoredSession = (Vec<String>, usize, Vec<(String, bool)>, Vec<String>);

/// The active index is clamped to the filtered tab list because the persisted
/// index may point at a document that has since been deleted.
pub fn restore(session: &Session, existing: &[String]) -> RestoredSession {
    let mut tabs = Vec::new();
    let mut missing = Vec::new();

    for tab in &session.tabs {
        if existing.iter().any(|path| path == tab) {
            tabs.push(tab.clone());
        } else {
            missing.push(tab.clone());
        }
    }

    let active = session.active.min(tabs.len().saturating_sub(1));

    (tabs, active, session.panes.clone(), missing)
}

/// Return the active tab, clamping an out-of-range persisted index.
pub fn active_tab(session: &Session) -> Option<&String> {
    let index = session.active.min(session.tabs.len().saturating_sub(1));
    session.tabs.get(index)
}

/// Build a short human-readable description of a session.
pub fn summary(session: &Session) -> String {
    let active = active_tab(session)
        .map(|tab| tab.as_str())
        .unwrap_or("none");

    format!(
        "{} tab(s), active {}, {} pane(s)",
        session.tabs.len(),
        active,
        session.panes.len()
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Session {
        Session {
            root: "C:/work".to_string(),
            tabs: vec![
                "C:/work/Main.kt".to_string(),
                "C:/work/Util.kt".to_string(),
                "C:/work/Build.kt".to_string(),
            ],
            active: 1,
            panes: vec![
                ("Project".to_string(), true),
                ("Terminal".to_string(), false),
            ],
        }
    }

    #[test]
    fn parse_full_session() {
        let text = "root=C:/work\ntab=C:/work/Main.kt\ntab=C:/work/Util.kt\nactive=1\npane=Project:shown\npane=Terminal:hidden\n";
        let session = parse(text).expect("session should parse");

        assert_eq!(session.root, "C:/work");
        assert_eq!(session.tabs, vec!["C:/work/Main.kt", "C:/work/Util.kt"]);
        assert_eq!(session.active, 1);
        assert_eq!(
            session.panes,
            vec![
                ("Project".to_string(), true),
                ("Terminal".to_string(), false)
            ]
        );
    }

    #[test]
    fn parse_missing_root_is_none() {
        assert!(parse("tab=Main.kt\nactive=0\n").is_none());
    }

    #[test]
    fn parse_missing_tabs_is_none() {
        assert!(parse("root=C:/work\nactive=0\n").is_none());
    }

    #[test]
    fn serialize_roundtrip() {
        let session = sample();
        let text = serialize(&session);

        assert_eq!(parse(&text), Some(session));
    }

    #[test]
    fn restore_keeps_existing_and_reports_missing() {
        let mut session = sample();
        session.active = 2;
        let existing = vec![
            "C:/work/Main.kt".to_string(),
            "C:/work/Build.kt".to_string(),
        ];

        let (tabs, active, panes, missing) = restore(&session, &existing);

        assert_eq!(tabs, vec!["C:/work/Main.kt", "C:/work/Build.kt"]);
        // Active was 2, but only two tabs survived: clamp to the last one.
        assert_eq!(active, 1);
        assert_eq!(panes, session.panes);
        assert_eq!(missing, vec!["C:/work/Util.kt"]);
    }

    #[test]
    fn active_index_is_clamped() {
        let mut session = sample();
        session.active = 99;

        assert_eq!(active_tab(&session), Some(&"C:/work/Build.kt".to_string()));

        let existing = vec!["C:/work/Main.kt".to_string()];
        let (_, active, _, _) = restore(&session, &existing);
        assert_eq!(active, 0);
    }

    #[test]
    fn active_tab_is_none_for_empty_session() {
        let session = Session {
            root: "C:/work".to_string(),
            tabs: Vec::new(),
            active: 7,
            panes: Vec::new(),
        };

        assert_eq!(active_tab(&session), None);
    }

    #[test]
    fn panes_keep_their_order() {
        let text = "root=C:/work\ntab=Main.kt\npane=Project:shown\npane=Terminal:hidden\npane=Build:shown\n";
        let session = parse(text).expect("session should parse");

        assert_eq!(
            session.panes,
            vec![
                ("Project".to_string(), true),
                ("Terminal".to_string(), false),
                ("Build".to_string(), true)
            ]
        );
        assert!(serialize(&session)
            .contains("pane=Project:shown\npane=Terminal:hidden\npane=Build:shown\n"));
    }

    #[test]
    fn summary_lists_tabs_active_and_panes() {
        let session = sample();

        assert_eq!(
            summary(&session),
            "3 tab(s), active C:/work/Util.kt, 2 pane(s)"
        );
    }

    #[test]
    fn empty_text_does_not_parse() {
        assert!(parse("").is_none());
    }
}
