//! Git bisect assistant: session state, console parsing and command building.
//!
//! Bisect is Git's binary search over history: it checks out a candidate
//! commit, the user says whether that commit is good or bad, and the range
//! shrinks until a single commit is left. The IDE drives that loop, and this
//! module is the pure model behind it - it never runs Git itself.
//!
//! The formats read here are the plain text Git prints:
//!
//! ```text
//! Bisecting: 7 revisions left to test after this (roughly 3 steps)
//! [1a2b3c4] Subject of the candidate commit
//! 1a2b3c4 is the first bad commit
//! commit 1a2b3c4d5e6f...
//! Author: A U Thor <author@example.com>
//! Date:   Mon Jan 1 12:00:00 2026 +0000
//!
//!     Subject of the culprit
//! The merge base 9f8e7d6 is bad.
//! warning: bisecting only with a bad commit
//! fatal: You need to start by "git bisect start"
//! ```
//!
//! and the session log written by `git bisect log`:
//!
//! ```text
//! git bisect start
//! # bad: [1a2b3c4] Broken build
//! git bisect bad 1a2b3c4
//! # good: [0d1c2b3] Last known good
//! git bisect good 0d1c2b3
//! # first bad commit: [1a2b3c4] Broken build
//! ```
//!
//! Everything is plain string work, so it is testable without a repository
//! and malformed output yields fewer parsed facts instead of a panic.

/// A commit as bisect shows it: an object name and its subject.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Revision {
    /// Abbreviated or full object name.
    pub hash: String,
    /// First line of the commit message; empty when Git printed only a hash.
    pub subject: String,
}

impl Revision {
    /// A revision from any pair of string-like values.
    pub fn new(hash: impl Into<String>, subject: impl Into<String>) -> Self {
        Self {
            hash: hash.into(),
            subject: subject.into(),
        }
    }

    /// The object name clipped to the usual seven characters.
    pub fn short(&self) -> &str {
        self.hash.get(..7).unwrap_or(&self.hash)
    }

    /// `short subject`, or just the short name when the subject is empty.
    pub fn label(&self) -> String {
        if self.subject.is_empty() {
            self.short().to_string()
        } else {
            format!("{} {}", self.short(), self.subject)
        }
    }
}

/// Stage of one bisect session.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Phase {
    /// No session running (never started, or stopped by an error).
    #[default]
    Idle,
    /// A range is narrowing and Git waits for a verdict on the candidate.
    Searching,
    /// Bisect identified the first bad commit.
    Found,
    /// The session was reset and the original checkout restored.
    Reset,
}

/// Verdict the user gives for the candidate commit.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verdict {
    /// The bug is not present here.
    Good,
    /// The bug is present here.
    Bad,
    /// The commit cannot be built or tested; bisect picks a neighbor.
    Skip,
}

impl Verdict {
    /// The `git bisect` verb for this verdict.
    pub fn verb(self) -> &'static str {
        match self {
            Verdict::Good => "good",
            Verdict::Bad => "bad",
            Verdict::Skip => "skip",
        }
    }
}

/// Everything known about the running bisect session.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Session {
    /// Where the session is.
    pub phase: Phase,
    /// Candidate Git checked out and wants a verdict for.
    pub current: Option<Revision>,
    /// Revisions still to test after `current`.
    pub revisions_left: usize,
    /// Git's own "roughly N steps" estimate, when it printed one.
    pub steps_left: Option<usize>,
    /// Revisions already marked good, in the order they were marked.
    pub good: Vec<String>,
    /// Revisions already marked bad.
    pub bad: Vec<String>,
    /// Revisions skipped because they could not be tested.
    pub skipped: Vec<String>,
    /// First bad commit, once bisect found it.
    pub culprit: Option<Revision>,
    /// Branch or commit `git bisect reset` should return to.
    pub origin: Option<String>,
    /// Number of verdicts recorded through [`Session::mark`].
    pub tested: usize,
    /// Warnings Git printed, oldest first.
    pub notes: Vec<String>,
    /// Last fatal or error message.
    pub error: Option<String>,
}

impl Session {
    /// An idle session.
    pub fn new() -> Self {
        Self::default()
    }

    /// A session is active while a range is being narrowed.
    pub fn is_active(&self) -> bool {
        self.phase == Phase::Searching
    }

    /// The culprit has been identified.
    pub fn is_found(&self) -> bool {
        self.phase == Phase::Found
    }

    /// Feed one chunk of `git bisect` console output into the session.
    ///
    /// Chunks are read line by line, so callers should pass complete lines.
    /// Unknown and malformed lines are ignored: mixed output from hints,
    /// progress and the shell is safe to pass through unfiltered.
    pub fn apply(&mut self, output: &str) {
        // The culprit is announced by hash first, then described by a commit
        // block whose indented first line is the subject.
        let mut culprit_block = false;

        for raw in output.lines() {
            let line = raw.strip_suffix('\r').unwrap_or(raw);
            let trimmed = line.trim();

            if culprit_block {
                if trimmed.is_empty() {
                    continue;
                }
                if let Some(hash) = trimmed.strip_prefix("commit ") {
                    if let Some(culprit) = self.culprit.as_mut() {
                        culprit.hash = hash.trim().to_string();
                    }
                    continue;
                }
                if trimmed.starts_with("Author:")
                    || trimmed.starts_with("Date:")
                    || trimmed.starts_with("Merge:")
                {
                    continue;
                }
                if line.starts_with(' ') || line.starts_with('\t') {
                    if let Some(culprit) = self.culprit.as_mut() {
                        if culprit.subject.is_empty() {
                            culprit.subject = trimmed.to_string();
                        }
                    }
                    culprit_block = false;
                    continue;
                }
                culprit_block = false;
            }

            if trimmed.is_empty() {
                continue;
            }

            // "Bisecting: 7 revisions left to test after this (roughly 3 steps)"
            // or "Bisecting: a merge base must be tested" without counts.
            if let Some(rest) = trimmed.strip_prefix("Bisecting: ") {
                self.phase = Phase::Searching;
                self.current = None;
                if let Some((left, tail)) = rest.split_once(" revisions left") {
                    self.revisions_left = left.trim().parse().unwrap_or(0);
                    self.steps_left = tail
                        .split_once("roughly ")
                        .and_then(|(_, steps)| steps.split_whitespace().next())
                        .and_then(|steps| steps.parse().ok());
                }
                continue;
            }

            // "[1a2b3c4] Subject" - the candidate to test.
            if let Some(rest) = trimmed.strip_prefix('[') {
                if let Some((hash, subject)) = rest.split_once(']') {
                    let hash = hash.trim();
                    let looks_like_object = hash.len() >= 4
                        && hash.chars().all(|ch| ch.is_ascii_hexdigit());
                    if looks_like_object {
                        self.current = Some(Revision::new(hash, subject.trim()));
                        self.phase = Phase::Searching;
                        continue;
                    }
                }
            }

            // "1a2b3c4 is the first bad commit"
            if let Some(hash) = trimmed.strip_suffix(" is the first bad commit") {
                let hash = hash.trim();
                if !hash.is_empty() {
                    self.culprit = Some(Revision::new(hash, ""));
                    self.phase = Phase::Found;
                    self.current = None;
                    culprit_block = true;
                }
                continue;
            }

            // "The merge base 9f8e7d6 is bad."
            if let Some(rest) = trimmed.strip_prefix("The merge base ") {
                if let Some(hash) = rest.strip_suffix(" is bad.") {
                    self.notes.push(format!("merge base {} is bad", hash.trim()));
                    continue;
                }
            }

            if let Some(rest) = trimmed.strip_prefix("warning: ") {
                self.notes.push(rest.trim().to_string());
                continue;
            }

            if let Some(rest) = trimmed
                .strip_prefix("fatal: ")
                .or_else(|| trimmed.strip_prefix("error: "))
            {
                let rest = rest.trim();
                self.error = Some(rest.to_string());
                // The common "not in a bisect" failure means no session is open.
                if rest.contains("git bisect start") {
                    self.phase = Phase::Idle;
                }
                continue;
            }
        }
    }

    /// Record the verdict for the current candidate.
    ///
    /// Returns the command that reports it to Git, or `None` when there is no
    /// candidate to mark. The candidate is cleared, so a second call without
    /// fresh output does nothing.
    pub fn mark(&mut self, verdict: Verdict) -> Option<String> {
        let revision = self.current.take()?;
        let command = mark_command(verdict, Some(&revision.hash));
        match verdict {
            Verdict::Good => self.good.push(revision.hash),
            Verdict::Bad => self.bad.push(revision.hash),
            Verdict::Skip => self.skipped.push(revision.hash),
        }
        self.tested += 1;
        Some(command)
    }

    /// The command that ends the session and restores the original checkout.
    pub fn reset_command(&self) -> String {
        reset_command(self.origin.as_deref())
    }

    /// Mark the session finished, as after `git bisect reset`.
    pub fn finish(&mut self) {
        self.phase = Phase::Reset;
        self.current = None;
    }

    /// One-line status for the tool window.
    pub fn summary(&self) -> String {
        match self.phase {
            Phase::Idle => match &self.error {
                Some(error) => format!("Bisect: {error}"),
                None => "Bisect not started".to_string(),
            },
            Phase::Searching => match &self.current {
                Some(revision) => format!(
                    "Bisecting {} ({} revisions left)",
                    revision.label(),
                    self.revisions_left
                ),
                None => "Bisecting...".to_string(),
            },
            Phase::Found => match &self.culprit {
                Some(revision) => format!("First bad commit: {}", revision.label()),
                None => "First bad commit found".to_string(),
            },
            Phase::Reset => "Bisect finished".to_string(),
        }
    }

    /// Rebuild a session from `git bisect log` text.
    ///
    /// Only the annotations carry state; the logged commands are kept by
    /// [`parse_log`] for replay but do not change the rebuilt session.
    pub fn from_log(text: &str) -> Self {
        let mut session = Session::new();
        let mut marked = false;
        for entry in parse_log(text) {
            match entry {
                LogEntry::Command(_) => {}
                LogEntry::Marked { verdict, revision } => {
                    marked = true;
                    match verdict {
                        Verdict::Good => session.good.push(revision.hash),
                        Verdict::Bad => session.bad.push(revision.hash),
                        Verdict::Skip => session.skipped.push(revision.hash),
                    }
                }
                LogEntry::FirstBad(revision) => {
                    session.culprit = Some(revision);
                    session.phase = Phase::Found;
                }
            }
        }
        if marked && session.phase != Phase::Found {
            session.phase = Phase::Searching;
        }
        session
    }
}

/// One line worth keeping from `git bisect log`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LogEntry {
    /// A `git bisect ...` command, exactly as logged.
    Command(String),
    /// A `# good: [...]`, `# bad: [...]` or `# skipped: [...]` annotation.
    Marked { verdict: Verdict, revision: Revision },
    /// The closing `# first bad commit: [...]` annotation.
    FirstBad(Revision),
}

/// Parse a `git bisect log` into commands and annotations, in file order.
///
/// Comment lines that are not bisect annotations and stray text are ignored.
pub fn parse_log(text: &str) -> Vec<LogEntry> {
    let mut entries = Vec::new();
    for raw in text.lines() {
        let line = raw.strip_suffix('\r').unwrap_or(raw).trim();
        if line.is_empty() {
            continue;
        }
        if let Some(command) = line.strip_prefix("git bisect ") {
            entries.push(LogEntry::Command(format!("git bisect {}", command.trim())));
            continue;
        }
        let Some(comment) = line.strip_prefix('#') else {
            continue;
        };
        let comment = comment.trim();
        if let Some(revision) = comment.strip_prefix("first bad commit:").and_then(parse_revision) {
            entries.push(LogEntry::FirstBad(revision));
        } else if let Some(revision) = comment.strip_prefix("bad:").and_then(parse_revision) {
            entries.push(LogEntry::Marked {
                verdict: Verdict::Bad,
                revision,
            });
        } else if let Some(revision) = comment.strip_prefix("good:").and_then(parse_revision) {
            entries.push(LogEntry::Marked {
                verdict: Verdict::Good,
                revision,
            });
        } else if let Some(revision) = comment.strip_prefix("skipped:").and_then(parse_revision) {
            entries.push(LogEntry::Marked {
                verdict: Verdict::Skip,
                revision,
            });
        }
    }
    entries
}

/// `[hash] subject` from a log annotation.
fn parse_revision(text: &str) -> Option<Revision> {
    let rest = text.trim().strip_prefix('[')?;
    let (hash, subject) = rest.split_once(']')?;
    let hash = hash.trim();
    if hash.is_empty() {
        return None;
    }
    Some(Revision::new(hash, subject.trim()))
}

/// The logged commands, one per line, ready for `git bisect replay`.
///
/// Annotations are dropped because replay re-derives them from the commands.
pub fn replay_script(entries: &[LogEntry]) -> String {
    let mut script = String::new();
    for entry in entries {
        if let LogEntry::Command(command) = entry {
            script.push_str(command);
            script.push('\n');
        }
    }
    script
}

/// `git bisect start`, optionally seeding the range with a bad revision and
/// one or more good ones.
///
/// Git reads the first positional as bad and the rest as good, so the good
/// list is only appended when a bad revision is present.
pub fn start_command(bad: Option<&str>, good: &[&str]) -> String {
    let mut command = String::from("git bisect start");
    let Some(bad) = bad.map(str::trim).filter(|bad| !bad.is_empty()) else {
        return command;
    };
    command.push(' ');
    command.push_str(bad);
    for good in good {
        let good = good.trim();
        if !good.is_empty() {
            command.push(' ');
            command.push_str(good);
        }
    }
    command
}

/// `git bisect <verb> [revision]` for one verdict.
///
/// Without a revision Git judges the currently checked-out commit.
pub fn mark_command(verdict: Verdict, revision: Option<&str>) -> String {
    match revision.map(str::trim).filter(|revision| !revision.is_empty()) {
        Some(revision) => format!("git bisect {} {revision}", verdict.verb()),
        None => format!("git bisect {}", verdict.verb()),
    }
}

/// `git bisect reset [origin]` restores the checkout from before the session.
pub fn reset_command(origin: Option<&str>) -> String {
    match origin.map(str::trim).filter(|origin| !origin.is_empty()) {
        Some(origin) => format!("git bisect reset {origin}"),
        None => "git bisect reset".to_string(),
    }
}

/// `git bisect run <script>` automates the loop with an exit-code script.
pub fn run_command(script: &str) -> String {
    let script = script.trim();
    if script.is_empty() {
        "git bisect run".to_string()
    } else {
        format!("git bisect run {script}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn revision(hash: &str, subject: &str) -> Revision {
        Revision::new(hash, subject)
    }

    // --- console output -------------------------------------------------

    #[test]
    fn apply_reads_next_candidate() {
        let output = "\
Bisecting: 7 revisions left to test after this (roughly 3 steps)
[1a2b3c4] Fix the parser
";
        let mut session = Session::new();
        session.apply(output);

        assert_eq!(session.phase, Phase::Searching);
        assert_eq!(session.revisions_left, 7);
        assert_eq!(session.steps_left, Some(3));
        assert_eq!(session.current, Some(revision("1a2b3c4", "Fix the parser")));
        assert!(session.is_active());
    }

    #[test]
    fn apply_reads_candidate_without_counts() {
        let mut session = Session::new();
        session.apply("[abc1234] Only a hash line\n");

        assert_eq!(session.phase, Phase::Searching);
        assert_eq!(session.revisions_left, 0);
        assert_eq!(session.steps_left, None);
        assert_eq!(session.current, Some(revision("abc1234", "Only a hash line")));
    }

    #[test]
    fn apply_reads_culprit_block() {
        let output = "\
1a2b3c4 is the first bad commit
commit 1a2b3c4d5e6f708192a3b4c5d6e7f8091a2b3c4d
Author: A U Thor <author@example.com>
Date:   Mon Jan 1 12:00:00 2026 +0000

    Break the parser
";
        let mut session = Session::new();
        session.apply(output);

        assert_eq!(session.phase, Phase::Found);
        assert_eq!(session.current, None);
        assert!(session.is_found());
        // The commit block carries the full object name and the subject.
        assert_eq!(
            session.culprit,
            Some(revision(
                "1a2b3c4d5e6f708192a3b4c5d6e7f8091a2b3c4d",
                "Break the parser"
            ))
        );
    }

    #[test]
    fn apply_reads_merge_base_warning() {
        let mut session = Session::new();
        session.apply(
            "The merge base 9f8e7d6 is bad.\n\
             This means the bug has been fixed between 9f8e7d6 and [1a2b3c4].\n",
        );

        assert_eq!(session.notes, vec!["merge base 9f8e7d6 is bad".to_string()]);
    }

    #[test]
    fn apply_reads_warning_and_error() {
        let mut session = Session::new();
        session.apply("warning: bisecting only with a bad commit\n");
        assert_eq!(session.notes, vec!["bisecting only with a bad commit".to_string()]);

        session.apply("error: invalid reference: nope\n");
        assert_eq!(session.error.as_deref(), Some("invalid reference: nope"));
    }

    #[test]
    fn apply_fatal_not_started_returns_to_idle() {
        let mut session = Session::new();
        session.apply("Bisecting: 3 revisions left to test after this (roughly 2 steps)\n");
        assert_eq!(session.phase, Phase::Searching);

        session.apply("fatal: You need to start by \"git bisect start\"\n");
        assert_eq!(session.phase, Phase::Idle);
        assert_eq!(
            session.error.as_deref(),
            Some("You need to start by \"git bisect start\"")
        );
    }

    #[test]
    fn apply_ignores_malformed_lines() {
        let mut session = Session::new();
        session.apply(
            "Bisecting:\n\
             Bisecting: x revisions left to test after this (roughly y steps)\n\
             []\n\
             [abc\n\
             [[[ ]]]\n\
             fatal:\n\
             error:\n\
             \u{1f600} strange\n",
        );

        // Unreadable counts fall back to zero and no bogus candidate is kept.
        assert_eq!(session.phase, Phase::Searching);
        assert_eq!(session.revisions_left, 0);
        assert_eq!(session.steps_left, None);
        assert_eq!(session.current, None);
    }

    #[test]
    fn apply_handles_crlf() {
        let mut session = Session::new();
        session.apply(
            "Bisecting: 2 revisions left to test after this (roughly 1 steps)\r\n\
             [abc1234] Candidate\r\n",
        );

        assert_eq!(session.revisions_left, 2);
        assert_eq!(session.steps_left, Some(1));
        assert_eq!(session.current, Some(revision("abc1234", "Candidate")));
    }

    // --- marking --------------------------------------------------------

    #[test]
    fn mark_good_reports_and_records() {
        let mut session = Session::new();
        session.apply("[abc1234] Candidate\n");

        assert_eq!(
            session.mark(Verdict::Good),
            Some("git bisect good abc1234".to_string())
        );
        assert_eq!(session.good, vec!["abc1234"]);
        assert_eq!(session.tested, 1);
        assert_eq!(session.current, None);
    }

    #[test]
    fn mark_bad_and_skip() {
        let mut session = Session::new();
        session.current = Some(revision("ddd1111", "Third"));
        assert_eq!(
            session.mark(Verdict::Bad),
            Some("git bisect bad ddd1111".to_string())
        );
        assert_eq!(session.bad, vec!["ddd1111"]);

        session.current = Some(revision("eee2222", "Fourth"));
        assert_eq!(
            session.mark(Verdict::Skip),
            Some("git bisect skip eee2222".to_string())
        );
        assert_eq!(session.skipped, vec!["eee2222"]);
        assert_eq!(session.tested, 2);
    }

    #[test]
    fn mark_without_candidate_does_nothing() {
        let mut session = Session::new();
        assert_eq!(session.mark(Verdict::Good), None);
        assert_eq!(session.tested, 0);
        assert!(session.good.is_empty());
    }

    // --- commands -------------------------------------------------------

    #[test]
    fn start_command_seeds_range() {
        assert_eq!(start_command(None, &[]), "git bisect start");
        assert_eq!(start_command(Some("main"), &[]), "git bisect start main");
        assert_eq!(
            start_command(Some("main"), &["v1.0", "v0.9"]),
            "git bisect start main v1.0 v0.9"
        );
        // Good revisions need the bad one in front of them.
        assert_eq!(start_command(Some("  "), &["v1.0"]), "git bisect start");
    }

    #[test]
    fn mark_command_variants() {
        assert_eq!(
            mark_command(Verdict::Good, Some("abc")),
            "git bisect good abc"
        );
        assert_eq!(mark_command(Verdict::Bad, None), "git bisect bad");
        assert_eq!(
            mark_command(Verdict::Skip, Some("abc")),
            "git bisect skip abc"
        );
        assert_eq!(mark_command(Verdict::Good, Some("  ")), "git bisect good");
    }

    #[test]
    fn reset_and_run_commands() {
        assert_eq!(reset_command(None), "git bisect reset");
        assert_eq!(reset_command(Some("main")), "git bisect reset main");
        assert_eq!(
            run_command("gradlew test"),
            "git bisect run gradlew test"
        );
        assert_eq!(run_command(""), "git bisect run");
    }

    #[test]
    fn reset_command_uses_origin_and_finish() {
        let mut session = Session::new();
        session.origin = Some("feature/x".to_string());
        assert_eq!(session.reset_command(), "git bisect reset feature/x");

        session.finish();
        assert_eq!(session.phase, Phase::Reset);
        assert_eq!(session.summary(), "Bisect finished");
    }

    // --- log ------------------------------------------------------------

    fn sample_log() -> &'static str {
        "\
git bisect start
# bad: [1a2b3c4] Broken build
git bisect bad 1a2b3c4
# good: [0d1c2b3] Last known good
git bisect good 0d1c2b3
# good: [9f8e7d6] Older good
git bisect good 9f8e7d6
# first bad commit: [1a2b3c4] Broken build
"
    }

    #[test]
    fn parse_log_reads_commands_and_annotations() {
        let entries = parse_log(sample_log());

        assert_eq!(
            entries,
            vec![
                LogEntry::Command("git bisect start".to_string()),
                LogEntry::Marked {
                    verdict: Verdict::Bad,
                    revision: revision("1a2b3c4", "Broken build"),
                },
                LogEntry::Command("git bisect bad 1a2b3c4".to_string()),
                LogEntry::Marked {
                    verdict: Verdict::Good,
                    revision: revision("0d1c2b3", "Last known good"),
                },
                LogEntry::Command("git bisect good 0d1c2b3".to_string()),
                LogEntry::Marked {
                    verdict: Verdict::Good,
                    revision: revision("9f8e7d6", "Older good"),
                },
                LogEntry::Command("git bisect good 9f8e7d6".to_string()),
                LogEntry::FirstBad(revision("1a2b3c4", "Broken build")),
            ]
        );
    }

    #[test]
    fn parse_log_ignores_noise() {
        let entries = parse_log(
            "Bisecting: nonsense\n\
             # unrelated comment\n\
             not a command\n\
             # bad: no brackets\n\
             # good: []\n",
        );

        assert!(entries.is_empty());
    }

    #[test]
    fn replay_script_keeps_commands_only() {
        let script = replay_script(&parse_log(sample_log()));

        assert_eq!(
            script,
            "git bisect start\n\
             git bisect bad 1a2b3c4\n\
             git bisect good 0d1c2b3\n\
             git bisect good 9f8e7d6\n"
        );
    }

    #[test]
    fn from_log_rebuilds_marks() {
        let session = Session::from_log(sample_log());

        assert_eq!(session.good, vec!["0d1c2b3", "9f8e7d6"]);
        assert_eq!(session.bad, vec!["1a2b3c4"]);
        assert_eq!(session.phase, Phase::Found);
        assert_eq!(session.culprit, Some(revision("1a2b3c4", "Broken build")));
    }

    #[test]
    fn from_log_without_culprit_is_searching() {
        let session = Session::from_log(
            "git bisect start\n\
             # good: [aaa1111] Good\n\
             git bisect good aaa1111\n",
        );

        assert_eq!(session.phase, Phase::Searching);
        assert_eq!(session.good, vec!["aaa1111"]);
        assert_eq!(session.culprit, None);
    }

    // --- small helpers --------------------------------------------------

    #[test]
    fn summary_per_phase() {
        let mut session = Session::new();
        assert_eq!(session.summary(), "Bisect not started");

        session.apply("Bisecting: 2 revisions left to test after this (roughly 1 steps)\n[abc1234] Candidate\n");
        assert_eq!(session.summary(), "Bisecting abc1234 Candidate (2 revisions left)");

        session.apply("1a2b3c4 is the first bad commit\n");
        assert_eq!(session.summary(), "First bad commit: 1a2b3c4");

        session.error = Some("invalid reference".to_string());
        session.phase = Phase::Idle;
        assert_eq!(session.summary(), "Bisect: invalid reference");
    }

    #[test]
    fn revision_label_rules() {
        assert_eq!(revision("1a2b3c4d5e", "Fix").short(), "1a2b3c4");
        assert_eq!(revision("abc", "").short(), "abc");
        assert_eq!(revision("1a2b3c4", "Fix").label(), "1a2b3c4 Fix");
        assert_eq!(revision("1a2b3c4", "").label(), "1a2b3c4");
    }

    #[test]
    fn empty_input_is_harmless() {
        let mut session = Session::new();
        session.apply("");

        assert_eq!(session.phase, Phase::Idle);
        assert!(parse_log("").is_empty());
        assert_eq!(replay_script(&[]), "");
        assert_eq!(Session::from_log("").good, Vec::<String>::new());
    }
}
