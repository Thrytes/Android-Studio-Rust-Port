//! Read-only state of a file, the way the editor shows it.
//!
//! A file can be read-only because of its permissions on disk or because an
//! attribute marks it so. The editor needs to display that, decide whether it
//! is editable, and react when the state changes underneath it. Everything is
//! std only and never touches the filesystem itself - callers pass in what
//! they observed.

/// Snapshot of whether a file can currently be edited.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileState {
    pub path: String,
    pub readonly: bool,
    /// Why the file is read-only; `None` when it is editable.
    pub reason: Option<String>,
}

/// Build the state from the writable flag of the file's permissions.
pub fn from_permissions(path: &str, writable: bool) -> FileState {
    // Only a read-only file carries a reason, so editable states stay clean.
    if writable {
        FileState {
            path: path.to_string(),
            readonly: false,
            reason: None,
        }
    } else {
        FileState {
            path: path.to_string(),
            readonly: true,
            reason: Some("file permissions".to_string()),
        }
    }
}

/// Build the state from a version-control style attribute.
///
/// Accepts the long and short spellings (`readonly`, `ro`, `r`); anything
/// else - including `rw` - means the file is writable.
pub fn parse(path: &str, attribute: &str) -> FileState {
    let readonly = matches!(
        attribute.trim().to_ascii_lowercase().as_str(),
        "readonly" | "ro" | "r"
    );
    FileState {
        path: path.to_string(),
        readonly,
        // The attribute, not the disk permissions, is what made it read-only.
        reason: if readonly {
            Some("attribute".to_string())
        } else {
            None
        },
    }
}

/// Whether the file can be edited right now.
pub fn editable(state: &FileState) -> bool {
    !state.readonly
}

/// One-line label for the editor status: `editable` or `read-only (reason)`.
pub fn describe(state: &FileState) -> String {
    if editable(state) {
        "editable".to_string()
    } else {
        // An unknown reason should still render, so fall back instead of unwrapping.
        let reason = state.reason.as_deref().unwrap_or("unknown");
        format!("read-only ({reason})")
    }
}

/// React to a permission change observed after `state` was taken.
///
/// Returns the updated state and a message for the user. The reason for a
/// newly read-only file is "file permissions", because that is what changed.
pub fn react(state: &FileState, now_writable: bool) -> (FileState, String) {
    if now_writable && state.readonly {
        let updated = from_permissions(&state.path, true);
        (updated, "file became writable".to_string())
    } else if !now_writable && !state.readonly {
        let updated = from_permissions(&state.path, false);
        (updated, "file became read-only".to_string())
    } else {
        (state.clone(), "no change".to_string())
    }
}

/// Aggregate counts for a batch of files: `3 file(s): 2 editable, 1 read-only`.
pub fn summary(states: &[FileState]) -> String {
    let readonly = states.iter().filter(|state| state.readonly).count();
    // Derive editable from the total so the two counts always add up.
    let editable = states.len() - readonly;
    format!(
        "{} file(s): {} editable, {} read-only",
        states.len(),
        editable,
        readonly
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn permissions_both_ways() {
        let writable = from_permissions("a.txt", true);
        assert_eq!(writable.path, "a.txt");
        assert!(!writable.readonly);
        assert_eq!(writable.reason, None);

        let readonly = from_permissions("a.txt", false);
        assert!(readonly.readonly);
        assert_eq!(readonly.reason.as_deref(), Some("file permissions"));
    }

    #[test]
    fn parse_readonly_spellings() {
        assert!(parse("a.txt", "readonly").readonly);
        assert!(parse("a.txt", "ro").readonly);
        assert!(parse("a.txt", "r").readonly);
        assert_eq!(parse("a.txt", "ro").reason.as_deref(), Some("attribute"));
    }

    #[test]
    fn parse_rw_is_writable() {
        let state = parse("a.txt", "rw");
        assert!(!state.readonly);
        assert_eq!(state.reason, None);
        assert!(editable(&state));
    }

    #[test]
    fn editable_tracks_readonly() {
        assert!(editable(&from_permissions("a.txt", true)));
        assert!(!editable(&from_permissions("a.txt", false)));
    }

    #[test]
    fn describe_both_reasons() {
        assert_eq!(describe(&from_permissions("a.txt", true)), "editable");
        assert_eq!(
            describe(&from_permissions("a.txt", false)),
            "read-only (file permissions)"
        );
        assert_eq!(describe(&parse("a.txt", "ro")), "read-only (attribute)");
    }

    #[test]
    fn react_becomes_writable() {
        let state = from_permissions("a.txt", false);
        let (updated, message) = react(&state, true);
        assert!(!updated.readonly);
        assert_eq!(updated.reason, None);
        assert_eq!(message, "file became writable");
    }

    #[test]
    fn react_no_change() {
        let state = from_permissions("a.txt", true);
        let (updated, message) = react(&state, true);
        assert_eq!(updated, state);
        assert_eq!(message, "no change");
    }

    #[test]
    fn summary_counts() {
        let states = [
            from_permissions("a.txt", true),
            parse("b.txt", "ro"),
            from_permissions("c.txt", true),
        ];
        assert_eq!(summary(&states), "3 file(s): 2 editable, 1 read-only");
    }

    #[test]
    fn summary_empty() {
        assert_eq!(summary(&[]), "0 file(s): 0 editable, 0 read-only");
    }
}
