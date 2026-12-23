//! LLDB console command handling for the native debugger.
//!
//! The debugger console sends whatever the user typed to LLDB and then shows
//! the plain-text transcript that comes back. This module splits that
//! transcript into the command and its output, keeps a recallable command
//! history, and provides the small validation and summary helpers the console
//! UI needs.
//!
//! Only the standard library is used, so the module compiles standalone.

/// Prompt LLDB prints before every command and after every result.
const PROMPT: &str = "(lldb)";

/// Prefix LLDB uses for a failed command.
const ERROR: &str = "error:";

/// One command sent to LLDB and the transcript it produced.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommandResult {
    /// Command text after the `(lldb)` prompt.
    pub command: String,
    /// Output lines between this prompt and the next one.
    pub output: Vec<String>,
    /// First `error:` line, when the command failed.
    pub error: Option<String>,
}

/// Parse the first command in an LLDB console transcript.
///
/// A prompt line such as `(lldb) threads` starts a result. Everything after it
/// is output until the next prompt, which starts the following command and is
/// ignored here. Text before the first prompt is debugger chatter and is
/// skipped as well. The first `error:` line is recorded in [`CommandResult::error`]
/// and is also kept in the output because it is part of what the user saw.
pub fn parse_output(text: &str) -> CommandResult {
    let mut result = CommandResult {
        command: String::new(),
        output: Vec::new(),
        error: None,
    };
    let mut in_output = false;
    for line in text.lines() {
        if let Some(command) = prompt_command(line) {
            if in_output {
                // A second prompt belongs to the next command. The rest of
                // the transcript is not part of this result.
                break;
            }
            result.command = command.to_string();
            in_output = true;
            continue;
        }
        if !in_output {
            // Banner or stray text before the first prompt.
            continue;
        }
        if result.error.is_none() && line.starts_with(ERROR) {
            // Keep the first error: later ones are usually consequences of it.
            result.error = Some(line.to_string());
        }
        result.output.push(line.to_string());
    }
    result
}

/// Return the command after a prompt, or `None` when `line` is not a prompt.
fn prompt_command(line: &str) -> Option<&str> {
    let rest = line.trim_start().strip_prefix(PROMPT)?;
    Some(rest.trim())
}

/// Collect commands in order, collapsing consecutive duplicates.
///
/// Repeating the same command twice in a row is common while stepping through
/// a debugger session, but it only deserves one history entry.
pub fn history(results: &[CommandResult]) -> Vec<String> {
    let mut commands = Vec::new();
    for result in results {
        if commands.last() != Some(&result.command) {
            commands.push(result.command.clone());
        }
    }
    commands
}

/// Recall a history entry counted from the end: `0` is the newest command.
pub fn recall(history: &[String], index: usize) -> Option<&String> {
    // Count from the end without `len() - index`, which would underflow for
    // an out-of-range index.
    let position = history.len().checked_sub(index)?.checked_sub(1)?;
    history.get(position)
}

/// Check that a command is not empty after trimming surrounding whitespace.
pub fn validate(command: &str) -> Result<(), String> {
    if command.trim().is_empty() {
        Err("command must not be empty".to_string())
    } else {
        Ok(())
    }
}

/// Return every output line that starts with `error:`.
pub fn error_lines(result: &CommandResult) -> Vec<&str> {
    result
        .output
        .iter()
        .filter(|line| line.starts_with(ERROR))
        .map(String::as_str)
        .collect()
}

/// One-line overview of a set of command results.
pub fn summary(results: &[CommandResult]) -> String {
    let failed = results
        .iter()
        .filter(|result| result.error.is_some())
        .count();
    format!("{} command(s), {} failed", results.len(), failed)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn result(command: &str, output: &[&str], error: Option<&str>) -> CommandResult {
        CommandResult {
            command: command.to_string(),
            output: output.iter().map(|line| line.to_string()).collect(),
            error: error.map(str::to_string),
        }
    }

    #[test]
    fn parses_one_command_with_output() {
        let parsed = parse_output(
            "(lldb) threads\n\
             thread #1: tid = 123, main\n\
             thread #2: tid = 456, worker\n",
        );
        assert_eq!(parsed.command, "threads");
        assert_eq!(
            parsed.output,
            vec!["thread #1: tid = 123, main", "thread #2: tid = 456, worker"]
        );
        assert_eq!(parsed.error, None);
    }

    #[test]
    fn parses_error_and_keeps_first() {
        let parsed = parse_output(
            "(lldb) bad-command\n\
             error: invalid command\n\
             error: second failure\n",
        );
        assert_eq!(parsed.command, "bad-command");
        assert_eq!(parsed.error.as_deref(), Some("error: invalid command"));
        assert_eq!(
            parsed.output,
            vec!["error: invalid command", "error: second failure"]
        );
    }

    #[test]
    fn parses_only_first_of_two_prompts() {
        let parsed = parse_output("(lldb) first\none\n(lldb) second\ntwo\n");
        assert_eq!(parsed.command, "first");
        assert_eq!(parsed.output, vec!["one"]);
    }

    #[test]
    fn history_collapses_consecutive_duplicates() {
        let results = vec![
            result("next", &[], None),
            result("next", &[], None),
            result("step", &[], None),
            result("next", &[], None),
            result("next", &[], None),
        ];
        assert_eq!(history(&results), vec!["next", "step", "next"]);
    }

    #[test]
    fn recall_counts_from_newest() {
        let commands = vec![
            "first".to_string(),
            "second".to_string(),
            "third".to_string(),
        ];
        assert_eq!(recall(&commands, 0), Some(&"third".to_string()));
        assert_eq!(recall(&commands, 1), Some(&"second".to_string()));
        assert_eq!(recall(&commands, 2), Some(&"first".to_string()));
        assert_eq!(recall(&commands, 3), None);
    }

    #[test]
    fn validate_rejects_empty_command() {
        assert!(validate("   ").is_err());
        assert_eq!(validate(" threads "), Ok(()));
    }

    #[test]
    fn error_lines_lists_every_error() {
        let parsed = result(
            "bad",
            &["ok", "error: one", "more", "error: two"],
            Some("error: one"),
        );
        assert_eq!(error_lines(&parsed), vec!["error: one", "error: two"]);
    }

    #[test]
    fn summary_counts_commands_and_failures() {
        let results = vec![
            result("threads", &["thread #1"], None),
            result("bad", &["error: nope"], Some("error: nope")),
            result("bt", &[], None),
        ];
        assert_eq!(summary(&results), "3 command(s), 1 failed");
    }

    #[test]
    fn empty_text_yields_empty_result() {
        let parsed = parse_output("");
        assert_eq!(parsed.command, "");
        assert!(parsed.output.is_empty());
        assert_eq!(parsed.error, None);
    }
}
