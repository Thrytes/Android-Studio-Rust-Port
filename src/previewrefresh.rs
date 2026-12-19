//! Refresh state for Compose previews after compilation errors (catalog RS-160).
//!
//! A preview can only re-render when its module compiles. While the build is
//! broken the last successful render stays on screen, marked stale, and the
//! first successful build after the repair refreshes every card. The module
//! models that cycle with no UI dependency:
//!
//! * [`Diagnostic::parse`] extracts one compiler message from Kotlin
//!   (`e: file:///C:/app/Main.kt:12:5 Unresolved reference: greeting`) or
//!   Gradle/javac (`Main.kt:12: error: ...`) output.
//! * [`CompileReport::parse`] aggregates a whole build log and decides whether
//!   the build failed.
//! * [`PreviewRefresh`] owns one [`PreviewCard`] per preview and moves the
//!   cards through [`CardState`] as compiles begin and finish.
//!
//! Nothing here renders, compiles Kotlin, or reads files: it is the state
//! machine the preview tool window would drive.

use std::collections::HashSet;
use std::fmt;

// ------------------------------------------------------------------ severity

/// Severity of one compiler message, ordered from least to most severe.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Severity {
    /// Progress, hint or note output (`i:`, `v:`, `note:`).
    Info,
    /// A problem that does not stop the build (`w:`, `warning:`).
    Warning,
    /// A problem that stops the build (`e:`, `error:`).
    Error,
}

impl Severity {
    /// Lower-case label used when a diagnostic is rendered.
    pub fn label(self) -> &'static str {
        match self {
            Severity::Info => "info",
            Severity::Warning => "warning",
            Severity::Error => "error",
        }
    }

    /// Single-letter badge (`I`, `W`, `E`) for a problems list.
    pub fn letter(self) -> char {
        match self {
            Severity::Info => 'I',
            Severity::Warning => 'W',
            Severity::Error => 'E',
        }
    }
}

// ---------------------------------------------------------------- diagnostic

/// One compiler message parsed out of a build log.
///
/// The location fields are independent: a message can carry a file without a
/// line (`Main.kt: error: ...`) or a line without a file (`12: error: ...`),
/// and malformed numbers are dropped instead of guessed.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Diagnostic {
    /// Error, warning or informational note.
    pub severity: Severity,
    /// Message text with the location and severity prefix removed.
    pub message: String,
    /// Source file, with any `file://` URL prefix removed.
    pub file: Option<String>,
    /// 1-based line number, when the compiler printed one that fits in `u32`.
    pub line: Option<u32>,
    /// 1-based column number, when present.
    pub column: Option<u32>,
}

impl Diagnostic {
    /// Parse one line of Kotlin or Gradle/javac compiler output.
    ///
    /// Recognised shapes:
    ///
    /// * `e: file:///C:/app/Main.kt:12:5 message` (Kotlin, also `w:`, `i:`, `v:`)
    /// * `e: file:///C:/app/Main.kt: (12, 5): message` (older Kotlin format)
    /// * `Main.kt:12: error: message` (javac/Gradle inline)
    /// * `C:\app\Main.kt:12:5: warning: message`
    /// * `error: message` (no location)
    ///
    /// Anything else - build progress, task lines, stack frames - returns
    /// `None`. The parser never panics, including on invalid UTF-8-shaped or
    /// empty input, because every slice is taken at an ASCII match.
    pub fn parse(line: &str) -> Option<Diagnostic> {
        let text = line.trim();
        if text.is_empty() {
            return None;
        }

        // Kotlin's compact prefix: "e: ", "w: ", "i: ", "v: ".
        if let Some((severity, rest)) = kotlin_prefix(text) {
            // "e:" alone is a truncated line, not a message.
            if rest.is_empty() {
                return None;
            }
            let (file, line, column, message) = split_location(rest);
            return Some(Diagnostic {
                severity,
                message,
                file,
                line,
                column,
            });
        }

        // Inline marker after a location: "Main.kt:12: error: ...".
        if let Some((severity, position, marker_len)) = inline_marker(text) {
            let (file, line, column, _) = split_location(&text[..position]);
            return Some(Diagnostic {
                severity,
                message: text[position + marker_len..].trim().to_string(),
                file,
                line,
                column,
            });
        }

        // Bare severity with no location at all.
        if let Some((severity, message)) = bare_severity(text) {
            return Some(Diagnostic {
                severity,
                message: message.to_string(),
                file: None,
                line: None,
                column: None,
            });
        }

        None
    }

    /// True for [`Severity::Error`].
    pub fn is_error(&self) -> bool {
        self.severity == Severity::Error
    }

    /// `file:line:column`, `file:line`, or just `file`; `None` without a file.
    pub fn location(&self) -> Option<String> {
        let file = self.file.as_deref()?;
        Some(match (self.line, self.column) {
            (Some(line), Some(column)) => format!("{file}:{line}:{column}"),
            (Some(line), None) => format!("{file}:{line}"),
            _ => file.to_string(),
        })
    }
}

impl fmt::Display for Diagnostic {
    /// `error C:/app/Main.kt:12:5: Unresolved reference: greeting`.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.location() {
            Some(location) => write!(f, "{} {location}", self.severity.label())?,
            None => write!(f, "{}", self.severity.label())?,
        }
        if !self.message.is_empty() {
            write!(f, ": {}", self.message)?;
        }
        Ok(())
    }
}

/// Split `path:line[:column] message` where the path may contain a drive colon.
fn split_location(rest: &str) -> (Option<String>, Option<u32>, Option<u32>, String) {
    if let Some(parts) = split_colon_location(rest) {
        return parts;
    }
    if let Some(parts) = split_paren_location(rest) {
        return parts;
    }
    (None, None, None, rest.trim().to_string())
}

/// `C:/app/Main.kt:12:5 message` -> path, line, column, message.
///
/// The first `:<digit>` pair is the location because a Windows drive colon is
/// always followed by a separator, never by a digit. A path that contains no
/// dot or separator is rejected so a message like `Unresolved reference:42`
/// is not mistaken for a location.
fn split_colon_location(rest: &str) -> Option<(Option<String>, Option<u32>, Option<u32>, String)> {
    let bytes = rest.as_bytes();
    let split = bytes
        .windows(2)
        .position(|pair| pair[0] == b':' && pair[1].is_ascii_digit())?;

    let path = &rest[..split];
    if !path.is_empty() && !path.chars().any(|c| matches!(c, '.' | '/' | '\\')) {
        return None;
    }

    let mut index = split;
    let mut line = None;
    let mut column = None;
    for slot in 0..2 {
        let Some(tail) = rest[index..].strip_prefix(':') else {
            break;
        };
        let digits = tail.bytes().take_while(u8::is_ascii_digit).count();
        if digits == 0 {
            break;
        }
        let value = parse_u32(&tail[..digits]);
        if slot == 0 {
            // An out-of-range line number means this is not a usable
            // location: keep the file and leave the numbers in the message.
            if value.is_none() {
                return Some((
                    clean_path(path),
                    None,
                    None,
                    rest[split + 1..].trim_start().to_string(),
                ));
            }
            line = value;
        } else {
            column = value;
        }
        index += 1 + digits;
    }

    Some((
        clean_path(path),
        line,
        column,
        rest[index..].trim_start().to_string(),
    ))
}

/// `C:/app/Main.kt: (12, 5): message` -> path, line, column, message.
fn split_paren_location(rest: &str) -> Option<(Option<String>, Option<u32>, Option<u32>, String)> {
    let start = rest.find(": (")?;
    let after = &rest[start + 3..];
    let close = after.find(')')?;
    let inside = &after[..close];
    let (line_text, column_text) = inside.split_once(',')?;

    Some((
        clean_path(&rest[..start]),
        parse_u32(line_text.trim()),
        parse_u32(column_text.trim()),
        after[close + 1..]
            .trim_start_matches(':')
            .trim_start()
            .to_string(),
    ))
}

/// Normalise a printed path: drop `file:`/`file://` and the slash in `/C:/...`.
fn clean_path(raw: &str) -> Option<String> {
    let mut path = raw.trim();
    if path.is_empty() {
        return None;
    }
    for prefix in ["file://", "file:"] {
        if let Some(rest) = path.strip_prefix(prefix) {
            path = rest;
            break;
        }
    }
    let bytes = path.as_bytes();
    // file:///C:/app leaves "/C:/app", which is not a Windows path.
    if bytes.len() >= 3 && bytes[0] == b'/' && bytes[1].is_ascii_alphabetic() && bytes[2] == b':' {
        path = &path[1..];
    }
    let path = path.trim();
    if path.is_empty() {
        None
    } else {
        Some(path.to_string())
    }
}

/// Decimal number that fits in `u32`; overflow and junk are `None`.
fn parse_u32(text: &str) -> Option<u32> {
    if text.is_empty() || !text.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    text.parse().ok()
}

/// Kotlin's `e:`/`w:`/`i:`/`v:` prefix.
fn kotlin_prefix(text: &str) -> Option<(Severity, &str)> {
    let mut chars = text.chars();
    let letter = chars.next()?;
    if chars.next()? != ':' {
        return None;
    }
    let severity = match letter {
        'e' => Severity::Error,
        'w' => Severity::Warning,
        'i' | 'v' => Severity::Info,
        _ => return None,
    };
    // The two consumed characters are ASCII, so this slice is on a boundary.
    Some((severity, text[2..].trim_start()))
}

/// Earliest of `: error: `, `: warning: `, `: note: ` in the line.
fn inline_marker(text: &str) -> Option<(Severity, usize, usize)> {
    let mut best: Option<(Severity, usize, usize)> = None;
    for (marker, severity) in [
        (": error: ", Severity::Error),
        (": warning: ", Severity::Warning),
        (": note: ", Severity::Info),
    ] {
        if let Some(position) = text.find(marker) {
            if best.map_or(true, |(_, found, _)| position < found) {
                best = Some((severity, position, marker.len()));
            }
        }
    }
    best
}

/// Leading `error:`, `warning:`, `note:` or `info:` with no location.
fn bare_severity(text: &str) -> Option<(Severity, &str)> {
    for (prefix, severity) in [
        ("error:", Severity::Error),
        ("warning:", Severity::Warning),
        ("note:", Severity::Info),
        ("info:", Severity::Info),
    ] {
        if let Some(rest) = text.strip_prefix(prefix) {
            return Some((severity, rest.trim_start()));
        }
    }
    None
}

// -------------------------------------------------------------- compile report

/// What the build log said about the overall build, when it said anything.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum BuildStatus {
    /// No `BUILD SUCCESSFUL` / `BUILD FAILED` line was found.
    Unknown,
    /// The log contained `BUILD SUCCESSFUL`.
    Succeeded,
    /// The log contained `BUILD FAILED`.
    Failed,
}

/// Aggregated diagnostics from one build log.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompileReport {
    /// Deduplicated diagnostics in first-seen order.
    pub diagnostics: Vec<Diagnostic>,
    /// Overall build status parsed from the log's summary line.
    pub status: BuildStatus,
}

impl CompileReport {
    /// Parse a whole build log.
    ///
    /// Identical diagnostics are deduplicated because Gradle prints the same
    /// Kotlin error from several tasks. The last `BUILD ...` line wins.
    pub fn parse(output: &str) -> CompileReport {
        let mut diagnostics = Vec::new();
        let mut seen = HashSet::new();
        let mut status = BuildStatus::Unknown;

        for line in output.lines() {
            if let Some(diagnostic) = Diagnostic::parse(line) {
                if seen.insert(diagnostic.clone()) {
                    diagnostics.push(diagnostic);
                }
            }
            let summary = line.trim();
            if summary.starts_with("BUILD SUCCESSFUL") {
                status = BuildStatus::Succeeded;
            } else if summary.starts_with("BUILD FAILED") {
                status = BuildStatus::Failed;
            }
        }

        CompileReport {
            diagnostics,
            status,
        }
    }

    /// True when the build failed.
    ///
    /// An explicit `BUILD FAILED` always fails; an explicit `BUILD SUCCESSFUL`
    /// never does; without a summary line the presence of an error decides.
    pub fn failed(&self) -> bool {
        match self.status {
            BuildStatus::Failed => true,
            BuildStatus::Succeeded => false,
            BuildStatus::Unknown => self.has_errors(),
        }
    }

    /// True when at least one diagnostic has [`Severity::Error`].
    pub fn has_errors(&self) -> bool {
        self.diagnostics.iter().any(Diagnostic::is_error)
    }

    /// Number of error diagnostics.
    pub fn error_count(&self) -> usize {
        self.diagnostics.iter().filter(|d| d.is_error()).count()
    }

    /// Number of warning diagnostics.
    pub fn warning_count(&self) -> usize {
        self.diagnostics
            .iter()
            .filter(|d| d.severity == Severity::Warning)
            .count()
    }

    /// Error diagnostics in log order.
    pub fn errors(&self) -> impl Iterator<Item = &Diagnostic> + '_ {
        self.diagnostics.iter().filter(|d| d.is_error())
    }

    /// First error, skipping warnings that were printed before it.
    pub fn first_error(&self) -> Option<&Diagnostic> {
        self.errors().next()
    }

    /// One-line description: `build failed (2 errors, 1 warning)`.
    pub fn summary(&self) -> String {
        let errors = self.error_count();
        let warnings = self.warning_count();
        let mut text = if self.failed() {
            String::from("build failed")
        } else {
            String::from("build succeeded")
        };
        if errors > 0 || warnings > 0 {
            text.push_str(&format!(
                " ({errors} error{}, {warnings} warning{})",
                if errors == 1 { "" } else { "s" },
                if warnings == 1 { "" } else { "s" }
            ));
        }
        text
    }
}

// ------------------------------------------------------------- preview state

/// What one preview card currently shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CardState {
    /// Registered but never compiled.
    Empty,
    /// A compile is running; the previous render, if any, stays visible.
    Refreshing,
    /// The last render matches the latest successful compile.
    Fresh,
    /// The last render is kept visible with a stale badge after a failure.
    Stale,
    /// A compile failed before anything ever rendered.
    Failed,
}

impl CardState {
    /// Short label for a status line.
    pub fn label(self) -> &'static str {
        match self {
            CardState::Empty => "empty",
            CardState::Refreshing => "refreshing",
            CardState::Fresh => "fresh",
            CardState::Stale => "stale",
            CardState::Failed => "failed",
        }
    }
}

/// One Compose preview (`@Preview` function) and its refresh state.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PreviewCard {
    /// Stable identifier, usually `file#function`.
    pub id: String,
    /// Label shown on the card.
    pub display_name: String,
    state: CardState,
    last_good_revision: Option<u64>,
    error_revision: Option<u64>,
    errors: Vec<Diagnostic>,
}

impl PreviewCard {
    /// Current state.
    pub fn state(&self) -> CardState {
        self.state
    }

    /// Revision of the last successful render, kept while stale.
    pub fn last_good_revision(&self) -> Option<u64> {
        self.last_good_revision
    }

    /// Revision of the compile that produced the current errors.
    pub fn error_revision(&self) -> Option<u64> {
        self.error_revision
    }

    /// Errors that block this preview, from the latest failed compile.
    pub fn errors(&self) -> &[Diagnostic] {
        &self.errors
    }

    /// Number of blocking errors.
    pub fn error_count(&self) -> usize {
        self.errors.len()
    }

    /// True when a previous render exists and can stay on screen.
    pub fn shows_preview(&self) -> bool {
        self.last_good_revision.is_some()
    }

    /// Badge to draw over the card, `None` when it is up to date.
    pub fn badge(&self) -> Option<&'static str> {
        match self.state {
            CardState::Empty | CardState::Fresh => None,
            CardState::Refreshing => Some("refreshing"),
            CardState::Stale => Some("stale"),
            CardState::Failed => Some("error"),
        }
    }
}

/// Result of one compile applied to the preview set.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct RefreshOutcome {
    /// Compile revision the cards were moved to.
    pub revision: u64,
    /// True when the compile succeeded and every card refreshed.
    pub succeeded: bool,
    /// Ids that refreshed to the new revision.
    pub refreshed: Vec<String>,
    /// Ids that kept an older render, now badged stale.
    pub stale: Vec<String>,
    /// Ids that failed before ever rendering.
    pub failed: Vec<String>,
    /// Number of error diagnostics in the compile.
    pub error_count: usize,
}

impl RefreshOutcome {
    /// True when no card changed state.
    pub fn is_empty(&self) -> bool {
        self.refreshed.is_empty() && self.stale.is_empty() && self.failed.is_empty()
    }
}

/// Refresh state for every preview of one module.
///
/// The cycle is: [`begin_compile`](Self::begin_compile) (cards become
/// [`CardState::Refreshing`], old renders stay), then
/// [`finish_compile`](Self::finish_compile) with the parsed report. A failure
/// marks rendered cards [`CardState::Stale`] and unrendered ones
/// [`CardState::Failed`]; a success refreshes them all.
#[derive(Debug, Default)]
pub struct PreviewRefresh {
    cards: Vec<PreviewCard>,
    revision: u64,
    compiling: bool,
    last_report: Option<CompileReport>,
}

impl PreviewRefresh {
    /// Empty set with no cards and revision zero.
    pub fn new() -> Self {
        Self::default()
    }

    /// Add a preview card. Returns `false` for a blank or duplicate id.
    ///
    /// A blank display name falls back to the id.
    pub fn register(&mut self, id: &str, display_name: &str) -> bool {
        let id = id.trim();
        if id.is_empty() || self.cards.iter().any(|card| card.id == id) {
            return false;
        }
        let display_name = display_name.trim();
        self.cards.push(PreviewCard {
            id: id.to_string(),
            display_name: if display_name.is_empty() {
                id.to_string()
            } else {
                display_name.to_string()
            },
            state: CardState::Empty,
            last_good_revision: None,
            error_revision: None,
            errors: Vec::new(),
        });
        true
    }

    /// Remove a card by id; `true` when it existed.
    pub fn unregister(&mut self, id: &str) -> bool {
        let Some(index) = self.cards.iter().position(|card| card.id == id) else {
            return false;
        };
        self.cards.remove(index);
        true
    }

    /// All cards in registration order.
    pub fn cards(&self) -> &[PreviewCard] {
        &self.cards
    }

    /// One card by id.
    pub fn card(&self, id: &str) -> Option<&PreviewCard> {
        self.cards.iter().find(|card| card.id == id)
    }

    /// Number of registered cards.
    pub fn card_count(&self) -> usize {
        self.cards.len()
    }

    /// True between [`begin_compile`](Self::begin_compile) and
    /// [`finish_compile`](Self::finish_compile).
    pub fn is_compiling(&self) -> bool {
        self.compiling
    }

    /// Current compile revision.
    pub fn revision(&self) -> u64 {
        self.revision
    }

    /// Report from the last finished compile.
    pub fn last_report(&self) -> Option<&CompileReport> {
        self.last_report.as_ref()
    }

    /// Start a compile: bump the revision and move every card to
    /// [`CardState::Refreshing`]. Previous renders and errors are kept until
    /// the result is known. Returns the new revision.
    pub fn begin_compile(&mut self) -> u64 {
        self.revision += 1;
        self.compiling = true;
        for card in &mut self.cards {
            card.state = CardState::Refreshing;
        }
        self.revision
    }

    /// Apply a finished compile to every card.
    ///
    /// Called without a preceding [`begin_compile`](Self::begin_compile) the
    /// revision is bumped implicitly, so the outcome is never ambiguous.
    pub fn finish_compile(&mut self, report: CompileReport) -> RefreshOutcome {
        if !self.compiling {
            self.revision += 1;
        }
        self.compiling = false;
        let revision = self.revision;
        let failed = report.failed();
        let errors: Vec<Diagnostic> = report.errors().cloned().collect();

        let mut outcome = RefreshOutcome {
            revision,
            succeeded: !failed,
            error_count: errors.len(),
            ..RefreshOutcome::default()
        };

        for card in &mut self.cards {
            if failed {
                card.errors = errors.clone();
                card.error_revision = Some(revision);
                if card.last_good_revision.is_some() {
                    card.state = CardState::Stale;
                    outcome.stale.push(card.id.clone());
                } else {
                    card.state = CardState::Failed;
                    outcome.failed.push(card.id.clone());
                }
            } else {
                card.errors.clear();
                card.error_revision = None;
                card.last_good_revision = Some(revision);
                card.state = CardState::Fresh;
                outcome.refreshed.push(card.id.clone());
            }
        }

        self.last_report = Some(report);
        outcome
    }

    /// Parse a build log and apply it as one complete compile cycle.
    ///
    /// An empty or signal-free log carries no failure, so the cards refresh;
    /// a caller that wants to keep a stale preview simply does not apply it.
    pub fn apply_output(&mut self, output: &str) -> RefreshOutcome {
        let report = CompileReport::parse(output);
        self.begin_compile();
        self.finish_compile(report)
    }

    /// Ids that need another compile: stale or failed cards, in order.
    /// Empty while a compile is already running.
    pub fn refresh_needed(&self) -> Vec<&str> {
        if self.compiling {
            return Vec::new();
        }
        self.cards
            .iter()
            .filter(|card| matches!(card.state, CardState::Stale | CardState::Failed))
            .map(|card| card.id.as_str())
            .collect()
    }

    /// True when any card holds compile errors.
    pub fn has_errors(&self) -> bool {
        self.cards.iter().any(|card| !card.errors.is_empty())
    }

    /// One-line state of the whole set.
    pub fn summary(&self) -> String {
        let mut fresh = 0;
        let mut stale = 0;
        let mut failed = 0;
        let mut refreshing = 0;
        let mut empty = 0;
        for card in &self.cards {
            match card.state {
                CardState::Fresh => fresh += 1,
                CardState::Stale => stale += 1,
                CardState::Failed => failed += 1,
                CardState::Refreshing => refreshing += 1,
                CardState::Empty => empty += 1,
            }
        }

        let mut text = format!(
            "{} preview{}: {fresh} fresh, {stale} stale, {failed} failed",
            self.cards.len(),
            if self.cards.len() == 1 { "" } else { "s" }
        );
        if refreshing > 0 {
            text.push_str(&format!(", {refreshing} refreshing"));
        }
        if empty > 0 {
            text.push_str(&format!(", {empty} empty"));
        }
        if self.compiling {
            text.push_str(" (compiling)");
        }
        let errors = self
            .cards
            .iter()
            .map(PreviewCard::error_count)
            .max()
            .unwrap_or(0);
        if errors > 0 {
            text.push_str(&format!(
                "; {errors} compile error{}",
                if errors == 1 { "" } else { "s" }
            ));
        }
        text
    }
}

// ---------------------------------------------------------------------- tests

#[cfg(test)]
mod tests {
    use super::*;

    const FAILING_LOG: &str = "\
> Task :app:compileDebugKotlin
e: file:///C:/work/app/src/main/java/com/example/MainActivity.kt:12:5 Unresolved reference: greeting
w: file:///C:/work/app/src/main/java/com/example/MainActivity.kt:20:9 Parameter 'name' is never used
e: file:///C:/work/app/src/main/java/com/example/Preview.kt: (7, 3): Expecting a top level declaration

> Task :app:compileDebugKotlin FAILED
BUILD FAILED in 2s
";

    const SUCCESS_LOG: &str = "\
> Task :app:compileDebugKotlin
BUILD SUCCESSFUL in 1s
";

    // ------------------------------------------------------------- parsing

    #[test]
    fn parses_kotlin_error_with_windows_file_url() {
        let diagnostic = Diagnostic::parse(
            "e: file:///C:/work/app/src/main/java/com/example/MainActivity.kt:12:5 Unresolved reference: greeting",
        )
        .unwrap();
        assert_eq!(diagnostic.severity, Severity::Error);
        assert_eq!(
            diagnostic.file.as_deref(),
            Some("C:/work/app/src/main/java/com/example/MainActivity.kt")
        );
        assert_eq!(diagnostic.line, Some(12));
        assert_eq!(diagnostic.column, Some(5));
        assert_eq!(diagnostic.message, "Unresolved reference: greeting");
    }

    #[test]
    fn parses_kotlin_warning() {
        let diagnostic = Diagnostic::parse(
            "w: file:///home/dev/app/Main.kt:3:1 Parameter 'x' is never used",
        )
        .unwrap();
        assert_eq!(diagnostic.severity, Severity::Warning);
        assert_eq!(diagnostic.file.as_deref(), Some("/home/dev/app/Main.kt"));
        assert_eq!(diagnostic.line, Some(3));
        assert_eq!(diagnostic.column, Some(1));
    }

    #[test]
    fn parses_kotlin_parenthesized_location() {
        let diagnostic = Diagnostic::parse(
            "e: file:///C:/p/Preview.kt: (7, 3): Expecting a top level declaration",
        )
        .unwrap();
        assert_eq!(diagnostic.file.as_deref(), Some("C:/p/Preview.kt"));
        assert_eq!(diagnostic.line, Some(7));
        assert_eq!(diagnostic.column, Some(3));
        assert_eq!(diagnostic.message, "Expecting a top level declaration");
    }

    #[test]
    fn parses_gradle_inline_error() {
        let diagnostic = Diagnostic::parse("Main.kt:12: error: cannot find symbol").unwrap();
        assert_eq!(diagnostic.severity, Severity::Error);
        assert_eq!(diagnostic.file.as_deref(), Some("Main.kt"));
        assert_eq!(diagnostic.line, Some(12));
        assert_eq!(diagnostic.column, None);
        assert_eq!(diagnostic.message, "cannot find symbol");
    }

    #[test]
    fn parses_inline_warning_with_column() {
        let diagnostic =
            Diagnostic::parse(r"C:\app\src\MainActivity.kt:7:2: warning: unused import").unwrap();
        assert_eq!(diagnostic.severity, Severity::Warning);
        assert_eq!(diagnostic.file.as_deref(), Some(r"C:\app\src\MainActivity.kt"));
        assert_eq!(diagnostic.line, Some(7));
        assert_eq!(diagnostic.column, Some(2));
        assert_eq!(diagnostic.message, "unused import");
    }

    #[test]
    fn parses_bare_error_without_location() {
        let diagnostic = Diagnostic::parse("error: no Kotlin source files found").unwrap();
        assert_eq!(diagnostic.severity, Severity::Error);
        assert_eq!(diagnostic.file, None);
        assert_eq!(diagnostic.line, None);
        assert_eq!(diagnostic.message, "no Kotlin source files found");
    }

    #[test]
    fn ignores_noise_lines() {
        for line in [
            "BUILD SUCCESSFUL in 3s",
            "BUILD FAILED in 2s",
            "> Task :app:compileDebugKotlin",
            "> Task :app:compileDebugKotlin FAILED",
            "FAILURE: Build failed with an exception.",
            "* What went wrong:",
            "at com.example.Foo.bar(Foo.kt:12)",
            "",
            "   ",
        ] {
            assert_eq!(Diagnostic::parse(line), None, "line: {line:?}");
        }
    }

    #[test]
    fn malformed_lines_never_panic() {
        let samples = [
            "",
            " ",
            "e:",
            "e: ",
            "w: :::",
            "e: file:///x.kt:abc:def oops",
            "e: file:///x.kt:99999999999999999999:1 big",
            ": error: ",
            "error:",
            "Main.kt:: error: x",
            "e: (1, 2)",
            "e: file:///x.kt: (",
            "é: ü",
            "\u{0}\u{1}",
            "e: file:///中.kt:1:2 中文错误",
            &"e: ".repeat(500),
            "Main.kt:12: error:",
        ];
        for sample in samples {
            let parsed = Diagnostic::parse(sample);
            if let Some(diagnostic) = &parsed {
                // Whatever was parsed must still be printable.
                let _ = diagnostic.to_string();
                let _ = diagnostic.location();
            }
            let _ = CompileReport::parse(sample);
        }

        // A huge line number is dropped instead of overflowing.
        let diagnostic =
            Diagnostic::parse("e: file:///C:/x.kt:99999999999999999999:1 big").unwrap();
        assert_eq!(diagnostic.file.as_deref(), Some("C:/x.kt"));
        assert_eq!(diagnostic.line, None);

        // A file URL without a drive letter stays a Unix path.
        let unix = Diagnostic::parse("e: file:///x.kt:1:1 oops").unwrap();
        assert_eq!(unix.file.as_deref(), Some("/x.kt"));
    }

    #[test]
    fn location_formats_file_and_position() {
        let full =
            Diagnostic::parse("e: file:///C:/p/Main.kt:12:5 Unresolved reference: greeting").unwrap();
        assert_eq!(full.location().as_deref(), Some("C:/p/Main.kt:12:5"));

        let line_only = Diagnostic::parse("Main.kt:7: error: x").unwrap();
        assert_eq!(line_only.location().as_deref(), Some("Main.kt:7"));

        let bare = Diagnostic::parse("error: x").unwrap();
        assert_eq!(bare.location(), None);
    }

    #[test]
    fn display_reads_like_a_problem_line() {
        let located =
            Diagnostic::parse("e: file:///C:/p/Main.kt:12:5 Unresolved reference: greeting").unwrap();
        assert_eq!(
            located.to_string(),
            "error C:/p/Main.kt:12:5: Unresolved reference: greeting"
        );

        let bare = Diagnostic::parse("warning: something odd").unwrap();
        assert_eq!(bare.to_string(), "warning: something odd");
    }

    // -------------------------------------------------------------- report

    #[test]
    fn report_parses_failed_build() {
        let report = CompileReport::parse(FAILING_LOG);
        assert_eq!(report.status, BuildStatus::Failed);
        assert!(report.failed());
        assert_eq!(report.error_count(), 2);
        assert_eq!(report.warning_count(), 1);
        assert_eq!(report.diagnostics.len(), 3);
    }

    #[test]
    fn report_parses_successful_build() {
        let report = CompileReport::parse(SUCCESS_LOG);
        assert_eq!(report.status, BuildStatus::Succeeded);
        assert!(!report.failed());
        assert!(report.diagnostics.is_empty());
    }

    #[test]
    fn report_without_status_line_fails_only_when_errors_exist() {
        let clean = CompileReport::parse("> Task :app:compileDebugKotlin");
        assert_eq!(clean.status, BuildStatus::Unknown);
        assert!(!clean.failed());

        let broken = CompileReport::parse("Main.kt:3: error: oops");
        assert_eq!(broken.status, BuildStatus::Unknown);
        assert!(broken.failed());
    }

    #[test]
    fn report_dedupes_repeated_diagnostics() {
        let line = "e: file:///C:/p/Main.kt:1:1 Unresolved reference: x";
        let report = CompileReport::parse(&format!("{line}\n{line}\n"));
        assert_eq!(report.diagnostics.len(), 1);
    }

    #[test]
    fn first_error_skips_warnings() {
        let report = CompileReport::parse(
            "w: file:///C:/p/Main.kt:1:1 unused\ne: file:///C:/p/Main.kt:2:1 bad\n",
        );
        assert_eq!(report.first_error().unwrap().message, "bad");
    }

    #[test]
    fn report_summary_is_stable() {
        assert_eq!(
            CompileReport::parse(FAILING_LOG).summary(),
            "build failed (2 errors, 1 warning)"
        );
        assert_eq!(
            CompileReport::parse(SUCCESS_LOG).summary(),
            "build succeeded"
        );
        assert_eq!(
            CompileReport::parse("e: x.kt:1:1 bad").summary(),
            "build failed (1 error, 0 warnings)"
        );
    }

    // ------------------------------------------------------------- refresh

    #[test]
    fn register_rejects_duplicate_and_empty_ids() {
        let mut refresh = PreviewRefresh::new();
        assert!(refresh.register("a", "A"));
        assert!(!refresh.register("a", "again"));
        assert!(!refresh.register("  ", "blank"));
        assert!(!refresh.register("", ""));
        assert_eq!(refresh.card_count(), 1);

        // A blank display name falls back to the id.
        assert!(refresh.register("b", ""));
        assert_eq!(refresh.card("b").unwrap().display_name, "b");
    }

    #[test]
    fn unregister_removes_card() {
        let mut refresh = PreviewRefresh::new();
        refresh.register("a", "A");
        assert!(refresh.unregister("a"));
        assert!(!refresh.unregister("a"));
        assert!(refresh.card("a").is_none());
        assert_eq!(refresh.card_count(), 0);
    }

    #[test]
    fn first_successful_compile_renders_every_card() {
        let mut refresh = PreviewRefresh::new();
        refresh.register("a", "A");
        refresh.register("b", "B");

        let outcome = refresh.apply_output(SUCCESS_LOG);
        assert!(outcome.succeeded);
        assert_eq!(outcome.refreshed, vec!["a", "b"]);
        assert!(outcome.stale.is_empty());
        assert!(outcome.failed.is_empty());
        assert_eq!(refresh.card("a").unwrap().state(), CardState::Fresh);
        assert_eq!(refresh.card("a").unwrap().badge(), None);
        assert_eq!(
            refresh.card("a").unwrap().last_good_revision(),
            Some(outcome.revision)
        );
    }

    #[test]
    fn failed_compile_before_render_leaves_card_failed() {
        let mut refresh = PreviewRefresh::new();
        refresh.register("a", "A");

        let outcome = refresh.apply_output(FAILING_LOG);
        assert!(!outcome.succeeded);
        assert_eq!(outcome.failed, vec!["a"]);
        assert_eq!(outcome.error_count, 2);

        let card = refresh.card("a").unwrap();
        assert_eq!(card.state(), CardState::Failed);
        assert_eq!(card.badge(), Some("error"));
        assert!(!card.shows_preview());
        assert_eq!(card.error_count(), 2);
        assert!(card.last_good_revision().is_none());
        assert_eq!(card.error_revision(), Some(outcome.revision));
    }

    #[test]
    fn error_after_render_keeps_preview_stale() {
        let mut refresh = PreviewRefresh::new();
        refresh.register("a", "A");
        let rendered = refresh.apply_output(SUCCESS_LOG);
        let revision = refresh.card("a").unwrap().last_good_revision().unwrap();

        let outcome = refresh.apply_output(FAILING_LOG);
        assert!(!outcome.succeeded);
        assert_eq!(outcome.stale, vec!["a"]);

        let card = refresh.card("a").unwrap();
        assert_eq!(card.state(), CardState::Stale);
        assert_eq!(card.badge(), Some("stale"));
        assert!(card.shows_preview());
        assert_eq!(card.last_good_revision(), Some(revision));
        assert!(outcome.revision > rendered.revision);
        assert_eq!(card.error_count(), 2);
    }

    #[test]
    fn repair_refreshes_stale_previews() {
        let mut refresh = PreviewRefresh::new();
        refresh.register("main", "MainActivity");

        // Broken before the first render.
        refresh.apply_output(FAILING_LOG);
        assert_eq!(refresh.card("main").unwrap().state(), CardState::Failed);

        // Repair -> the card renders.
        let repaired = refresh.apply_output(SUCCESS_LOG);
        assert!(repaired.succeeded);
        assert_eq!(refresh.card("main").unwrap().state(), CardState::Fresh);
        let first_render = refresh.card("main").unwrap().last_good_revision().unwrap();

        // A new error keeps the old render visible as stale.
        refresh.apply_output("e: file:///C:/p/Main.kt:3:1 Syntax error\nBUILD FAILED in 1s\n");
        let card = refresh.card("main").unwrap();
        assert_eq!(card.state(), CardState::Stale);
        assert_eq!(card.last_good_revision(), Some(first_render));
        assert!(card.shows_preview());

        // Repair again -> refreshed at a newer revision.
        let repaired = refresh.apply_output(SUCCESS_LOG);
        assert!(repaired.succeeded);
        let card = refresh.card("main").unwrap();
        assert_eq!(card.state(), CardState::Fresh);
        assert_eq!(card.badge(), None);
        assert_eq!(card.error_count(), 0);
        assert!(card.last_good_revision().unwrap() > first_render);
    }

    #[test]
    fn begin_compile_marks_cards_refreshing_and_keeps_render() {
        let mut refresh = PreviewRefresh::new();
        refresh.register("a", "A");
        let rendered = refresh.apply_output(SUCCESS_LOG);
        let revision = refresh.revision();

        let next = refresh.begin_compile();
        assert_eq!(next, revision + 1);
        assert!(refresh.is_compiling());

        let card = refresh.card("a").unwrap();
        assert_eq!(card.state(), CardState::Refreshing);
        assert_eq!(card.badge(), Some("refreshing"));
        assert!(card.shows_preview());
        assert_eq!(
            card.last_good_revision(),
            Some(rendered.revision),
            "the old render survives while compiling"
        );
        assert!(refresh.refresh_needed().is_empty());
    }

    #[test]
    fn refresh_needed_lists_stale_and_failed_cards() {
        let mut refresh = PreviewRefresh::new();
        refresh.register("a", "A");
        refresh.register("b", "B");
        refresh.apply_output(SUCCESS_LOG);
        refresh.apply_output("BUILD FAILED in 1s\n");
        assert_eq!(refresh.refresh_needed(), vec!["a", "b"]);

        let mut fresh_set = PreviewRefresh::new();
        fresh_set.register("x", "X");
        fresh_set.apply_output("BUILD FAILED in 1s\n");
        assert_eq!(fresh_set.refresh_needed(), vec!["x"]);

        // Once repaired nothing needs a refresh.
        refresh.apply_output(SUCCESS_LOG);
        assert!(refresh.refresh_needed().is_empty());
    }

    #[test]
    fn warnings_do_not_block_refresh() {
        let mut refresh = PreviewRefresh::new();
        refresh.register("a", "A");
        let outcome = refresh.apply_output(
            "w: file:///C:/p/Main.kt:3:1 Unused variable\nBUILD SUCCESSFUL in 1s\n",
        );
        assert!(outcome.succeeded);
        assert_eq!(refresh.card("a").unwrap().state(), CardState::Fresh);
    }

    #[test]
    fn apply_output_handles_empty_input() {
        let mut refresh = PreviewRefresh::new();
        refresh.register("a", "A");
        let outcome = refresh.apply_output("");
        assert!(outcome.succeeded, "an empty log carries no failure");
        assert_eq!(refresh.card("a").unwrap().state(), CardState::Fresh);
    }

    #[test]
    fn revision_increases_on_each_cycle() {
        let mut refresh = PreviewRefresh::new();
        let first = refresh.apply_output(SUCCESS_LOG).revision;
        let second = refresh.apply_output(SUCCESS_LOG).revision;
        assert!(second > first);
        assert_eq!(refresh.revision(), second);
    }

    #[test]
    fn finish_without_begin_bumps_revision_once() {
        let mut refresh = PreviewRefresh::new();
        refresh.register("a", "A");
        let outcome = refresh.finish_compile(CompileReport::parse(SUCCESS_LOG));
        assert_eq!(refresh.revision(), 1);
        assert_eq!(outcome.revision, 1);
        assert_eq!(refresh.card("a").unwrap().state(), CardState::Fresh);
    }

    #[test]
    fn summary_counts_states() {
        let mut refresh = PreviewRefresh::new();
        assert_eq!(refresh.summary(), "0 previews: 0 fresh, 0 stale, 0 failed");

        refresh.register("a", "A");
        refresh.register("b", "B");
        refresh.apply_output(SUCCESS_LOG);
        assert_eq!(refresh.summary(), "2 previews: 2 fresh, 0 stale, 0 failed");

        refresh.begin_compile();
        assert_eq!(
            refresh.summary(),
            "2 previews: 0 fresh, 0 stale, 0 failed, 2 refreshing (compiling)"
        );

        refresh.finish_compile(CompileReport::parse("e: x.kt:1:1 Bad\n"));
        assert_eq!(
            refresh.summary(),
            "2 previews: 0 fresh, 2 stale, 0 failed; 1 compile error"
        );
        assert!(refresh.has_errors());
    }
}
