//! Temporary (one-shot) breakpoints for the debugger (RS-611).
//!
//! A temporary breakpoint suspends the debugger exactly once: after the first
//! visit it removes itself, so a run-to-cursor style breakpoint cannot stop the
//! same location again. Locations are written `path:line`; the line marker is
//! the last colon, because a Windows path such as `C:\proj\Main.kt` already
//! contains one. Everything is std only, so the file compiles on its own as a
//! crate root.

/// One temporary breakpoint and its visit state.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TempBreakpoint {
    pub path: String,
    pub line: usize,
    /// How many visits were recorded for this breakpoint.
    pub hits: u32,
    /// Set once the breakpoint was consumed by its first hit.
    pub removed: bool,
}

/// Parse `path:line` entries, one per text line.
///
/// Blank lines and lines without a numeric line marker are ignored. The result
/// is sorted by path, then line, so callers get a stable order regardless of
/// the order the user typed the entries in.
pub fn parse(text: &str) -> Vec<TempBreakpoint> {
    let mut breakpoints = Vec::new();
    for entry in text.lines() {
        let entry = entry.trim();
        if entry.is_empty() {
            continue;
        }
        // Why: split on the last colon so `C:\proj\Main.kt:12` keeps its drive
        // prefix as part of the path.
        let Some((path, line)) = entry.rsplit_once(':') else {
            continue;
        };
        let path = path.trim();
        let Ok(line) = line.trim().parse::<usize>() else {
            continue;
        };
        if path.is_empty() {
            continue;
        }
        breakpoints.push(TempBreakpoint {
            path: path.to_string(),
            line,
            hits: 0,
            removed: false,
        });
    }
    breakpoints.sort_by(|a, b| a.path.cmp(&b.path).then(a.line.cmp(&b.line)));
    breakpoints
}

/// Record one visit to a temporary breakpoint.
///
/// Returns the updated breakpoint and whether the debugger should suspend. Only
/// the first visit suspends; the breakpoint is removed afterwards, so later
/// visits return `false`.
pub fn hit(breakpoint: &TempBreakpoint) -> (TempBreakpoint, bool) {
    let suspends = !breakpoint.removed && breakpoint.hits == 0;
    let updated = TempBreakpoint {
        path: breakpoint.path.clone(),
        line: breakpoint.line,
        // Saturate instead of overflowing if a caller keeps hitting a removed
        // breakpoint; the visit count is informational only.
        hits: breakpoint.hits.saturating_add(1),
        removed: true,
    };
    (updated, suspends)
}

/// Breakpoints that were not removed yet, in their original order.
pub fn remaining<'a>(breakpoints: &'a [TempBreakpoint]) -> Vec<&'a TempBreakpoint> {
    breakpoints
        .iter()
        .filter(|breakpoint| !breakpoint.removed)
        .collect()
}

/// Check a breakpoint before it is installed in the debugger.
pub fn validate(breakpoint: &TempBreakpoint) -> Result<(), String> {
    if breakpoint.path.trim().is_empty() {
        return Err("breakpoint path is empty".to_string());
    }
    if breakpoint.line == 0 {
        return Err("breakpoint line must be greater than zero".to_string());
    }
    Ok(())
}

/// One-line status for the debugger UI.
pub fn summary(breakpoints: &[TempBreakpoint]) -> String {
    let removed = breakpoints
        .iter()
        .filter(|breakpoint| breakpoint.removed)
        .count();
    format!(
        "{} temporary breakpoint(s), {removed} removed",
        breakpoints.len()
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn breakpoint(path: &str, line: usize) -> TempBreakpoint {
        TempBreakpoint {
            path: path.to_string(),
            line,
            hits: 0,
            removed: false,
        }
    }

    #[test]
    fn parse_reads_entries_sorted_by_path_then_line() {
        let parsed = parse("Main.kt:12\nUtil.kt:3\nMain.kt:7\n");
        let locations: Vec<(&str, usize)> = parsed
            .iter()
            .map(|breakpoint| (breakpoint.path.as_str(), breakpoint.line))
            .collect();
        assert_eq!(
            locations,
            vec![("Main.kt", 7), ("Main.kt", 12), ("Util.kt", 3)]
        );
        assert!(parsed.iter().all(|b| b.hits == 0 && !b.removed));
    }

    #[test]
    fn parse_keeps_windows_drive_prefixes_and_skips_bad_lines() {
        let parsed = parse("C:\\proj\\Main.kt:4\n\nno-line\n:9\nOther.kt:x\n");
        assert_eq!(parsed.len(), 1);
        assert_eq!(parsed[0].path, "C:\\proj\\Main.kt");
        assert_eq!(parsed[0].line, 4);
    }

    #[test]
    fn validate_accepts_a_normal_breakpoint() {
        assert_eq!(validate(&breakpoint("Main.kt", 1)), Ok(()));
    }

    #[test]
    fn validate_rejects_line_zero() {
        assert_eq!(
            validate(&breakpoint("Main.kt", 0)),
            Err("breakpoint line must be greater than zero".to_string())
        );
    }

    #[test]
    fn validate_rejects_an_empty_path() {
        assert!(validate(&breakpoint("", 3)).is_err());
    }

    #[test]
    fn first_hit_suspends_and_removes_the_breakpoint() {
        let (updated, suspends) = hit(&breakpoint("Main.kt", 12));
        assert!(suspends);
        assert!(updated.removed);
        assert_eq!(updated.hits, 1);
    }

    #[test]
    fn second_hit_does_not_suspend() {
        let (first, _) = hit(&breakpoint("Main.kt", 12));
        let (second, suspends) = hit(&first);
        assert!(!suspends);
        assert!(second.removed);
        assert_eq!(second.hits, 2);
    }

    #[test]
    fn remaining_keeps_only_unremoved_breakpoints() {
        let fresh = breakpoint("Main.kt", 1);
        let (removed, _) = hit(&breakpoint("Util.kt", 2));
        let all = vec![fresh, removed];
        let left = remaining(&all);
        assert_eq!(left.len(), 1);
        assert_eq!(left[0].path, "Main.kt");
    }

    #[test]
    fn summary_counts_breakpoints_and_removed_ones() {
        let (removed, _) = hit(&breakpoint("Util.kt", 2));
        let all = vec![breakpoint("Main.kt", 1), removed];
        assert_eq!(summary(&all), "2 temporary breakpoint(s), 1 removed");
    }

    #[test]
    fn empty_input_has_no_breakpoints() {
        assert!(parse("").is_empty());
        assert!(remaining(&[]).is_empty());
        assert_eq!(summary(&[]), "0 temporary breakpoint(s), 0 removed");
    }
}
