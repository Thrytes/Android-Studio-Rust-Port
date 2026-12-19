//! Git commit-message model: parsing, cleanup, trailers, conventional
//! commits, validation, wrapping and squash combination.
//!
//! # Format
//!
//! A Git commit message is UTF-8 text. By convention it starts with one
//! summary line, then a blank line, then an optional body and finally an
//! optional trailer block:
//!
//! ```text
//! fix(parser): reject hunk headers without ranges
//!
//! The old code accepted "@@ -1" and then panicked when it computed the
//! range. Reject malformed headers while parsing instead.
//!
//! Signed-off-by: Ada Lovelace <ada@example.com>
//! Change-Id: I3f2c1a9b8d
//! ```
//!
//! [`CommitMessage::parse`] splits those three parts. The trailer block is
//! the last paragraph when every one of its lines is either `Token: value`
//! (the token is ASCII alphanumerics and `-`) or a continuation line that
//! starts with whitespace. Git's `(cherry picked from commit <hash>)` form is
//! kept as a trailer as well. Malformed input never panics: a paragraph that
//! is not a clean trailer block simply stays in the body.
//!
//! Editor buffers are not commit messages yet - they can still contain
//! comment lines and the scissors marker - so [`cleanup`] mirrors
//! `git commit --cleanup=` before anything is parsed.

use std::fmt;

/// Recommended maximum length of a subject line, in characters.
pub const SUBJECT_LIMIT: usize = 72;

/// How [`cleanup`] treats an editor buffer, mirroring `git commit --cleanup=`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CleanupMode {
    /// Keep the text byte for byte.
    Verbatim,
    /// Strip trailing whitespace, collapse blank runs, drop outer blanks.
    Whitespace,
    /// Like `Whitespace`, and also drop comment lines and the scissors tail.
    Strip,
    /// Like `Whitespace`, and also drop everything from the scissors line on,
    /// but keep the comment lines before it.
    Scissors,
}

impl Default for CleanupMode {
    /// Git's default when a message is written in an editor.
    fn default() -> CleanupMode {
        CleanupMode::Strip
    }
}

/// How serious an [`Issue`] is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Severity {
    /// The message cannot be committed as-is.
    Error,
    /// The message commits, but style guidance says otherwise.
    Warning,
}

/// One problem found by [`validate`] or [`CommitMessage::validate`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Issue {
    /// How serious the problem is.
    pub severity: Severity,
    /// 1-based line in the original text, when the problem has a location.
    pub line: Option<usize>,
    /// Human-readable description.
    pub message: String,
}

impl Issue {
    fn error(line: Option<usize>, message: impl Into<String>) -> Issue {
        Issue { severity: Severity::Error, line, message: message.into() }
    }

    fn warning(line: Option<usize>, message: impl Into<String>) -> Issue {
        Issue { severity: Severity::Warning, line, message: message.into() }
    }
}

impl fmt::Display for Issue {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let level = match self.severity {
            Severity::Error => "error",
            Severity::Warning => "warning",
        };
        match self.line {
            Some(line) => write!(f, "{level} at line {line}: {}", self.message),
            None => write!(f, "{level}: {}", self.message),
        }
    }
}

/// One `Token: value` entry from the trailer block.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Trailer {
    /// Trailer name, e.g. `Signed-off-by` or `Change-Id`.
    pub token: String,
    /// Everything after the colon, continuation lines folded with spaces.
    pub value: String,
}

impl Trailer {
    /// Build a trailer from its parts.
    pub fn new(token: impl Into<String>, value: impl Into<String>) -> Trailer {
        Trailer { token: token.into(), value: value.into() }
    }

    /// Render the trailer the way it appears in a commit message.
    ///
    /// Git's parenthesized form `(cherry picked from commit <hash>)` has no
    /// colon, so a token that starts with `(` is rendered verbatim.
    pub fn render(&self) -> String {
        if self.token.starts_with('(') {
            format!("{} {}", self.token, self.value)
        } else if self.value.is_empty() {
            format!("{}:", self.token)
        } else {
            format!("{}: {}", self.token, self.value)
        }
    }
}

impl fmt::Display for Trailer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.render())
    }
}

/// A Conventional Commits subject: `type(scope)!: description`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Conventional {
    /// Commit type, e.g. `feat`, `fix`, `docs`. Lowercase by convention.
    pub kind: String,
    /// Optional scope in parentheses.
    pub scope: Option<String>,
    /// Whether the `!` breaking-change marker was present.
    pub breaking: bool,
    /// Text after `: `.
    pub description: String,
}

impl Conventional {
    /// Parse a subject line, or return `None` when it is not conventional.
    ///
    /// The accepted shape is `kind(scope)!: description`: `kind` is ASCII
    /// letters, the scope is non-empty and free of parentheses, and the
    /// description must be non-empty. Unknown types such as `wip` still
    /// parse - the type vocabulary is a convention, not a grammar rule.
    pub fn parse(subject: &str) -> Option<Conventional> {
        let subject = subject.trim();
        let colon = subject.find(':')?;
        let (head, tail) = subject.split_at(colon);
        let description = tail[1..].trim_start();
        if description.is_empty() {
            return None;
        }
        let mut head = head;
        let breaking = head.ends_with('!');
        if breaking {
            head = &head[..head.len() - 1];
        }
        let (kind, scope) = match head.find('(') {
            Some(open) => {
                if !head.ends_with(')') || open + 1 >= head.len() - 1 {
                    return None;
                }
                let scope = &head[open + 1..head.len() - 1];
                if scope.contains('(') || scope.contains(')') || scope.contains(':') {
                    return None;
                }
                (&head[..open], Some(scope.to_string()))
            }
            None => (head, None),
        };
        if kind.is_empty() || !kind.chars().all(|ch| ch.is_ascii_alphabetic()) {
            return None;
        }
        Some(Conventional {
            kind: kind.to_string(),
            scope,
            breaking,
            description: description.to_string(),
        })
    }

    /// Render back to `type(scope)!: description`.
    pub fn format(&self) -> String {
        let mut out = self.kind.clone();
        if let Some(scope) = &self.scope {
            out.push('(');
            out.push_str(scope);
            out.push(')');
        }
        if self.breaking {
            out.push('!');
        }
        out.push_str(": ");
        out.push_str(&self.description);
        out
    }
}

impl fmt::Display for Conventional {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.format())
    }
}

/// A commit message split into subject, body and trailer block.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CommitMessage {
    /// First non-blank line, trimmed.
    pub subject: String,
    /// Text between the subject and the trailer block, outer blanks removed.
    pub body: String,
    /// Trailer block in file order.
    pub trailers: Vec<Trailer>,
}

impl CommitMessage {
    /// Split `text` into subject, body and trailers.
    ///
    /// CRLF line endings are accepted. Leading blank lines are skipped when
    /// looking for the subject. The trailer block is only searched after the
    /// subject, so a message that is a single trailer line has an empty
    /// trailer list and that line as its subject.
    pub fn parse(text: &str) -> CommitMessage {
        let lines: Vec<&str> = text.lines().collect();
        let Some(first) = lines.iter().position(|line| !line.trim().is_empty()) else {
            return CommitMessage::default();
        };
        let subject = lines[first].trim().to_string();
        let (body, trailers) = split_trailers(&lines[first + 1..]);
        CommitMessage { subject, body, trailers }
    }

    /// Render the canonical form: subject, blank line, body, blank line,
    /// trailers, each present part ending in one newline.
    pub fn format(&self) -> String {
        let subject = self.subject.trim();
        let body = self.body.trim_matches(['\n', '\r']);
        let mut out = String::new();
        if !subject.is_empty() {
            out.push_str(subject);
            out.push('\n');
        }
        if !body.trim().is_empty() {
            if !out.is_empty() {
                out.push('\n');
            }
            out.push_str(body);
            out.push('\n');
        }
        if !self.trailers.is_empty() {
            if !out.is_empty() {
                out.push('\n');
            }
            for trailer in &self.trailers {
                out.push_str(&trailer.render());
                out.push('\n');
            }
        }
        out
    }

    /// Like [`format`](Self::format), but re-wrap the body at `width`.
    pub fn format_wrapped(&self, width: usize) -> String {
        let mut wrapped = self.clone();
        wrapped.body = wrap_body(&self.body, width);
        wrapped.format()
    }

    /// Whether the message carries no subject, body or trailers.
    pub fn is_empty(&self) -> bool {
        self.subject.trim().is_empty() && self.body.trim().is_empty() && self.trailers.is_empty()
    }

    /// Value of the first trailer whose token matches case-insensitively.
    pub fn trailer(&self, token: &str) -> Option<&str> {
        self.trailers
            .iter()
            .find(|trailer| trailer.token.eq_ignore_ascii_case(token))
            .map(|trailer| trailer.value.as_str())
    }

    /// Interpret the subject as a Conventional Commit, if it is one.
    pub fn conventional(&self) -> Option<Conventional> {
        Conventional::parse(&self.subject)
    }

    /// Check the parsed model: a subject must exist and trailers should be
    /// well formed.
    pub fn validate(&self) -> Vec<Issue> {
        let mut issues = Vec::new();
        if self.subject.trim().is_empty() {
            issues.push(Issue::error(None, "commit message has no subject"));
        } else {
            let len = self.subject.chars().count();
            if len > SUBJECT_LIMIT {
                issues.push(Issue::warning(
                    None,
                    format!("subject is {len} characters; keep it within {SUBJECT_LIMIT}"),
                ));
            }
            if self.subject.ends_with('.') {
                issues.push(Issue::warning(None, "subject ends with a period"));
            }
        }
        for trailer in &self.trailers {
            if trailer.value.is_empty() {
                issues.push(Issue::warning(
                    None,
                    format!("trailer `{}` has an empty value", trailer.token),
                ));
            }
        }
        issues
    }
}

/// Clean an editor buffer the way `git commit --cleanup=<mode>` does.
///
/// Comment lines start with `#`. The scissors line is `#` followed by a run
/// of dashes, `>8` and another run of dashes, as in
/// `# ------------------------ >8 ------------------------`.
pub fn cleanup(text: &str, mode: CleanupMode) -> String {
    match mode {
        CleanupMode::Verbatim => text.to_string(),
        CleanupMode::Whitespace => clean_whitespace(text),
        CleanupMode::Strip => clean_whitespace(&remove_comments(text)),
        CleanupMode::Scissors => clean_whitespace(&truncate_at_scissors(text)),
    }
}

/// Check a raw message and report layout problems.
///
/// Comment lines are ignored, so the function works on an editor buffer as
/// well as on a stored message. Checks: an empty message, a subject longer
/// than [`SUBJECT_LIMIT`], a subject ending in a period, a missing blank line
/// between subject and body, and over-long prose lines in the body.
pub fn validate(text: &str) -> Vec<Issue> {
    let mut issues = Vec::new();
    let lines: Vec<&str> = text.lines().collect();
    let mut subject_line = None;
    for (index, line) in lines.iter().enumerate() {
        if is_comment_line(line) || line.trim().is_empty() {
            continue;
        }
        subject_line = Some((index + 1, *line));
        break;
    }
    let Some((subject_no, subject)) = subject_line else {
        issues.push(Issue::error(None, "commit message is empty"));
        return issues;
    };
    let subject = subject.trim_end();
    let len = subject.chars().count();
    if len > SUBJECT_LIMIT {
        issues.push(Issue::warning(
            Some(subject_no),
            format!("subject is {len} characters; keep it within {SUBJECT_LIMIT}"),
        ));
    }
    if subject.ends_with('.') {
        issues.push(Issue::warning(Some(subject_no), "subject ends with a period"));
    }
    if let Some(next) = lines
        .iter()
        .skip(subject_no)
        .find(|line| !is_comment_line(line))
    {
        if !next.trim().is_empty() {
            issues.push(Issue::warning(
                Some(subject_no + 1),
                "leave a blank line between the subject and the body",
            ));
        }
    }
    for (index, line) in lines.iter().enumerate().skip(subject_no) {
        if is_comment_line(line) || line.trim().is_empty() {
            continue;
        }
        if line.starts_with(' ') || line.starts_with('\t') {
            continue;
        }
        if trailer_from_line(line).is_some() {
            continue;
        }
        let len = line.chars().count();
        if len > SUBJECT_LIMIT && line.contains(' ') {
            issues.push(Issue::warning(
                Some(index + 1),
                format!("line is {len} characters; wrap it at {SUBJECT_LIMIT}"),
            ));
        }
    }
    issues
}

/// Combine several commit messages into one, for a squash.
///
/// The first non-`fixup!` subject becomes the final subject. Every other
/// message contributes its body, and its subject too when that differs from
/// the final one (`squash! `/`fixup! `/`amend! ` prefixes are removed first).
/// `fixup!` and `amend!` messages contribute only their trailers, matching
/// what an autosquash expects. Trailers are de-duplicated by token and value,
/// keeping the first occurrence. Each message is run through
/// [`cleanup`] with [`CleanupMode::Strip`] first.
pub fn squash(messages: &[&str]) -> String {
    let mut combined = CommitMessage::default();
    let mut body = String::new();
    for message in messages {
        let parsed = CommitMessage::parse(&cleanup(message, CleanupMode::Strip));
        if parsed.is_empty() {
            continue;
        }
        let is_fixup =
            parsed.subject.starts_with("fixup! ") || parsed.subject.starts_with("amend! ");
        if combined.subject.is_empty() && !is_fixup {
            combined.subject = parsed.subject.clone();
        } else if !is_fixup {
            let subject = squash_subject(&parsed.subject);
            if subject != combined.subject {
                if !body.is_empty() {
                    body.push('\n');
                }
                body.push_str(subject);
                body.push('\n');
            }
        }
        if !is_fixup && !parsed.body.trim().is_empty() {
            if !body.is_empty() {
                body.push('\n');
            }
            body.push_str(parsed.body.trim());
            body.push('\n');
        }
        for trailer in parsed.trailers {
            let duplicate = combined
                .trailers
                .iter()
                .any(|kept| kept.token == trailer.token && kept.value == trailer.value);
            if !duplicate {
                combined.trailers.push(trailer);
            }
        }
    }
    combined.body = body.trim_end_matches('\n').to_string();
    combined.format()
}

/// Re-flow one paragraph to at most `width` characters per line.
///
/// Collapses runs of whitespace, never splits a word (a word longer than
/// `width` gets its own line), and counts characters rather than terminal
/// columns. `width == 0` leaves the paragraph on one unwrapped line.
pub fn wrap_paragraph(text: &str, width: usize) -> String {
    let mut out = String::new();
    let mut column = 0;
    for word in text.split_whitespace() {
        let len = word.chars().count();
        if column == 0 {
            out.push_str(word);
            column = len;
        } else if width > 0 && column + 1 + len > width {
            out.push('\n');
            out.push_str(word);
            column = len;
        } else {
            out.push(' ');
            out.push_str(word);
            column += 1 + len;
        }
    }
    out
}

/// Re-flow prose paragraphs of a body, leaving structure alone.
///
/// Blank lines separate paragraphs and are preserved (collapsed to one).
/// Lines that start with whitespace (code), start with `>` (quotes) or parse
/// as trailers are emitted verbatim, as is everything inside such a block.
/// `width == 0` disables wrapping but still keeps the line structure.
pub fn wrap_body(text: &str, width: usize) -> String {
    let mut out: Vec<String> = Vec::new();
    let mut paragraph: Vec<&str> = Vec::new();
    for line in text.lines() {
        if line.trim().is_empty() {
            flush_paragraph(&mut out, &mut paragraph, width);
            if !out.last().map(|line| line.is_empty()).unwrap_or(true) {
                out.push(String::new());
            }
        } else if line.starts_with(' ')
            || line.starts_with('\t')
            || line.starts_with('>')
            || trailer_from_line(line).is_some()
        {
            flush_paragraph(&mut out, &mut paragraph, width);
            out.push(line.trim_end().to_string());
        } else {
            paragraph.push(line.trim_end());
        }
    }
    flush_paragraph(&mut out, &mut paragraph, width);
    while out.last().map(|line| line.is_empty()).unwrap_or(false) {
        out.pop();
    }
    out.join("\n")
}

fn flush_paragraph(out: &mut Vec<String>, paragraph: &mut Vec<&str>, width: usize) {
    if paragraph.is_empty() {
        return;
    }
    let joined = paragraph.join(" ");
    paragraph.clear();
    for line in wrap_paragraph(&joined, width).split('\n') {
        out.push(line.to_string());
    }
}

fn squash_subject(subject: &str) -> &str {
    for prefix in ["squash! ", "fixup! ", "amend! "] {
        if let Some(rest) = subject.strip_prefix(prefix) {
            return rest;
        }
    }
    subject
}

fn is_comment_line(line: &str) -> bool {
    line.trim_start().starts_with('#')
}

fn is_scissors_line(line: &str) -> bool {
    let trimmed = line.trim_start();
    let Some(rest) = trimmed.strip_prefix('#') else {
        return false;
    };
    let rest = rest.trim();
    let leading = rest.chars().take_while(|ch| *ch == '-').count();
    let trailing = rest.chars().rev().take_while(|ch| *ch == '-').count();
    leading >= 8 && trailing >= 8 && rest.contains(">8")
}

fn remove_comments(text: &str) -> String {
    let mut out = String::new();
    for line in text.lines() {
        if is_scissors_line(line) {
            break;
        }
        if is_comment_line(line) {
            continue;
        }
        out.push_str(line);
        out.push('\n');
    }
    out
}

fn truncate_at_scissors(text: &str) -> String {
    let mut out = String::new();
    for line in text.lines() {
        if is_scissors_line(line) {
            break;
        }
        out.push_str(line);
        out.push('\n');
    }
    out
}

fn clean_whitespace(text: &str) -> String {
    let mut out = String::new();
    let mut pending_blank = false;
    for raw in text.lines() {
        let line = raw.trim_end();
        if line.is_empty() {
            if !out.is_empty() {
                pending_blank = true;
            }
            continue;
        }
        if pending_blank {
            out.push('\n');
            pending_blank = false;
        }
        out.push_str(line);
        out.push('\n');
    }
    out
}

fn trailer_from_line(line: &str) -> Option<Trailer> {
    if let Some(rest) = line.strip_prefix("(cherry picked from commit ") {
        if let Some(hash) = rest.strip_suffix(')') {
            return Some(Trailer::new("(cherry picked from commit", format!("{hash})")));
        }
    }
    let colon = line.find(':')?;
    let token = &line[..colon];
    if !is_trailer_token(token) {
        return None;
    }
    let value = line[colon + 1..].trim();
    Some(Trailer::new(token, value))
}

fn is_trailer_token(token: &str) -> bool {
    let mut chars = token.chars();
    match chars.next() {
        Some(first) if first.is_ascii_alphanumeric() => {}
        _ => return false,
    }
    chars.all(|ch| ch.is_ascii_alphanumeric() || ch == '-')
}

fn split_trailers(rest: &[&str]) -> (String, Vec<Trailer>) {
    let Some(start) = rest.iter().position(|line| !line.trim().is_empty()) else {
        return (String::new(), Vec::new());
    };
    let end = rest.iter().rposition(|line| !line.trim().is_empty()).unwrap() + 1;
    let window = &rest[start..end];
    let paragraph_start = window
        .iter()
        .rposition(|line| line.trim().is_empty())
        .map(|index| index + 1)
        .unwrap_or(0);
    let paragraph = &window[paragraph_start..];
    let mut trailers: Vec<Trailer> = Vec::new();
    let mut well_formed = !paragraph.is_empty();
    for line in paragraph {
        if line.starts_with(' ') || line.starts_with('\t') {
            let Some(last) = trailers.last_mut() else {
                well_formed = false;
                break;
            };
            let continuation = line.trim();
            if !continuation.is_empty() {
                if !last.value.is_empty() {
                    last.value.push(' ');
                }
                last.value.push_str(continuation);
            }
        } else if let Some(trailer) = trailer_from_line(line) {
            trailers.push(trailer);
        } else {
            well_formed = false;
            break;
        }
    }
    if well_formed && !trailers.is_empty() {
        (join_trimmed(&window[..paragraph_start]), trailers)
    } else {
        (join_trimmed(window), Vec::new())
    }
}

fn join_trimmed(lines: &[&str]) -> String {
    let Some(start) = lines.iter().position(|line| !line.trim().is_empty()) else {
        return String::new();
    };
    let end = lines.iter().rposition(|line| !line.trim().is_empty()).unwrap() + 1;
    lines[start..end].join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    const REAL: &str = "fix(parser): reject hunk headers without ranges\n\
        \n\
        The old code accepted `@@ -1` and then panicked when it computed\n\
        the range. Reject malformed headers while parsing instead.\n\
        \n\
        Signed-off-by: Ada Lovelace <ada@example.com>\n\
        Change-Id: I3f2c1a9b8d\n";

    #[test]
    fn parse_splits_subject_body_and_trailers() {
        let message = CommitMessage::parse(REAL);
        assert_eq!(message.subject, "fix(parser): reject hunk headers without ranges");
        assert_eq!(
            message.body,
            "The old code accepted `@@ -1` and then panicked when it computed\n\
             the range. Reject malformed headers while parsing instead."
        );
        assert_eq!(
            message.trailers,
            vec![
                Trailer::new("Signed-off-by", "Ada Lovelace <ada@example.com>"),
                Trailer::new("Change-Id", "I3f2c1a9b8d"),
            ]
        );
    }

    #[test]
    fn parse_handles_crlf() {
        let crlf = REAL.replace('\n', "\r\n");
        assert_eq!(CommitMessage::parse(&crlf), CommitMessage::parse(REAL));
    }

    #[test]
    fn parse_minimal_message() {
        let message = CommitMessage::parse("Update the Gradle wrapper\n");
        assert_eq!(message.subject, "Update the Gradle wrapper");
        assert!(message.body.is_empty());
        assert!(message.trailers.is_empty());
    }

    #[test]
    fn parse_folds_continuation_lines() {
        let text = "Merge resource ids\n\nReviewed-by: Some One\n    <one@example.com>\n";
        let message = CommitMessage::parse(text);
        assert_eq!(
            message.trailers,
            vec![Trailer::new("Reviewed-by", "Some One <one@example.com>")]
        );
    }

    #[test]
    fn cherry_pick_trailer_round_trips() {
        let text = "Backport the fix\n\n(cherry picked from commit 1234abcd)\n";
        let message = CommitMessage::parse(text);
        assert_eq!(message.trailers.len(), 1);
        assert_eq!(message.trailers[0].token, "(cherry picked from commit");
        assert_eq!(message.trailers[0].value, "1234abcd)");
        assert_eq!(message.trailers[0].render(), "(cherry picked from commit 1234abcd)");
    }

    #[test]
    fn parse_never_panics_on_malformed_input() {
        let long = "line\n".repeat(500);
        let samples: [&str; 12] = [
            "",
            "\n\n\n",
            ":",
            ":::",
            "feat(",
            "Signed-off-by",
            "\u{1F600}\n\nbody",
            "a: b\n\tc",
            "\r\n\r\n",
            &long,
            "token:\n \n\t",
            "# only comments\n#\n",
        ];
        for sample in samples {
            let message = CommitMessage::parse(sample);
            let _ = message.format();
            let _ = message.format_wrapped(20);
            let _ = message.validate();
            let _ = message.conventional();
            let _ = message.trailer("signed-off-by");
        }
    }

    #[test]
    fn format_is_idempotent() {
        let message = CommitMessage::parse(REAL);
        let once = message.format();
        let twice = CommitMessage::parse(&once).format();
        assert_eq!(once, twice);
        assert_eq!(CommitMessage::parse(&once), message);
    }

    #[test]
    fn conventional_commit_fields() {
        let parsed = Conventional::parse("feat(parser)!: drop empty hunks").unwrap();
        assert_eq!(parsed.kind, "feat");
        assert_eq!(parsed.scope.as_deref(), Some("parser"));
        assert!(parsed.breaking);
        assert_eq!(parsed.description, "drop empty hunks");
        assert_eq!(parsed.format(), "feat(parser)!: drop empty hunks");
        assert_eq!(CommitMessage::parse(REAL).conventional().unwrap().kind, "fix");
    }

    #[test]
    fn conventional_rejects_non_matches() {
        for subject in [
            "not a conventional commit",
            "feat:",
            "feat(scope: x",
            "feat(scope): ",
            ": description",
            "(scope): description",
        ] {
            assert!(Conventional::parse(subject).is_none(), "{subject:?}");
        }
        assert_eq!(Conventional::parse("docs: explain").unwrap().scope, None);
    }

    #[test]
    fn validate_flags_empty_and_long_subject() {
        let issues = validate("");
        assert_eq!(issues.len(), 1);
        assert_eq!(issues[0].severity, Severity::Error);

        let long = "x".repeat(SUBJECT_LIMIT + 1);
        let issues = validate(&long);
        assert!(issues.iter().any(|issue| issue.message.contains("subject is")));
        assert!(issues.iter().all(|issue| issue.severity == Severity::Warning));
    }

    #[test]
    fn validate_flags_missing_blank_line() {
        let issues = validate("Subject\nbody right after");
        assert!(issues
            .iter()
            .any(|issue| issue.message.contains("blank line")));
    }

    #[test]
    fn validate_accepts_a_normal_message() {
        assert!(validate(REAL).is_empty());
        assert!(CommitMessage::parse(REAL).validate().is_empty());
    }

    #[test]
    fn cleanup_strip_drops_comments_and_scissors() {
        let editor = "Add parser\n\n\
            # Please enter the commit message for your changes.\n\
            # On branch main\n\
            # ------------------------ >8 ------------------------\n\
            # Do not modify or remove the line above.\n\
            diff --git a/x b/x\n";
        assert_eq!(cleanup(editor, CleanupMode::Strip), "Add parser\n");
    }

    #[test]
    fn cleanup_whitespace_collapses_blank_lines() {
        let text = "  \n\nsubject  \n\n\nbody\t\n\n";
        assert_eq!(cleanup(text, CleanupMode::Whitespace), "subject\n\nbody\n");
        assert_eq!(cleanup("", CleanupMode::Whitespace), "");
    }

    #[test]
    fn cleanup_verbatim_keeps_text() {
        let text = "# keep\r\nx  \r\n";
        assert_eq!(cleanup(text, CleanupMode::Verbatim), text);
    }

    #[test]
    fn cleanup_scissors_keeps_comments() {
        let text = "msg\n\n# comment\n\
            # ------------------------ >8 ------------------------\n\
            # hidden\nafter\n";
        assert_eq!(cleanup(text, CleanupMode::Scissors), "msg\n\n# comment\n");
    }

    #[test]
    fn squash_keeps_first_subject_and_dedupes_trailers() {
        let first = "Add parser\n\nParse headers.\n\nSigned-off-by: A <a@x>";
        let second = "squash! Add parser\n\nHandle ranges.\n\nSigned-off-by: A <a@x>\n\
            Reviewed-by: B <b@x>";
        let combined = squash(&[first, second]);
        let message = CommitMessage::parse(&combined);
        assert_eq!(message.subject, "Add parser");
        assert!(message.body.contains("Parse headers."));
        assert!(message.body.contains("Handle ranges."));
        assert_eq!(message.body.matches("Add parser").count(), 0);
        assert_eq!(message.trailers.len(), 2);
    }

    #[test]
    fn squash_skips_fixup_bodies() {
        let first = "Fix crash\n\nKeep this body.";
        let fixup = "fixup! Fix crash\n\nDrop this body.\n\nCo-authored-by: C <c@x>";
        let message = CommitMessage::parse(&squash(&[first, fixup]));
        assert_eq!(message.subject, "Fix crash");
        assert!(!message.body.contains("Drop this body."));
        assert_eq!(message.trailer("co-authored-by"), Some("C <c@x>"));
    }

    #[test]
    fn wrap_paragraph_breaks_on_words() {
        assert_eq!(wrap_paragraph("aaaa bbbb cccc", 9), "aaaa bbbb\ncccc");
        assert_eq!(wrap_paragraph("short", 70), "short");
        assert_eq!(
            wrap_paragraph("supercalifragilistic word", 5),
            "supercalifragilistic\nword"
        );
        assert_eq!(wrap_paragraph("no wrapping here", 0), "no wrapping here");
    }

    #[test]
    fn wrap_body_preserves_code_quotes_and_trailers() {
        let body = "one two three four\n\n    code stays\n    as is\n\n\
            > quoted line stays\nSigned-off-by: A <a@x>";
        let wrapped = wrap_body(body, 10);
        assert!(wrapped.starts_with("one two\nthree four"));
        assert!(wrapped.contains("    code stays\n    as is"));
        assert!(wrapped.contains("> quoted line stays"));
        assert!(wrapped.contains("Signed-off-by: A <a@x>"));
    }

    #[test]
    fn trailer_lookup_ignores_case() {
        let message = CommitMessage::parse(REAL);
        assert_eq!(
            message.trailer("signed-OFF-by"),
            Some("Ada Lovelace <ada@example.com>")
        );
        assert_eq!(message.trailer("change-id"), Some("I3f2c1a9b8d"));
        assert_eq!(message.trailer("missing"), None);
    }
}
