//! Interactive rebase plan for the VCS tool window (RS-303).
//!
//! An interactive rebase edits a todo list: every line says what happens to
//! one commit, and the order of the lines is the order of the new history.
//!
//! ```text
//! pick abc1234 Add the parser
//! reword def5678 Fix the parser message
//! squash 0123abc Tighten the parser tests
//! drop 4567890 Dead experiment
//! ```
//!
//! [`parse`] reads such a list into [`Step`]s, [`todo`] writes it back (the
//! caller reorders the vector to reorder commits), and [`conflicts`] finds
//! steps that cannot be applied as written. [`recovery`] maps the state after
//! a stopped rebase to the git commands that continue, skip or abort it, and
//! [`summary`] is the one-line status for the window.

/// What happens to one commit during the rebase.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Op {
    /// Keep the commit as it is.
    Pick,
    /// Combine the commit into the previous one, keeping both messages.
    Squash,
    /// Keep the commit but edit its message.
    Reword,
    /// Remove the commit.
    Drop,
}

impl Op {
    /// Todo keyword for this op.
    fn word(self) -> &'static str {
        match self {
            Op::Pick => "pick",
            Op::Squash => "squash",
            Op::Reword => "reword",
            Op::Drop => "drop",
        }
    }
}

/// One line of the rebase todo list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Step {
    pub op: Op,
    pub commit: String,
    pub message: String,
}

/// Parse a todo list into steps, in todo order.
///
/// Comments, blank lines and commands this plan does not model (`exec`,
/// `label`, `fixup`, ...) are skipped; one-letter aliases (`p`, `s`, `r`, `d`)
/// are accepted because git itself writes them.
pub fn parse(text: &str) -> Vec<Step> {
    text.lines().filter_map(parse_line).collect()
}

/// Parse one todo line; `None` for comments, blanks and unknown commands.
fn parse_line(line: &str) -> Option<Step> {
    let line = line.trim();
    // Comments carry the rebase instructions and the original commit list.
    if line.is_empty() || line.starts_with('#') {
        return None;
    }

    let (op_word, rest) = take_token(line);
    let op = op_from(op_word)?;
    let (commit, rest) = take_token(rest);
    if commit.is_empty() {
        return None;
    }

    // The message is the remainder of the line; inner spacing is kept so a
    // parse/todo round trip does not rewrite the user's text.
    Some(Step {
        op,
        commit: commit.to_string(),
        message: rest.trim_end().to_string(),
    })
}

/// Split the first whitespace-delimited token off `text`.
fn take_token(text: &str) -> (&str, &str) {
    let text = text.trim_start();
    match text.find(char::is_whitespace) {
        Some(index) => (&text[..index], text[index..].trim_start()),
        None => (text, ""),
    }
}

/// Map a todo keyword or its one-letter alias to an op.
fn op_from(word: &str) -> Option<Op> {
    match word.to_ascii_lowercase().as_str() {
        "pick" | "p" => Some(Op::Pick),
        "squash" | "s" => Some(Op::Squash),
        "reword" | "r" => Some(Op::Reword),
        "drop" | "d" => Some(Op::Drop),
        // `fixup`, `exec`, `label`, `merge` and the like are not modeled:
        // silently treating them as one of the four ops would change history.
        _ => None,
    }
}

/// Render steps as `git-rebase-todo` lines, ending with a newline each.
///
/// The order of `steps` is the order of the rebase, so reordering the slice
/// is how the window reorders commits.
pub fn todo(steps: &[Step]) -> String {
    let mut out = String::new();
    for step in steps {
        out.push_str(step.op.word());
        out.push(' ');
        out.push_str(&step.commit);

        // A todo line is one line: a message with a line break would turn
        // the remainder into a command of its own.
        let message = step.message.replace('\n', " ").replace('\r', " ");
        let message = message.trim();
        if !message.is_empty() {
            out.push(' ');
            out.push_str(message);
        }
        out.push('\n');
    }
    out
}

/// Commits whose step cannot be applied as written.
///
/// A kept commit (pick, reword, squash) with an empty message stops the
/// rebase: there is nothing to record for it. Dropped commits are excluded
/// because their message is never used.
pub fn conflicts(steps: &[Step]) -> Vec<String> {
    steps
        .iter()
        .filter(|step| step.op != Op::Drop && step.message.trim().is_empty())
        .map(|step| step.commit.clone())
        .collect()
}

/// Git commands that recover from a stopped rebase, best first.
///
/// `state` is the text git printed when it stopped, or a short token such as
/// `conflict`, `empty` or `done`. Classification is by keyword, so full
/// messages ("CONFLICT (content): ...", "Successfully rebased ...") work too.
pub fn recovery(step: &Step, state: &str) -> Vec<String> {
    match classify(state) {
        // A finished rebase has nothing left to recover.
        RebaseState::Done => Vec::new(),
        // An empty step has no change to apply: skipping drops it and moves on.
        RebaseState::Empty => vec!["git rebase --skip".to_string()],
        // A dropped step conflicts for the commits around it, not for its own
        // content, so skipping it is the shortest way forward.
        RebaseState::Conflict if step.op == Op::Drop => vec![
            "git rebase --skip".to_string(),
            "git rebase --abort".to_string(),
        ],
        // Resolved conflicts continue; the commit can also be skipped or the
        // whole rebase aborted back to the original branch.
        RebaseState::Conflict => vec![
            "git rebase --continue".to_string(),
            "git rebase --skip".to_string(),
            "git rebase --abort".to_string(),
        ],
        // Unknown state: abort is the only action that cannot make it worse.
        RebaseState::Unknown => vec!["git rebase --abort".to_string()],
    }
}

/// What a stopped rebase is waiting for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum RebaseState {
    Conflict,
    Empty,
    Done,
    Unknown,
}

/// Classify the state text by keyword.
fn classify(state: &str) -> RebaseState {
    let state = state.to_ascii_lowercase();
    if state.contains("done")
        || state.contains("finished")
        || state.contains("complete")
        || state.contains("success")
    {
        RebaseState::Done
    } else if state.contains("empty")
        || state.contains("no changes")
        || state.contains("nothing to commit")
    {
        // Checked before conflicts: an empty step is often reported together
        // with the conflict that produced it, and skipping is the right move.
        RebaseState::Empty
    } else if state.contains("conflict")
        || state.contains("unmerged")
        || state.contains("stop")
        || state.contains("resolve")
        || state.contains("could not apply")
    {
        RebaseState::Conflict
    } else {
        RebaseState::Unknown
    }
}

/// One-line plan status, e.g. `4 step(s): 1 pick, 1 squash, 1 reword, 1 drop`.
pub fn summary(steps: &[Step]) -> String {
    let mut parts = Vec::new();
    for op in [Op::Pick, Op::Squash, Op::Reword, Op::Drop] {
        let count = steps.iter().filter(|step| step.op == op).count();
        if count > 0 {
            parts.push(format!("{count} {}", op.word()));
        }
    }

    if parts.is_empty() {
        "0 step(s)".to_string()
    } else {
        format!("{} step(s): {}", steps.len(), parts.join(", "))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn step(op: Op, commit: &str, message: &str) -> Step {
        Step {
            op,
            commit: commit.to_string(),
            message: message.to_string(),
        }
    }

    const TODO: &str = "\
pick abc1234 Add the parser
reword def5678 Fix the parser message
squash 0123abc Tighten the parser tests
drop 4567890 Dead experiment
";

    #[test]
    fn parse_full_todo() {
        assert_eq!(
            parse(TODO),
            vec![
                step(Op::Pick, "abc1234", "Add the parser"),
                step(Op::Reword, "def5678", "Fix the parser message"),
                step(Op::Squash, "0123abc", "Tighten the parser tests"),
                step(Op::Drop, "4567890", "Dead experiment"),
            ]
        );
    }

    #[test]
    fn parse_skips_comments_blanks_and_unknown_commands() {
        let text = "\
# Rebase abc1234..def5678 onto abc1234 (3 commands)
exec make test

pick abc1234 keep me
label onto
";
        assert_eq!(parse(text), vec![step(Op::Pick, "abc1234", "keep me")]);
    }

    #[test]
    fn parse_aliases_and_missing_message() {
        assert_eq!(
            parse("p abc1234\ns def5678\nr 0123abc\nd 4567890\n"),
            vec![
                step(Op::Pick, "abc1234", ""),
                step(Op::Squash, "def5678", ""),
                step(Op::Reword, "0123abc", ""),
                step(Op::Drop, "4567890", ""),
            ]
        );
    }

    #[test]
    fn parse_keeps_message_spacing() {
        let parsed = parse("pick abc1234  two  spaces\n");
        assert_eq!(parsed[0].message, "two  spaces");
    }

    #[test]
    fn todo_round_trips() {
        let steps = parse(TODO);
        assert_eq!(parse(&todo(&steps)), steps);
    }

    #[test]
    fn todo_renders_lines() {
        let steps = vec![
            step(Op::Pick, "abc1234", "Add"),
            step(Op::Drop, "def5678", ""),
        ];
        assert_eq!(todo(&steps), "pick abc1234 Add\ndrop def5678\n");
    }

    #[test]
    fn todo_flattens_multiline_message() {
        let steps = vec![step(Op::Reword, "abc1234", "title\nbody")];

        assert_eq!(todo(&steps), "reword abc1234 title body\n");
        // The flattened line parses back as exactly one step.
        assert_eq!(parse(&todo(&steps)).len(), 1);
    }

    #[test]
    fn todo_empty_plan_is_empty() {
        assert_eq!(todo(&[]), "");
    }

    #[test]
    fn conflicts_flags_kept_steps_without_message() {
        let steps = vec![
            step(Op::Pick, "abc1234", ""),
            step(Op::Squash, "def5678", "  "),
            step(Op::Reword, "0123abc", "message"),
            step(Op::Drop, "4567890", ""),
        ];

        assert_eq!(conflicts(&steps), vec!["abc1234", "def5678"]);
    }

    #[test]
    fn recovery_conflict_offers_continue_first() {
        let commands = recovery(
            &step(Op::Pick, "abc1234", "Add"),
            "CONFLICT (content): Merge conflict in src/a.rs",
        );

        assert_eq!(
            commands,
            vec![
                "git rebase --continue",
                "git rebase --skip",
                "git rebase --abort",
            ]
        );
    }

    #[test]
    fn recovery_conflict_on_drop_skips_first() {
        let commands = recovery(&step(Op::Drop, "abc1234", ""), "conflict");

        assert_eq!(commands, vec!["git rebase --skip", "git rebase --abort"]);
    }

    #[test]
    fn recovery_empty_skips() {
        let commands = recovery(
            &step(Op::Pick, "abc1234", "Add"),
            "The previous cherry-pick is now empty",
        );

        assert_eq!(commands, vec!["git rebase --skip"]);
    }

    #[test]
    fn recovery_done_has_nothing_to_do() {
        let step = step(Op::Pick, "abc1234", "Add");

        assert!(recovery(&step, "Successfully rebased and updated refs/heads/main.").is_empty());
        assert!(recovery(&step, "done").is_empty());
    }

    #[test]
    fn recovery_unknown_aborts() {
        assert_eq!(
            recovery(&step(Op::Pick, "abc1234", "Add"), "waiting"),
            vec!["git rebase --abort"]
        );
    }

    #[test]
    fn summary_counts_ops() {
        assert_eq!(
            summary(&parse(TODO)),
            "4 step(s): 1 pick, 1 squash, 1 reword, 1 drop"
        );
        assert_eq!(summary(&[]), "0 step(s)");
    }
}
