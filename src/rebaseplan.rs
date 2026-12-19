//! Interactive rebase plan: parse, validate and reshape a git rebase todo list
//! (catalog RS-303).
//!
//! When a rebase stops for editing, git hands the user a todo file with one
//! command per line:
//!
//! ```text
//! pick 310154e Add the parser
//! squash 4a4b3c2 Fix a typo
//! exec ./gradlew :app:test
//! drop f0edc8a Experiment
//! ```
//!
//! [`Todo::parse`] turns that text into [`Entry`] values. Blank lines, lines
//! starting with `#` and the `noop` marker git writes for an empty rebase are
//! skipped; lines that cannot be understood become [`Problem`]s instead of
//! failing the whole file, so one typo never hides the rest of the plan.
//! Commands may be written in full or with git's one-letter aliases (`p`,
//! `s`, `x`, ...). Line endings are handled by `str::lines`, so CRLF todo files
//! and a missing final newline parse the same as Unix text.
//!
//! [`Todo::validate`] checks the semantic rules git enforces before running
//! the rebase: `squash`/`fixup` need a commit before them, a label must be
//! defined before `reset` or `merge` names it, labels must be unique, `exec`
//! needs a shell command, and only `fixup` and `merge` take an option token.
//!
//! The editing helpers ([`Todo::move_up`], [`Todo::move_down`],
//! [`Todo::move_entry`], [`Todo::set_command`], [`Todo::remove_entry`]) are
//! bounds-checked and never panic, which is what a list view needs while the
//! user drags rows around. [`Todo::autosquash`] performs the `--autosquash`
//! rearrangement driven by `fixup!` / `squash!` / `amend!` subjects, and
//! [`Todo::squash_groups`] shows which entries will end up in the same commit.
//!
//! The model is pure data: it never touches the file system, spawns git or
//! depends on the editor.

use std::fmt;

/// One command of a rebase todo list.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Command {
    /// Keep the commit and its message.
    Pick,
    /// Keep the commit but edit its message.
    Reword,
    /// Stop the rebase after applying the commit so it can be amended.
    Edit,
    /// Meld the commit into the previous one and edit the combined message.
    Squash,
    /// Meld the commit into the previous one, discarding its message.
    Fixup,
    /// Remove the commit.
    Drop,
    /// Run a shell command in the middle of the rebase.
    Exec,
    /// Stop the rebase so the user can inspect it.
    Break,
    /// Name the current position for a later `reset` or `merge`.
    Label,
    /// Jump back to a label.
    Reset,
    /// Merge a labelled commit into the current position.
    Merge,
    /// Update a reference after the rebase has run.
    UpdateRef,
}

impl Command {
    /// Every command in the order git's own help text lists them.
    pub const ALL: [Command; 12] = [
        Command::Pick,
        Command::Reword,
        Command::Edit,
        Command::Squash,
        Command::Fixup,
        Command::Drop,
        Command::Exec,
        Command::Break,
        Command::Label,
        Command::Reset,
        Command::Merge,
        Command::UpdateRef,
    ];

    /// Parse a canonical command name or its one-letter alias.
    ///
    /// Returns `None` for anything else, including the `noop` marker, which is
    /// not a command of its own.
    pub fn parse(word: &str) -> Option<Self> {
        Some(match word {
            "pick" | "p" => Command::Pick,
            "reword" | "r" => Command::Reword,
            "edit" | "e" => Command::Edit,
            "squash" | "s" => Command::Squash,
            "fixup" | "f" => Command::Fixup,
            "drop" | "d" => Command::Drop,
            "exec" | "x" => Command::Exec,
            "break" | "b" => Command::Break,
            "label" | "l" => Command::Label,
            "reset" | "t" => Command::Reset,
            "merge" | "m" => Command::Merge,
            "update-ref" | "u" => Command::UpdateRef,
            _ => return None,
        })
    }

    /// The full name written back by [`Todo::to_text`].
    pub fn canonical_name(self) -> &'static str {
        match self {
            Command::Pick => "pick",
            Command::Reword => "reword",
            Command::Edit => "edit",
            Command::Squash => "squash",
            Command::Fixup => "fixup",
            Command::Drop => "drop",
            Command::Exec => "exec",
            Command::Break => "break",
            Command::Label => "label",
            Command::Reset => "reset",
            Command::Merge => "merge",
            Command::UpdateRef => "update-ref",
        }
    }

    /// Whether the command names a commit: `pick`, `reword`, `edit`,
    /// `squash`, `fixup` or `drop`.
    pub fn is_commit(self) -> bool {
        matches!(
            self,
            Command::Pick
                | Command::Reword
                | Command::Edit
                | Command::Squash
                | Command::Fixup
                | Command::Drop
        )
    }

    /// Whether the command opens a commit of its own: `pick`, `reword` or
    /// `edit`.
    pub fn starts_commit(self) -> bool {
        matches!(self, Command::Pick | Command::Reword | Command::Edit)
    }

    /// Whether the command folds into the previous commit: `squash` or
    /// `fixup`.
    pub fn folds(self) -> bool {
        matches!(self, Command::Squash | Command::Fixup)
    }

    /// Whether the command drives the rebase script rather than a commit:
    /// `exec`, `break`, `label`, `reset`, `merge` or `update-ref`.
    pub fn is_action(self) -> bool {
        !self.is_commit()
    }
}

impl fmt::Display for Command {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.canonical_name())
    }
}

/// One parsed line of a rebase todo list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    /// What the line asks the rebase to do.
    pub command: Command,
    /// Modifier written before the target: `-C`/`-c` on `fixup`, or
    /// `-C <commit>`/`-c <commit>` on `merge`.
    pub option: Option<String>,
    /// Commit id or ref for commit commands, label name for `label`/`reset`/
    /// `merge`, and the reference for `update-ref`. Empty for `exec`/`break`.
    pub target: String,
    /// Everything after the target: the commit subject, the shell command of
    /// `exec`, or the trailing text of a `merge`/`update-ref`.
    pub argument: String,
    /// 1-based line in the source text the entry was parsed from. Zero for
    /// entries built by hand with [`Entry::new`].
    pub line: usize,
}

impl Entry {
    /// Build an entry with no option, no argument and no source line.
    pub fn new(command: Command, target: impl Into<String>) -> Self {
        Entry {
            command,
            option: None,
            target: target.into(),
            argument: String::new(),
            line: 0,
        }
    }

    /// The commit subject, or the empty string for non-commit commands.
    pub fn subject(&self) -> &str {
        if self.command.is_commit() {
            &self.argument
        } else {
            ""
        }
    }
}

/// A line the parser or the validator could not accept.
///
/// `line` is the 1-based source line, or zero when the problem concerns the
/// list as a whole (for example an empty todo).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Problem {
    pub line: usize,
    pub message: String,
}

impl Problem {
    fn new(line: usize, message: impl Into<String>) -> Self {
        Problem {
            line,
            message: message.into(),
        }
    }
}

impl fmt::Display for Problem {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.line == 0 {
            f.write_str(&self.message)
        } else {
            write!(f, "line {}: {}", self.line, self.message)
        }
    }
}

/// A parsed rebase todo list plus the lines that could not be parsed.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Todo {
    /// Commands in file order, with comments and blank lines removed.
    pub entries: Vec<Entry>,
    /// Lines [`Todo::parse`] skipped, with their line numbers.
    pub problems: Vec<Problem>,
}

impl Todo {
    /// Parse a rebase todo file.
    ///
    /// Parsing is deliberately lenient: a line that cannot be understood is
    /// recorded in [`Todo::problems`] and the rest of the file is still read.
    /// The text is never modified, so malformed content cannot be lost
    /// silently - the caller can show the original line from the problem.
    pub fn parse(text: &str) -> Todo {
        let mut todo = Todo::default();
        for (index, raw) in text.lines().enumerate() {
            let line = index + 1;
            let trimmed = raw.trim_start();
            if trimmed.is_empty() || trimmed.starts_with('#') || trimmed == "noop" {
                continue;
            }
            match parse_line(trimmed, line) {
                Ok(entry) => todo.entries.push(entry),
                Err(message) => todo.problems.push(Problem::new(line, message)),
            }
        }
        todo
    }

    /// Render the entries as a canonical todo file.
    ///
    /// Aliases are expanded, entries are separated by `\n` and every entry
    /// ends with a newline. Comments are not kept, so an empty todo renders as
    /// the empty string.
    pub fn to_text(&self) -> String {
        let mut out = String::new();
        for entry in &self.entries {
            out.push_str(entry.command.canonical_name());
            if let Some(option) = &entry.option {
                out.push(' ');
                out.push_str(option);
            }
            if !entry.target.is_empty() {
                out.push(' ');
                out.push_str(&entry.target);
            }
            if !entry.argument.is_empty() {
                out.push(' ');
                out.push_str(&entry.argument);
            }
            out.push('\n');
        }
        out
    }

    /// Check the semantic rules of an interactive rebase.
    ///
    /// Unlike [`Todo::parse`] this looks at the list as a whole: ordering of
    /// `squash`/`fixup`, label references, and the required operands of
    /// `exec`, `label`, `reset`, `merge` and `update-ref`. Problems carry the
    /// source line of the offending entry, or zero for an empty todo.
    pub fn validate(&self) -> Vec<Problem> {
        let mut problems = Vec::new();
        if self.entries.is_empty() {
            problems.push(Problem::new(
                0,
                "nothing to do: the todo list has no commands",
            ));
            return problems;
        }

        let mut labels: Vec<&str> = Vec::new();
        let mut has_commit = false;
        for entry in &self.entries {
            match entry.command {
                Command::Pick | Command::Reword | Command::Edit => has_commit = true,
                Command::Squash | Command::Fixup => {
                    if !has_commit {
                        problems.push(Problem::new(
                            entry.line,
                            format!(
                                "cannot '{}' without a previous commit",
                                entry.command.canonical_name()
                            ),
                        ));
                    }
                }
                Command::Drop => {}
                Command::Label => {
                    if entry.target.is_empty() {
                        problems.push(Problem::new(entry.line, "label needs a name"));
                    } else if labels.contains(&entry.target.as_str()) {
                        problems.push(Problem::new(
                            entry.line,
                            format!("duplicate label '{}'", entry.target),
                        ));
                    } else {
                        labels.push(&entry.target);
                    }
                }
                Command::Reset | Command::Merge => {
                    if entry.target.is_empty() {
                        problems.push(Problem::new(
                            entry.line,
                            format!("{} needs a label", entry.command.canonical_name()),
                        ));
                    } else if !labels.contains(&entry.target.as_str()) {
                        problems.push(Problem::new(
                            entry.line,
                            format!(
                                "{}: '{}' does not name an earlier label",
                                entry.command.canonical_name(),
                                entry.target
                            ),
                        ));
                    }
                }
                Command::Exec => {
                    if entry.argument.trim().is_empty() {
                        problems.push(Problem::new(entry.line, "exec needs a shell command"));
                    }
                }
                Command::UpdateRef => {
                    if entry.target.is_empty() {
                        problems.push(Problem::new(entry.line, "update-ref needs a reference"));
                    }
                }
                Command::Break => {}
            }

            if entry.option.is_some()
                && !matches!(entry.command, Command::Fixup | Command::Merge)
            {
                problems.push(Problem::new(
                    entry.line,
                    format!(
                        "{} does not take an option",
                        entry.command.canonical_name()
                    ),
                ));
            }
            if entry.command.is_commit() && entry.target.is_empty() {
                problems.push(Problem::new(
                    entry.line,
                    format!("{} needs a commit", entry.command.canonical_name()),
                ));
            }
        }
        problems
    }

    /// True when [`Todo::validate`] finds nothing.
    ///
    /// Parse problems recorded by [`Todo::parse`] are not re-checked; use
    /// [`Todo::all_problems`] for both kinds.
    pub fn is_valid(&self) -> bool {
        self.validate().is_empty()
    }

    /// Parse problems followed by validation problems.
    pub fn all_problems(&self) -> Vec<Problem> {
        let mut problems = self.problems.clone();
        problems.extend(self.validate());
        problems
    }

    /// Move the entry at `from` so it lands at index `to`.
    ///
    /// Returns `false` when either index is out of range or both are equal.
    /// The list is a plain sequence: callers decide whether a move crosses a
    /// meaningful boundary.
    pub fn move_entry(&mut self, from: usize, to: usize) -> bool {
        if from >= self.entries.len() || to >= self.entries.len() || from == to {
            return false;
        }
        let entry = self.entries.remove(from);
        self.entries.insert(to, entry);
        true
    }

    /// Move one entry one position towards the start. `false` at the top.
    pub fn move_up(&mut self, index: usize) -> bool {
        index > 0 && index < self.entries.len() && self.move_entry(index, index - 1)
    }

    /// Move one entry one position towards the end. `false` at the bottom.
    pub fn move_down(&mut self, index: usize) -> bool {
        index + 1 < self.entries.len() && self.move_entry(index, index + 1)
    }

    /// Change the command of one entry. `false` when `index` is out of range.
    pub fn set_command(&mut self, index: usize, command: Command) -> bool {
        match self.entries.get_mut(index) {
            Some(entry) => {
                entry.command = command;
                true
            }
            None => false,
        }
    }

    /// Remove and return one entry. `None` when `index` is out of range.
    pub fn remove_entry(&mut self, index: usize) -> Option<Entry> {
        if index < self.entries.len() {
            Some(self.entries.remove(index))
        } else {
            None
        }
    }

    /// Group the entries that end up as one commit.
    ///
    /// A `pick`, `reword` or `edit` opens a group; every following `squash`
    /// or `fixup` joins it. `drop` entries produce no commit at all, and
    /// `exec`/`break`/`label`/`reset`/`merge`/`update-ref` do not affect the
    /// grouping. A leading `squash`/`fixup` (invalid, but parsed) opens a
    /// group of its own so no entry is silently lost.
    pub fn squash_groups(&self) -> Vec<Group> {
        let mut groups: Vec<Group> = Vec::new();
        for (index, entry) in self.entries.iter().enumerate() {
            if entry.command.starts_commit() {
                groups.push(Group {
                    base: index,
                    folded: Vec::new(),
                });
            } else if entry.command.folds() {
                match groups.last_mut() {
                    Some(group) => group.folded.push(index),
                    None => groups.push(Group {
                        base: index,
                        folded: Vec::new(),
                    }),
                }
            }
        }
        groups
    }

    /// Number of commits the rebase will produce: one per [`Group`].
    pub fn resulting_commits(&self) -> usize {
        self.squash_groups().len()
    }

    /// Count the entries by family.
    pub fn summary(&self) -> Summary {
        let mut summary = Summary::default();
        for entry in &self.entries {
            summary.entries += 1;
            match entry.command {
                Command::Pick | Command::Reword | Command::Edit => summary.kept += 1,
                Command::Squash | Command::Fixup => summary.folded += 1,
                Command::Drop => summary.dropped += 1,
                _ => summary.actions += 1,
            }
        }
        summary
    }

    /// Apply git's `--autosquash` rearrangement.
    ///
    /// Entries whose subject starts with `fixup! `, `squash! ` or `amend! ` are
    /// moved directly after the commit named by the rest of the subject (an
    /// exact subject match wins over a prefix match, nearest commit first).
    /// The commands become `fixup`, `squash`, and `fixup -C` respectively.
    /// Returns whether anything moved or changed; calling it again on the
    /// result is a no-op.
    pub fn autosquash(&mut self) -> bool {
        let mut changed = false;
        // Each accepted move strictly reduces the number of out-of-place
        // entries, but a hard budget keeps a pathological list from looping.
        let limit = self.entries.len().saturating_mul(self.entries.len()) + 1;
        let mut moves = 0;
        while moves < limit {
            let Some(next) = next_autosquash_move(&self.entries) else {
                break;
            };
            let mut entry = self.entries.remove(next.from);
            entry.command = next.command;
            entry.option = next.option.map(str::to_string);
            self.entries.insert(next.to, entry);
            changed = true;
            moves += 1;
        }
        changed
    }
}

/// One commit of the rebase and the entries folded into it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Group {
    /// Index of the entry that opens the commit.
    pub base: usize,
    /// Indices of the entries folded into it, in order.
    pub folded: Vec<usize>,
}

/// Counts of the entry families in a [`Todo`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Summary {
    /// Total entries.
    pub entries: usize,
    /// `pick`, `reword` and `edit`.
    pub kept: usize,
    /// `squash` and `fixup`.
    pub folded: usize,
    /// `drop`.
    pub dropped: usize,
    /// `exec`, `break`, `label`, `reset`, `merge` and `update-ref`.
    pub actions: usize,
}

/// Split off the first whitespace-delimited word and return the trimmed rest.
fn split_word(text: &str) -> (&str, &str) {
    let text = text.trim_start();
    let end = text
        .find(|c: char| c.is_whitespace())
        .unwrap_or(text.len());
    let (word, rest) = text.split_at(end);
    (word, rest.trim_start())
}

/// Parse one non-comment, non-blank todo line.
fn parse_line(line: &str, number: usize) -> Result<Entry, String> {
    let (word, rest) = split_word(line);
    let command =
        Command::parse(word).ok_or_else(|| format!("unknown command '{word}'"))?;

    let mut entry = Entry::new(command, "");
    entry.line = number;

    match command {
        Command::Exec => {
            if rest.is_empty() {
                return Err("exec needs a shell command".to_string());
            }
            entry.argument = rest.to_string();
        }
        Command::Break => {
            entry.argument = rest.to_string();
        }
        Command::Label | Command::Reset | Command::UpdateRef => {
            let (target, argument) = split_word(rest);
            if target.is_empty() {
                return Err(format!("{} needs a name", command.canonical_name()));
            }
            entry.target = target.to_string();
            entry.argument = argument.to_string();
        }
        Command::Merge => {
            let mut rest = rest;
            loop {
                let (word, remainder) = split_word(rest);
                if word != "-C" && word != "-c" {
                    break;
                }
                let (sha, remainder) = split_word(remainder);
                if sha.is_empty() {
                    return Err("merge option needs a commit".to_string());
                }
                entry.option = Some(format!("{word} {sha}"));
                rest = remainder;
            }
            let (target, argument) = split_word(rest);
            if target.is_empty() {
                return Err("merge needs a label".to_string());
            }
            entry.target = target.to_string();
            entry.argument = argument.to_string();
        }
        Command::Pick
        | Command::Reword
        | Command::Edit
        | Command::Squash
        | Command::Fixup
        | Command::Drop => {
            let mut rest = rest;
            if command == Command::Fixup {
                let (word, remainder) = split_word(rest);
                if word == "-C" || word == "-c" {
                    entry.option = Some(word.to_string());
                    rest = remainder;
                }
            }
            let (target, argument) = split_word(rest);
            if target.is_empty() {
                return Err(format!("{} needs a commit", command.canonical_name()));
            }
            entry.target = target.to_string();
            entry.argument = argument.to_string();
        }
    }
    Ok(entry)
}

/// A planned autosquash move: reorder `from` to `to` and set the command.
struct AutoMove {
    from: usize,
    to: usize,
    command: Command,
    option: Option<&'static str>,
}

/// Classify an autosquash subject: `fixup! X` -> fixup, `squash! X` ->
/// squash, `amend! X` -> fixup that replaces the message.
fn autosquash_kind(subject: &str) -> Option<(Command, Option<&'static str>, &str)> {
    const PREFIXES: [(&str, Command, Option<&str>); 3] = [
        ("fixup! ", Command::Fixup, None),
        ("squash! ", Command::Squash, None),
        ("amend! ", Command::Fixup, Some("-C")),
    ];
    for (prefix, command, option) in PREFIXES {
        if let Some(target) = subject.strip_prefix(prefix) {
            let target = target.trim();
            if !target.is_empty() {
                return Some((command, option, target));
            }
        }
    }
    None
}

/// The nearest earlier commit whose subject is `target`.
///
/// An exact subject wins; otherwise the nearest commit whose subject starts
/// with the target is used, which matches how git shortens subjects.
fn find_autosquash_target(entries: &[Entry], before: usize, target: &str) -> Option<usize> {
    let mut prefix = None;
    for index in (0..before).rev() {
        let entry = &entries[index];
        if !entry.command.starts_commit() {
            continue;
        }
        if entry.argument == target {
            return Some(index);
        }
        if prefix.is_none() && entry.argument.starts_with(target) {
            prefix = Some(index);
        }
    }
    prefix
}

/// Find the next entry autosquash should move or convert, if any.
fn next_autosquash_move(entries: &[Entry]) -> Option<AutoMove> {
    for (index, entry) in entries.iter().enumerate() {
        if !entry.command.is_commit() {
            continue;
        }
        let Some((command, option, target)) = autosquash_kind(&entry.argument) else {
            continue;
        };
        let Some(base) = find_autosquash_target(entries, index, target) else {
            continue;
        };
        // Already inside the target's group: every entry between is folded.
        if entry.command.folds()
            && entries[base + 1..index]
                .iter()
                .all(|between| between.command.folds())
        {
            continue;
        }
        let mut to = base + 1;
        while to < entries.len() && entries[to].command.folds() {
            to += 1;
        }
        // Removing `index` shifts a destination after it one position left.
        if to > index {
            to -= 1;
        }
        if to == index && entry.command == command && entry.option.as_deref() == option {
            continue;
        }
        return Some(AutoMove {
            from: index,
            to,
            command,
            option,
        });
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = "\
pick 310154e Add the parser
pick 4a4b3c2 Fix a typo
squash 0f3c1d9 More tests

# Rebase 7d1f0aa..0f3c1d9 onto 7d1f0aa (3 commands)
#
# Commands:
# p, pick <commit> = use commit
# s, squash <commit> = use commit, but meld into previous commit
exec ./gradlew :app:test
drop f0edc8a Experiment
fixup -C 91ab22d Reuse the parser message
";

    fn strip_lines(entries: &[Entry]) -> Vec<(Command, Option<String>, String, String)> {
        entries
            .iter()
            .map(|entry| {
                (
                    entry.command,
                    entry.option.clone(),
                    entry.target.clone(),
                    entry.argument.clone(),
                )
            })
            .collect()
    }

    #[test]
    fn parses_a_git_todo() {
        let todo = Todo::parse(SAMPLE);
        assert!(todo.problems.is_empty());
        assert_eq!(todo.entries.len(), 6);

        assert_eq!(todo.entries[0].command, Command::Pick);
        assert_eq!(todo.entries[0].target, "310154e");
        assert_eq!(todo.entries[0].argument, "Add the parser");
        assert_eq!(todo.entries[0].line, 1);

        assert_eq!(todo.entries[2].command, Command::Squash);
        assert_eq!(todo.entries[2].target, "0f3c1d9");

        assert_eq!(todo.entries[3].command, Command::Exec);
        assert!(todo.entries[3].target.is_empty());
        assert_eq!(todo.entries[3].argument, "./gradlew :app:test");

        assert_eq!(todo.entries[4].command, Command::Drop);
        assert_eq!(todo.entries[4].argument, "Experiment");

        assert_eq!(todo.entries[5].command, Command::Fixup);
        assert_eq!(todo.entries[5].option.as_deref(), Some("-C"));
        assert_eq!(todo.entries[5].target, "91ab22d");
        assert!(todo.validate().is_empty());
    }

    #[test]
    fn parses_command_aliases() {
        let text = "\
p aaa one
r bbb two
e ccc three
s ddd four
f eee five
d fff six
x echo hi
b
l base
t base
m -C 123456 base # merged
u refs/heads/x
";
        let todo = Todo::parse(text);
        assert!(todo.problems.is_empty(), "{:?}", todo.problems);
        let commands: Vec<Command> = todo.entries.iter().map(|entry| entry.command).collect();
        assert_eq!(commands, Command::ALL.to_vec());
        for command in Command::ALL {
            assert_eq!(Command::parse(command.canonical_name()), Some(command));
        }

        assert_eq!(todo.entries[6].argument, "echo hi");
        assert_eq!(todo.entries[9].target, "base");
        assert_eq!(todo.entries[10].option.as_deref(), Some("-C 123456"));
        assert_eq!(todo.entries[10].target, "base");
        assert_eq!(todo.entries[10].argument, "# merged");
        assert_eq!(todo.entries[11].target, "refs/heads/x");
        assert!(todo.validate().is_empty());
    }

    #[test]
    fn round_trips_canonical_text() {
        let todo = Todo::parse(SAMPLE);
        let text = todo.to_text();
        let again = Todo::parse(&text);
        assert!(again.problems.is_empty());
        assert_eq!(strip_lines(&todo.entries), strip_lines(&again.entries));
        assert_eq!(again.to_text(), text);
    }

    #[test]
    fn handles_windows_line_endings_and_missing_final_newline() {
        let todo = Todo::parse("pick aaa one\r\n\r\n# note\r\npick bbb two");
        assert!(todo.problems.is_empty());
        assert_eq!(todo.entries.len(), 2);
        assert_eq!(todo.entries[0].argument, "one");
        assert_eq!(todo.entries[1].argument, "two");
        assert_eq!(todo.entries[1].line, 4);
    }

    #[test]
    fn reports_malformed_lines_and_keeps_the_rest() {
        let todo = Todo::parse("pick aaa ok\nfrobnicate xyz\npick\nsquash\nexec\n");
        assert_eq!(todo.entries.len(), 1);
        assert_eq!(todo.entries[0].target, "aaa");
        assert_eq!(todo.problems.len(), 4);
        assert_eq!(todo.problems[0].line, 2);
        assert!(todo.problems[0].message.contains("frobnicate"));
        assert_eq!(todo.problems[1].line, 3);
        assert_eq!(todo.problems[2].line, 4);
        assert_eq!(todo.problems[3].line, 5);
        assert_eq!(todo.problems[3].message, "exec needs a shell command");
        // Parse problems survive into the combined list.
        assert!(todo.all_problems().len() >= todo.problems.len());
    }

    #[test]
    fn ignores_comments_and_noop() {
        let todo = Todo::parse("# only a comment\n\nnoop\n   # indented\n\t\n");
        assert!(todo.entries.is_empty());
        assert!(todo.problems.is_empty());
    }

    #[test]
    fn empty_todo_is_invalid() {
        let todo = Todo::default();
        assert!(!todo.is_valid());
        let problems = todo.validate();
        assert_eq!(problems.len(), 1);
        assert_eq!(problems[0].line, 0);
        assert!(problems[0].message.contains("nothing to do"));
    }

    #[test]
    fn squash_and_fixup_need_a_commit() {
        let todo = Todo::parse("squash aaa one\npick bbb two\nfixup ccc three\n");
        let problems = todo.validate();
        assert_eq!(problems.len(), 1);
        assert_eq!(problems[0].line, 1);
        assert!(problems[0].message.contains("squash"));

        // A drop leaves no commit to fold into.
        let after_drop = Todo::parse("drop aaa one\nfixup bbb two\n");
        assert_eq!(after_drop.validate().len(), 1);

        let ok = Todo::parse("pick aaa one\nsquash bbb two\nfixup ccc three\n");
        assert!(ok.validate().is_empty());
        assert!(ok.is_valid());
    }

    #[test]
    fn labels_must_be_unique_and_defined_first() {
        let todo = Todo::parse("reset base\nlabel base\nlabel base\nmerge nope\n");
        let problems = todo.validate();
        assert_eq!(problems.len(), 3, "{problems:?}");
        assert_eq!(problems[0].line, 1);
        assert!(problems[0].message.contains("earlier label"));
        assert!(problems[1].message.contains("duplicate label"));
        assert!(problems[2].message.contains("earlier label"));
    }

    #[test]
    fn accepts_a_valid_label_reset_merge_script() {
        let text = "pick aaa one\nlabel base\nreset base\nmerge -C 123456 base # merged\n";
        let todo = Todo::parse(text);
        assert!(todo.validate().is_empty());
        assert_eq!(todo.entries[3].option.as_deref(), Some("-C 123456"));
        assert_eq!(todo.to_text(), text);
    }

    #[test]
    fn exec_needs_a_command() {
        let todo = Todo::parse("exec");
        assert_eq!(todo.entries.len(), 0);
        assert_eq!(todo.problems.len(), 1);

        let manual = Todo {
            entries: vec![Entry {
                command: Command::Exec,
                option: None,
                target: String::new(),
                argument: "   ".to_string(),
                line: 1,
            }],
            problems: Vec::new(),
        };
        let problems = manual.validate();
        assert_eq!(problems.len(), 1);
        assert!(problems[0].message.contains("exec"));
    }

    #[test]
    fn moves_are_bounds_checked() {
        let mut todo = Todo::parse("pick aaa one\npick bbb two\npick ccc three");
        assert!(!todo.move_up(0));
        assert!(!todo.move_down(2));
        assert!(!todo.move_entry(0, 3));
        assert!(!todo.move_entry(3, 0));
        assert!(!todo.move_entry(1, 1));

        assert!(todo.move_up(2));
        assert_eq!(todo.entries[1].target, "ccc");
        assert!(todo.move_down(0));
        assert_eq!(todo.entries[0].target, "ccc");
        assert_eq!(todo.entries[1].target, "aaa");
    }

    #[test]
    fn remove_and_set_command_are_bounds_checked() {
        let mut todo = Todo::parse("pick aaa one\npick bbb two");
        assert!(!todo.set_command(2, Command::Squash));
        assert!(todo.remove_entry(2).is_none());

        assert!(todo.set_command(0, Command::Reword));
        assert_eq!(todo.entries[0].command, Command::Reword);
        assert_eq!(todo.remove_entry(0).unwrap().target, "aaa");
        assert_eq!(todo.entries.len(), 1);
    }

    #[test]
    fn groups_fold_squash_and_fixup_into_the_previous_commit() {
        let todo = Todo::parse("pick a\nsquash b\nfixup c\ndrop d\npick e\nreword f\n");
        let groups = todo.squash_groups();
        assert_eq!(groups.len(), 3);
        assert_eq!(groups[0].base, 0);
        assert_eq!(groups[0].folded, vec![1, 2]);
        assert_eq!(groups[1].base, 4);
        assert!(groups[1].folded.is_empty());
        assert_eq!(groups[2].base, 5);
        assert_eq!(todo.resulting_commits(), 3);
    }

    #[test]
    fn autosquash_moves_fixups_after_their_target() {
        let mut todo = Todo::parse(
            "pick aaa Add the parser\n\
             pick bbb Fix the crash\n\
             pick ccc fixup! Add the parser\n\
             pick ddd squash! Fix the crash\n",
        );
        assert!(todo.autosquash());
        let subjects: Vec<&str> = todo
            .entries
            .iter()
            .map(|entry| entry.argument.as_str())
            .collect();
        assert_eq!(
            subjects,
            [
                "Add the parser",
                "fixup! Add the parser",
                "Fix the crash",
                "squash! Fix the crash",
            ]
        );
        assert_eq!(todo.entries[1].command, Command::Fixup);
        assert_eq!(todo.entries[3].command, Command::Squash);
        // Idempotent once everything is in place.
        assert!(!todo.autosquash());
    }

    #[test]
    fn autosquash_converts_amend_to_fixup_with_message() {
        let mut todo = Todo::parse("pick aaa Add the parser\npick bbb amend! Add the parser\n");
        assert!(todo.autosquash());
        assert_eq!(todo.entries[1].command, Command::Fixup);
        assert_eq!(todo.entries[1].option.as_deref(), Some("-C"));
        assert!(!todo.autosquash());
    }

    #[test]
    fn autosquash_chains_multiple_fixups() {
        let mut todo =
            Todo::parse("pick aaa Base\npick bbb fixup! Base\npick ccc fixup! Base\n");
        assert!(todo.autosquash());
        let targets: Vec<&str> = todo
            .entries
            .iter()
            .map(|entry| entry.target.as_str())
            .collect();
        assert_eq!(targets, ["aaa", "bbb", "ccc"]);
        assert_eq!(todo.entries[1].command, Command::Fixup);
        assert_eq!(todo.entries[2].command, Command::Fixup);
    }

    #[test]
    fn autosquash_without_a_target_changes_nothing() {
        let mut todo = Todo::parse("pick aaa One\npick bbb fixup! Missing\n");
        assert!(!todo.autosquash());
        assert_eq!(todo.entries[1].command, Command::Pick);
    }

    #[test]
    fn summary_counts_each_command_family() {
        let todo = Todo::parse(
            "pick a\nreword b\nsquash c\nfixup d\ndrop e\nexec echo\nbreak\n\
             label l\nreset l\nmerge l\nupdate-ref refs/x\n",
        );
        let summary = todo.summary();
        assert_eq!(summary.entries, 11);
        assert_eq!(summary.kept, 2);
        assert_eq!(summary.folded, 2);
        assert_eq!(summary.dropped, 1);
        assert_eq!(summary.actions, 6);
    }

    #[test]
    fn fixup_message_flags_round_trip() {
        let text = "fixup -c aaa Keep this message\nfixup -C bbb Use that message\n";
        let todo = Todo::parse(text);
        assert!(todo.problems.is_empty());
        assert_eq!(todo.entries[0].option.as_deref(), Some("-c"));
        assert_eq!(todo.entries[1].option.as_deref(), Some("-C"));
        assert_eq!(todo.to_text(), text);
    }

    #[test]
    fn merge_options_round_trip() {
        let text = "pick aaa one\nlabel base\nmerge -c 123456 base # keep\n";
        let todo = Todo::parse(text);
        assert!(todo.problems.is_empty());
        assert_eq!(todo.entries[2].option.as_deref(), Some("-c 123456"));
        assert_eq!(todo.entries[2].target, "base");
        assert_eq!(todo.to_text(), text);
    }

    #[test]
    fn unicode_subjects_survive() {
        let text = "pick aaa Ünïcode ✨ 消息\n";
        let todo = Todo::parse(text);
        assert!(todo.problems.is_empty());
        assert_eq!(todo.entries[0].argument, "Ünïcode ✨ 消息");
        assert_eq!(todo.to_text(), text);
    }

    #[test]
    fn junk_input_never_panics() {
        let long = "pick aaa subject\n".repeat(50);
        let samples: Vec<&str> = vec![
            "",
            "\n\n\n",
            "pick",
            "pick ",
            " ",
            "#",
            "exec",
            "merge -C",
            "merge -C 123",
            "fixup -C",
            "label",
            "\0\0\0",
            "pick a\u{0}b",
            "🎉 pick",
            "pick 🎉 🎉",
            "squash\nsquash\nsquash",
            "merge -c a b # x\nreset b",
            "p a\np b\nf c",
            &long,
            "pick\taaa\tTabs",
            "update-ref",
            "break extra words",
            "noop\nnoop",
            "pick aaa one\r\npick bbb two",
        ];
        for sample in samples {
            let mut todo = Todo::parse(sample);
            let _ = todo.validate();
            let _ = todo.all_problems();
            let _ = todo.is_valid();
            let _ = todo.summary();
            let _ = todo.squash_groups();
            let _ = todo.resulting_commits();
            let _ = todo.autosquash();
            let text = todo.to_text();
            let _ = Todo::parse(&text);
        }
    }
}
