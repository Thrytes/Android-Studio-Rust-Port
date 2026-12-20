//! Run to cursor: resume execution and stop at a temporary location.
//!
//! The debugger has no dedicated "run to cursor" primitive, so the IDE
//! emulates it: put a temporary breakpoint on the cursor line, continue, and
//! delete the breakpoint once it is hit. A temporary breakpoint leaves the
//! user's own breakpoints untouched, which is why the plan carries the id of
//! the temporary breakpoint for a later [`restore_plan`].
//!
//! Lines are 1-based to match the editor gutter and the line numbers the
//! debugger reports.

/// Trimmed lines that only carry structure and are never worth stopping on.
const STRUCTURAL_ONLY: [&str; 4] = ["{", "}", ")", "} else {"];

/// Number of lines in `text`, using the same `lines` split as the editor.
fn line_count(text: &str) -> usize {
    text.lines().count()
}

/// Remove comments from `line`, tracking `/* ... */` state in `in_block`.
///
/// The state has to flow from the top of the file: a line in the middle of a
/// block comment owns no code, even though it may look like a statement. A
/// `//` marker ends the line, so a `/*` inside it must not open a block.
fn strip_comments(line: &str, in_block: &mut bool) -> String {
    let mut code = String::new();
    let mut rest = line;
    loop {
        if *in_block {
            match rest.find("*/") {
                Some(end) => {
                    *in_block = false;
                    rest = &rest[end + 2..];
                }
                None => break,
            }
        } else {
            match (rest.find("/*"), rest.find("//")) {
                (Some(block), Some(slash)) if slash < block => {
                    code.push_str(&rest[..slash]);
                    break;
                }
                (Some(block), _) => {
                    code.push_str(&rest[..block]);
                    *in_block = true;
                    rest = &rest[block + 2..];
                }
                (None, Some(slash)) => {
                    code.push_str(&rest[..slash]);
                    break;
                }
                (None, None) => {
                    code.push_str(rest);
                    break;
                }
            }
        }
    }
    code
}

/// The code on `line` with block comments removed, or `None` if it does not exist.
fn code_on_line(text: &str, line: usize) -> Option<String> {
    if line == 0 {
        return None;
    }
    let mut in_block = false;
    for (index, raw) in text.lines().enumerate() {
        let code = strip_comments(raw, &mut in_block);
        if index + 1 == line {
            return Some(code);
        }
    }
    None
}

/// Whether `line` exists and holds something the debugger can stop on.
///
/// Blank lines, brace-only lines and comment lines are skipped by run to
/// cursor because a breakpoint there would never be reported as a location.
pub fn executable_line(text: &str, line: usize) -> bool {
    let Some(code) = code_on_line(text, line) else {
        return false;
    };
    let trimmed = code.trim();
    if trimmed.is_empty() || STRUCTURAL_ONLY.contains(&trimmed) {
        return false;
    }
    // A remaining `//` can only be a comment line: code before it was kept.
    !trimmed.starts_with("//")
}

/// First executable line at or after `from` (1-based).
pub fn next_executable(text: &str, from: usize) -> Option<usize> {
    let start = from.max(1);
    (start..=line_count(text)).find(|&line| executable_line(text, line))
}

/// A persistent breakpoint command for the debugger console.
pub fn breakpoint_command(path: &str, line: usize) -> String {
    format!("break {path}:{line}")
}

/// A temporary breakpoint command; the debugger removes it when it is hit.
pub fn temporary_breakpoint(path: &str, line: usize) -> String {
    format!("tbreak {path}:{line}")
}

/// Commands that resume execution and stop on the cursor line.
///
/// The cursor line is used as-is: if it is not executable the user gets an
/// error instead of silently stopping somewhere else.
pub fn plan(path: &str, text: &str, cursor_line: usize) -> Result<Vec<String>, String> {
    if !executable_line(text, cursor_line) {
        return Err(format!("line {cursor_line} is not executable"));
    }
    Ok(vec![
        temporary_breakpoint(path, cursor_line),
        "continue".to_string(),
    ])
}

/// Nearest executable line to `cursor`: forward first, then backward.
///
/// Forward matches "run to cursor" semantics (execution only moves down); the
/// backward fallback keeps a cursor below the last statement usable.
pub fn nearest_executable(text: &str, cursor: usize) -> Option<usize> {
    if let Some(line) = next_executable(text, cursor) {
        return Some(line);
    }
    let start = cursor.min(line_count(text));
    (1..=start).rev().find(|&line| executable_line(text, line))
}

/// One run-to-cursor plan: where it will stop and the commands to run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunToCursor {
    /// Executable line chosen for the temporary breakpoint.
    pub line: usize,
    /// `tbreak ...` followed by `continue`.
    pub commands: Vec<String>,
}

/// Like [`plan`], but snaps to the nearest executable line.
///
/// Clicking a blank, brace-only or comment line is common, so the IDE picks
/// the nearest statement instead of refusing. `Err` when the file has no
/// executable line at all.
pub fn plan_nearest(
    path: &str,
    text: &str,
    cursor_line: usize,
) -> Result<RunToCursor, String> {
    let line = nearest_executable(text, cursor_line.max(1))
        .ok_or_else(|| format!("no executable line near {cursor_line}"))?;
    Ok(RunToCursor {
        line,
        commands: vec![temporary_breakpoint(path, line), "continue".to_string()],
    })
}

/// Command that removes the temporary breakpoint once execution stopped.
pub fn restore_plan(temporary_id: &str) -> String {
    format!("delete {temporary_id}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn statement_line_is_executable() {
        let text = "fn main() {\n    let x = 1;\n}\n";
        assert!(executable_line(text, 2));
    }

    #[test]
    fn comment_lines_are_not_executable() {
        let text = "// note\n    // indented note\n/* block\n   still block */\nlet y = 2;\n";
        assert!(!executable_line(text, 1));
        assert!(!executable_line(text, 2));
        assert!(!executable_line(text, 3));
        assert!(!executable_line(text, 4));
        assert!(executable_line(text, 5));
    }

    #[test]
    fn brace_only_lines_are_not_executable() {
        for (index, line) in ["{", "}", ")", "} else {"].iter().enumerate() {
            assert!(!executable_line(line, 1), "line {}: {line}", index + 1);
        }
    }

    #[test]
    fn blank_and_missing_lines_are_not_executable() {
        let text = "\n   \n\t\n";
        for line in 1..=3 {
            assert!(!executable_line(text, line));
        }
        // Past the end, and the invalid 0 line.
        assert!(!executable_line(text, 4));
        assert!(!executable_line(text, 0));
    }

    #[test]
    fn next_executable_skips_comments() {
        let text = "// header\n\n{\n    int x = 0;\n}\n";
        assert_eq!(next_executable(text, 1), Some(4));
        assert_eq!(next_executable(text, 4), Some(4));
    }

    #[test]
    fn next_executable_none_at_end() {
        let text = "// only a comment\n";
        assert_eq!(next_executable(text, 1), None);
        assert_eq!(next_executable("", 1), None);
    }

    #[test]
    fn breakpoint_command_formats_path_and_line() {
        assert_eq!(
            breakpoint_command("src/main.rs", 12),
            "break src/main.rs:12"
        );
    }

    #[test]
    fn temporary_breakpoint_formats_path_and_line() {
        assert_eq!(
            temporary_breakpoint("src/main.rs", 12),
            "tbreak src/main.rs:12"
        );
    }

    #[test]
    fn plan_ok_sets_temporary_breakpoint_and_continues() {
        let text = "fn main() {\n    let x = 1;\n}\n";
        assert_eq!(
            plan("src/main.rs", text, 2),
            Ok(vec![
                "tbreak src/main.rs:2".to_string(),
                "continue".to_string()
            ])
        );
    }

    #[test]
    fn plan_err_reports_non_executable_line() {
        let text = "fn main() {\n    // nothing\n}\n";
        assert_eq!(
            plan("src/main.rs", text, 2),
            Err("line 2 is not executable".to_string())
        );
    }

    #[test]
    fn restore_plan_deletes_temporary_breakpoint() {
        assert_eq!(restore_plan("3"), "delete 3");
    }

    #[test]
    fn nearest_executable_prefers_forward_then_backward() {
        let text = "// header\n\n    let x = 1;\n\n}\n";
        assert_eq!(nearest_executable(text, 1), Some(3));
        assert_eq!(nearest_executable(text, 3), Some(3));
        // Past the last statement: the closest one above.
        assert_eq!(nearest_executable(text, 99), Some(3));
        assert_eq!(nearest_executable("// only\n", 1), None);
    }

    #[test]
    fn plan_nearest_snaps_and_returns_the_chosen_line() {
        let text = "fn main() {\n    // note\n    let x = 1;\n}\n";
        assert_eq!(
            plan_nearest("Main.kt", text, 2),
            Ok(RunToCursor {
                line: 3,
                commands: vec!["tbreak Main.kt:3".to_string(), "continue".to_string()],
            })
        );
        // A cursor on the last brace still finds the statement above.
        assert_eq!(plan_nearest("Main.kt", text, 4).unwrap().line, 3);
        assert_eq!(
            plan_nearest("Main.kt", "// nothing\n", 1),
            Err("no executable line near 1".to_string())
        );
    }
}
