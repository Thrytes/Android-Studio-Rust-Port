//! Merging two coverage sessions of the same build (catalog RS-639).
//!
//! A coverage-enabled test run writes one JaCoCo XML report per session, and
//! after a partial run (one test class, one shard, one device) the interesting
//! question is what the *combination* of two sessions covered: a line missed
//! in both is a real gap, while a line missed in one session and covered in
//! the other is exactly what the merge exists to reveal.
//!
//! # Input format
//!
//! JaCoCo XML as written to `build/reports/coverage/.../report.xml`. Only the
//! source-file section is read; class and method counters belong to the
//! `coverage` module and are ignored here:
//!
//! ```xml
//! <report name="app">
//!   <sessioninfo id="DEV-7f3a" start="1705312800123" dump="1705312845678"/>
//!   <package name="com/example/notes">
//!     <sourcefile name="NoteValidator.kt">
//!       <line nr="12" mi="0" ci="4" mb="0" cb="2"/>
//!       <line nr="15" mi="3" ci="0" mb="2" cb="0"/>
//!     </sourcefile>
//!   </package>
//! </report>
//! ```
//!
//! - A file is identified as `package/sourcefile`
//!   (`com/example/notes/NoteValidator.kt`), matching JaCoCo's own path
//!   notation; two packages may each contain a `Main.kt`.
//! - `nr` is a 1-based line number; a row without a valid `nr` (including
//!   `0`) is skipped.
//! - `mi`/`ci` are missed/covered instructions and `mb`/`cb` missed/covered
//!   branches. An absent or non-numeric value counts as zero, and a repeated
//!   line row keeps the last entry.
//! - Attribute order and quote style do not matter, and the five predefined
//!   XML entities are decoded in names.
//!
//! # Merge semantics
//!
//! Line coverage is binary and exact: a line was executed when either
//! session covered at least one instruction on it ([`LineOutcome`]).
//!
//! Instruction and branch counts are merged as an interval instead
//! ([`MergedCount`]): the lower bound is the larger covered count of the two
//! sessions, the upper bound assumes both sessions covered disjoint units
//! (`min(total, sum)`). JaCoCo rows carry no branch identity, so a line where
//! both sessions covered some branches cannot say whether it was the same
//! branch; the merge reports the bounds and marks the line ambiguous instead
//! of inventing an exact number.
//!
//! Two sessions are meant to come from the same build. When the per-line
//! instruction or branch totals disagree, the line still merges (using the
//! larger total) but is listed in [`MergeReport::mismatches`] - a stale or
//! different-revision report is visible instead of silently averaged.
//!
//! Nothing here panics: the XML is scanned incrementally, a truncated report
//! yields the rows that completed, and unknown elements are ignored.
//!
//! The module is std-only and self-contained, so it compiles and tests on its
//! own: `rustc --edition 2021 --test src/coveragemerge.rs`.

use std::collections::BTreeMap;

// ---------------------------------------------------------------------------
// Session model
// ---------------------------------------------------------------------------

/// Instruction and branch counters of one source line.
///
/// JaCoCo writes them as `mi`/`ci` (missed/covered instructions) and
/// `mb`/`cb` (missed/covered branches).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct LineCoverage {
    /// Instructions on the line that never executed (`mi`).
    pub missed_instructions: u32,
    /// Instructions on the line that executed (`ci`).
    pub covered_instructions: u32,
    /// Branch outcomes on the line that never executed (`mb`).
    pub missed_branches: u32,
    /// Branch outcomes on the line that executed (`cb`).
    pub covered_branches: u32,
}

impl LineCoverage {
    /// Total instructions on the line (`mi + ci`), saturating on malformed
    /// values that overflow.
    pub fn instructions(&self) -> u32 {
        self.missed_instructions
            .saturating_add(self.covered_instructions)
    }

    /// Total branch outcomes on the line (`mb + cb`), saturating on malformed
    /// values that overflow.
    pub fn branches(&self) -> u32 {
        self.missed_branches.saturating_add(self.covered_branches)
    }

    /// Whether the line executed in this session.
    ///
    /// A line row with no covered instructions counts as missed: JaCoCo only
    /// writes a row for a line with code, so `ci = 0` means none of it ran.
    pub fn is_covered(&self) -> bool {
        self.covered_instructions > 0
    }
}

/// One JVM that contributed to a report (`<sessioninfo>`).
///
/// `start` and `dump` are milliseconds since the Unix epoch as JaCoCo writes
/// them; a missing or non-numeric value is `None`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SessionInfo {
    pub id: String,
    pub start: Option<i64>,
    pub dump: Option<i64>,
}

/// One source file and its per-line coverage.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SourceFile {
    /// `package/sourcefile`, e.g. `com/example/notes/NoteValidator.kt`.
    pub path: String,
    /// Line number (1-based) to coverage, in ascending order.
    pub lines: BTreeMap<u32, LineCoverage>,
}

/// One parsed JaCoCo session.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CoverageSession {
    /// The `<report name="...">` value, if any.
    pub name: String,
    /// Every `<sessioninfo>` row, in document order.
    pub infos: Vec<SessionInfo>,
    /// Source files keyed by `package/sourcefile`, sorted.
    pub files: BTreeMap<String, SourceFile>,
}

impl CoverageSession {
    /// Parse a JaCoCo XML report. Equivalent to [`parse_session`].
    pub fn parse(xml: &str) -> CoverageSession {
        parse_session(xml)
    }

    /// The file named `path`, if the report contains it.
    pub fn file(&self, path: &str) -> Option<&SourceFile> {
        self.files.get(path)
    }

    /// Coverage of one line, if the report contains it.
    pub fn line(&self, path: &str, number: u32) -> Option<LineCoverage> {
        self.files
            .get(path)
            .and_then(|file| file.lines.get(&number))
            .copied()
    }

    /// Number of distinct lines across all files.
    pub fn line_count(&self) -> usize {
        self.files.values().map(|file| file.lines.len()).sum()
    }

    /// Number of lines executed in this session.
    pub fn covered_line_count(&self) -> usize {
        self.files
            .values()
            .flat_map(|file| file.lines.values())
            .filter(|line| line.is_covered())
            .count()
    }
}

// ---------------------------------------------------------------------------
// Merge model
// ---------------------------------------------------------------------------

/// Merged covered/total units with the uncertainty made explicit.
///
/// `covered_lower` is guaranteed (the best of the two sessions alone),
/// `covered_upper` is the best case where both sessions covered disjoint
/// units. The two are equal when the merge is exact.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct MergedCount {
    /// Total units on the line: the larger total of the two sessions.
    pub total: u32,
    /// Guaranteed covered units.
    pub covered_lower: u32,
    /// Maximum possible covered units.
    pub covered_upper: u32,
}

impl MergedCount {
    /// Whether the two sessions pin the covered count down exactly.
    pub fn is_exact(&self) -> bool {
        self.covered_lower == self.covered_upper
    }

    /// Guaranteed missed units (best case for the union).
    pub fn missed_lower(&self) -> u32 {
        self.total.saturating_sub(self.covered_upper)
    }

    /// Maximum possible missed units (worst case for the union).
    pub fn missed_upper(&self) -> u32 {
        self.total.saturating_sub(self.covered_lower)
    }
}

/// What happened to one line across the two sessions.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LineOutcome {
    /// Present and executed in both sessions.
    CoveredByBoth,
    /// Present in both, executed only in the first.
    CoveredByFirstOnly,
    /// Present in both, executed only in the second.
    CoveredBySecondOnly,
    /// Present in both, executed in neither.
    MissedByBoth,
    /// The second session has no row for the line.
    OnlyInFirst { covered: bool },
    /// The first session has no row for the line.
    OnlyInSecond { covered: bool },
}

impl LineOutcome {
    /// Whether the merged session executed the line.
    pub fn is_covered(&self) -> bool {
        match self {
            LineOutcome::CoveredByBoth
            | LineOutcome::CoveredByFirstOnly
            | LineOutcome::CoveredBySecondOnly => true,
            LineOutcome::MissedByBoth => false,
            LineOutcome::OnlyInFirst { covered } | LineOutcome::OnlyInSecond { covered } => {
                *covered
            }
        }
    }

    /// Short display label for a results tree.
    pub fn label(&self) -> &'static str {
        match self {
            LineOutcome::CoveredByBoth => "covered (both)",
            LineOutcome::CoveredByFirstOnly => "covered (first only)",
            LineOutcome::CoveredBySecondOnly => "covered (second only)",
            LineOutcome::MissedByBoth => "missed (both)",
            LineOutcome::OnlyInFirst { covered: true } => "covered (first session only)",
            LineOutcome::OnlyInFirst { covered: false } => "missed (first session only)",
            LineOutcome::OnlyInSecond { covered: true } => "covered (second session only)",
            LineOutcome::OnlyInSecond { covered: false } => "missed (second session only)",
        }
    }
}

/// One line after merging two sessions.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MergedLine {
    pub line: u32,
    pub in_first: bool,
    pub in_second: bool,
    pub covered_first: bool,
    pub covered_second: bool,
    /// Exact binary status of the line.
    pub outcome: LineOutcome,
    /// Merged instruction counts.
    pub instructions: MergedCount,
    /// Merged branch counts.
    pub branches: MergedCount,
    /// Whether the two sessions disagreed about a total on this line.
    pub totals_differ: bool,
}

impl MergedLine {
    /// Whether the merged session executed the line.
    pub fn is_covered(&self) -> bool {
        self.outcome.is_covered()
    }
}

/// One source file after merging two sessions.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MergedFile {
    pub path: String,
    /// Union of both sessions' lines, ascending.
    pub lines: Vec<MergedLine>,
}

impl MergedFile {
    /// One merged line by number.
    pub fn line(&self, number: u32) -> Option<&MergedLine> {
        self.lines.iter().find(|line| line.line == number)
    }

    /// Number of lines in the union.
    pub fn line_count(&self) -> usize {
        self.lines.len()
    }

    /// Number of lines executed in at least one session.
    pub fn covered_lines(&self) -> usize {
        self.lines.iter().filter(|line| line.is_covered()).count()
    }

    /// Number of lines executed by the first session.
    pub fn covered_by_first(&self) -> usize {
        self.lines.iter().filter(|line| line.covered_first).count()
    }

    /// Number of lines executed by the second session.
    pub fn covered_by_second(&self) -> usize {
        self.lines.iter().filter(|line| line.covered_second).count()
    }

    /// Lines the second session covered that the first did not, ascending.
    pub fn newly_covered(&self) -> Vec<u32> {
        self.lines
            .iter()
            .filter(|line| line.covered_second && !line.covered_first)
            .map(|line| line.line)
            .collect()
    }
}

/// A line whose totals disagree between the sessions.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LineMismatch {
    pub path: String,
    pub line: u32,
    /// `(first total, second total)` when instruction totals differ.
    pub instruction_totals: Option<(u32, u32)>,
    /// `(first total, second total)` when branch totals differ.
    pub branch_totals: Option<(u32, u32)>,
}

/// Totals of a merge, used by the summary line of the Coverage window.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct MergeSummary {
    /// Distinct lines across the union of files.
    pub lines_total: usize,
    /// Lines executed by the first session.
    pub lines_covered_first: usize,
    /// Lines executed by the second session.
    pub lines_covered_second: usize,
    /// Lines executed by at least one session.
    pub lines_covered_merged: usize,
    /// `lines_covered_merged - lines_covered_first`: what the second
    /// session added over the first.
    pub lines_gained_over_first: usize,
    /// Sum of branch totals.
    pub branches_total: u32,
    /// Sum of guaranteed covered branches.
    pub branches_covered_lower: u32,
    /// Sum of maximum possible covered branches.
    pub branches_covered_upper: u32,
    /// Lines with branches whose merged count is exact.
    pub branch_lines_exact: usize,
    /// Lines with branches whose merged count is an interval.
    pub branch_lines_ambiguous: usize,
}

/// Result of merging two sessions.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MergeReport {
    /// Files in the union, sorted by path.
    pub files: Vec<MergedFile>,
    /// Files only the first session reported.
    pub only_in_first: Vec<String>,
    /// Files only the second session reported.
    pub only_in_second: Vec<String>,
    /// Lines whose totals disagree between the sessions.
    pub mismatches: Vec<LineMismatch>,
    pub summary: MergeSummary,
}

impl MergeReport {
    /// One merged file by path.
    pub fn file(&self, path: &str) -> Option<&MergedFile> {
        self.files.iter().find(|file| file.path == path)
    }

    /// Merged line coverage as a percentage.
    pub fn percent_covered(&self) -> f64 {
        percent(
            self.summary.lines_covered_merged,
            self.summary.lines_total,
        )
    }

    /// First-session line coverage as a percentage.
    pub fn percent_covered_first(&self) -> f64 {
        percent(self.summary.lines_covered_first, self.summary.lines_total)
    }

    /// Second-session line coverage as a percentage.
    pub fn percent_covered_second(&self) -> f64 {
        percent(self.summary.lines_covered_second, self.summary.lines_total)
    }

    /// Whether the union covered every line (an empty report is not "fully
    /// covered" - there is nothing to claim).
    pub fn is_fully_covered(&self) -> bool {
        self.summary.lines_total > 0
            && self.summary.lines_covered_merged == self.summary.lines_total
    }

    /// Every line the merged session did not cover, as `(path, line)`.
    pub fn uncovered(&self) -> Vec<(String, u32)> {
        let mut out = Vec::new();
        for file in &self.files {
            for line in &file.lines {
                if !line.is_covered() {
                    out.push((file.path.clone(), line.line));
                }
            }
        }
        out
    }

    /// Verify that the merged report covers the expected lines.
    ///
    /// Returns one entry per expectation that does not hold, so an empty
    /// result means every listed line exists and was executed.
    pub fn verify_covered(&self, expected: &[(&str, u32)]) -> Vec<VerificationFailure> {
        let mut failures = Vec::new();
        for &(path, line) in expected {
            let reason = match self.file(path) {
                None => Some(VerifyReason::MissingFile),
                Some(file) => match file.line(line) {
                    None => Some(VerifyReason::MissingLine),
                    Some(merged) if !merged.is_covered() => Some(VerifyReason::NotCovered),
                    Some(_) => None,
                },
            };
            if let Some(reason) = reason {
                failures.push(VerificationFailure {
                    path: path.to_string(),
                    line,
                    reason,
                });
            }
        }
        failures
    }
}

/// One failed expectation of [`MergeReport::verify_covered`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VerificationFailure {
    pub path: String,
    pub line: u32,
    pub reason: VerifyReason,
}

/// Why an expected covered line did not verify.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VerifyReason {
    /// No file with that path is in the merged report.
    MissingFile,
    /// The file exists but has no row for the line.
    MissingLine,
    /// The line exists but was not executed in either session.
    NotCovered,
}

impl VerifyReason {
    pub fn label(&self) -> &'static str {
        match self {
            VerifyReason::MissingFile => "file not in report",
            VerifyReason::MissingLine => "line not in report",
            VerifyReason::NotCovered => "line not covered",
        }
    }
}

/// `covered / total` as a percentage, `0.0` for an empty total.
pub fn percent(covered: usize, total: usize) -> f64 {
    if total == 0 {
        0.0
    } else {
        covered as f64 / total as f64 * 100.0
    }
}

// ---------------------------------------------------------------------------
// XML parsing
// ---------------------------------------------------------------------------

/// Parse a JaCoCo XML report into a [`CoverageSession`].
///
/// The scan is incremental: a truncated report keeps the rows that completed,
/// unknown elements are ignored and malformed attributes are treated as
/// absent. Never panics.
pub fn parse_session(xml: &str) -> CoverageSession {
    let mut session = CoverageSession::default();
    let mut stack: Vec<OpenFrame<'_>> = Vec::new();
    let mut pos = 0;

    while pos < xml.len() {
        let Some(offset) = xml[pos..].find('<') else {
            break;
        };
        pos += offset;
        let rest = &xml[pos..];

        if rest.starts_with("<!--") {
            let Some(end) = rest.find("-->") else { break };
            pos += end + 3;
            continue;
        }
        if rest.starts_with("<![CDATA[") {
            let Some(end) = rest.find("]]>") else { break };
            pos += end + 3;
            continue;
        }
        if rest.starts_with("<?") {
            let Some(end) = rest.find("?>") else { break };
            pos += end + 2;
            continue;
        }
        if rest.starts_with("<!") {
            let Some(end) = find_doctype_end(rest) else { break };
            pos += end;
            continue;
        }

        let Some(end) = find_tag_end(rest) else { break };
        let raw = &rest[..end];
        pos += end;

        if let Some(body) = raw
            .strip_prefix("</")
            .and_then(|body| body.strip_suffix('>'))
        {
            close_tag(&mut stack, tag_name(body));
            continue;
        }

        let Some(body) = raw
            .strip_prefix('<')
            .and_then(|body| body.strip_suffix('>'))
        else {
            continue;
        };
        let self_closing = body.trim_end().ends_with('/');
        let content = if self_closing {
            body.trim_end().strip_suffix('/').unwrap_or(body)
        } else {
            body
        };
        let name = tag_name(content);
        if name.is_empty() {
            continue;
        }

        match name {
            "report" => {
                if session.name.is_empty() {
                    if let Some(value) = attr_value(content, "name") {
                        session.name = decode_entities(value);
                    }
                }
            }
            "sessioninfo" => {
                session.infos.push(SessionInfo {
                    id: attr_value(content, "id")
                        .map(decode_entities)
                        .unwrap_or_default(),
                    start: attr_value(content, "start").and_then(parse_timestamp),
                    dump: attr_value(content, "dump").and_then(parse_timestamp),
                });
            }
            "line" => {
                if let Some(path) = current_file(&stack) {
                    if let Some((number, coverage)) = parse_line(content) {
                        session
                            .files
                            .entry(path.to_string())
                            .or_insert_with(|| SourceFile {
                                path: path.to_string(),
                                lines: BTreeMap::new(),
                            })
                            .lines
                            .insert(number, coverage);
                    }
                }
            }
            _ => {}
        }

        if !self_closing {
            let kind = match name {
                "package" => FrameKind::Package(
                    attr_value(content, "name")
                        .map(decode_entities)
                        .unwrap_or_default(),
                ),
                "sourcefile" => {
                    let file = attr_value(content, "name")
                        .map(decode_entities)
                        .unwrap_or_default();
                    if file.is_empty() {
                        FrameKind::Other
                    } else {
                        match current_package(&stack) {
                            Some(package) if !package.is_empty() => {
                                FrameKind::SourceFile(format!("{package}/{file}"))
                            }
                            _ => FrameKind::SourceFile(file),
                        }
                    }
                }
                _ => FrameKind::Other,
            };
            stack.push(OpenFrame { tag: name, kind });
        }
    }

    session
}

struct OpenFrame<'a> {
    tag: &'a str,
    kind: FrameKind,
}

enum FrameKind {
    Package(String),
    SourceFile(String),
    Other,
}

fn current_package<'a>(stack: &'a [OpenFrame<'_>]) -> Option<&'a str> {
    stack.iter().rev().find_map(|frame| match &frame.kind {
        FrameKind::Package(name) => Some(name.as_str()),
        _ => None,
    })
}

fn current_file<'a>(stack: &'a [OpenFrame<'_>]) -> Option<&'a str> {
    stack.iter().rev().find_map(|frame| match &frame.kind {
        FrameKind::SourceFile(path) => Some(path.as_str()),
        _ => None,
    })
}

/// One `<line>` row: a valid 1-based `nr` plus the four counters.
fn parse_line(tag: &str) -> Option<(u32, LineCoverage)> {
    let number: u32 = attr_value(tag, "nr")?.trim().parse().ok()?;
    if number == 0 {
        return None;
    }
    Some((
        number,
        LineCoverage {
            missed_instructions: counter(tag, "mi"),
            covered_instructions: counter(tag, "ci"),
            missed_branches: counter(tag, "mb"),
            covered_branches: counter(tag, "cb"),
        },
    ))
}

/// A counter attribute; absent, negative, huge or non-numeric values are 0.
fn counter(tag: &str, wanted: &str) -> u32 {
    attr_value(tag, wanted)
        .and_then(|value| value.trim().parse().ok())
        .unwrap_or(0)
}

fn parse_timestamp(value: &str) -> Option<i64> {
    value.trim().parse().ok()
}

/// Pop the matching element and anything left open inside it.
fn close_tag(stack: &mut Vec<OpenFrame<'_>>, name: &str) {
    if let Some(index) = stack.iter().rposition(|frame| frame.tag == name) {
        stack.truncate(index);
    }
}

/// Element name at the start of a tag body.
fn tag_name(body: &str) -> &str {
    let body = body.trim_start();
    let end = body
        .find(|c: char| c.is_whitespace() || c == '/')
        .unwrap_or(body.len());
    &body[..end]
}

/// Value of `wanted`, ignoring attribute order and quote style.
fn attr_value<'a>(tag: &'a str, wanted: &str) -> Option<&'a str> {
    let mut rest = tag.trim_start();
    // Skip the element name; it is not an attribute.
    let name_end = rest
        .find(|c: char| c.is_whitespace())
        .unwrap_or(rest.len());
    rest = &rest[name_end..];

    loop {
        rest = rest.trim_start();
        if rest.is_empty() {
            return None;
        }

        let eq = rest.find('=')?;
        let name = rest[..eq].trim();
        rest = rest[eq + 1..].trim_start();

        let value;
        match rest.chars().next() {
            Some(quote @ ('"' | '\'')) => {
                let after = &rest[quote.len_utf8()..];
                let end = after.find(quote)?;
                value = &after[..end];
                rest = &after[end + quote.len_utf8()..];
            }
            Some(_) => {
                let end = rest.find(char::is_whitespace).unwrap_or(rest.len());
                value = &rest[..end];
                rest = &rest[end..];
            }
            None => return None,
        }

        if name == wanted {
            return Some(value);
        }
    }
}

/// Decode the five predefined XML entities; unknown entities stay verbatim.
fn decode_entities(value: &str) -> String {
    if !value.contains('&') {
        return value.to_string();
    }
    let mut out = String::with_capacity(value.len());
    let mut rest = value;
    while let Some(index) = rest.find('&') {
        out.push_str(&rest[..index]);
        rest = &rest[index..];
        let Some(end) = rest.find(';') else {
            out.push_str(rest);
            return out;
        };
        match &rest[1..end] {
            "amp" => out.push('&'),
            "lt" => out.push('<'),
            "gt" => out.push('>'),
            "quot" => out.push('"'),
            "apos" => out.push('\''),
            _ => out.push_str(&rest[..=end]),
        }
        rest = &rest[end + 1..];
    }
    out.push_str(rest);
    out
}

/// Find the closing `>` of a tag, ignoring `>` inside quoted attributes.
fn find_tag_end(text: &str) -> Option<usize> {
    let bytes = text.as_bytes();
    let mut quote = None;

    for (index, &byte) in bytes.iter().enumerate().skip(1) {
        match quote {
            Some(q) if byte == q => quote = None,
            Some(_) => {}
            None => match byte {
                b'\'' | b'"' => quote = Some(byte),
                b'>' => return Some(index + 1),
                _ => {}
            },
        }
    }
    None
}

/// Find the end of `<!...>`, allowing a DOCTYPE internal subset to contain `>`.
fn find_doctype_end(text: &str) -> Option<usize> {
    let bytes = text.as_bytes();
    let mut quote = None;
    let mut brackets = 0usize;

    for (index, &byte) in bytes.iter().enumerate().skip(2) {
        match quote {
            Some(q) if byte == q => quote = None,
            Some(_) => {}
            None => match byte {
                b'\'' | b'"' => quote = Some(byte),
                b'[' => brackets += 1,
                b']' => brackets = brackets.saturating_sub(1),
                b'>' if brackets == 0 => return Some(index + 1),
                _ => {}
            },
        }
    }
    None
}

// ---------------------------------------------------------------------------
// Merging
// ---------------------------------------------------------------------------

/// Merge two parsed sessions.
///
/// Files and lines are the union of both sessions, sorted. See the module
/// documentation for the exactness rules.
pub fn merge(first: &CoverageSession, second: &CoverageSession) -> MergeReport {
    let mut report = MergeReport {
        files: Vec::new(),
        only_in_first: Vec::new(),
        only_in_second: Vec::new(),
        mismatches: Vec::new(),
        summary: MergeSummary::default(),
    };

    let mut paths: Vec<&String> = first.files.keys().chain(second.files.keys()).collect();
    paths.sort();
    paths.dedup();

    for path in paths {
        let a = first.files.get(path);
        let b = second.files.get(path);
        if b.is_none() {
            report.only_in_first.push(path.clone());
        }
        if a.is_none() {
            report.only_in_second.push(path.clone());
        }

        let mut numbers: Vec<u32> = Vec::new();
        if let Some(file) = a {
            numbers.extend(file.lines.keys().copied());
        }
        if let Some(file) = b {
            numbers.extend(file.lines.keys().copied());
        }
        numbers.sort_unstable();
        numbers.dedup();

        let mut lines = Vec::with_capacity(numbers.len());
        for number in numbers {
            let first_line = a.and_then(|file| file.lines.get(&number)).copied();
            let second_line = b.and_then(|file| file.lines.get(&number)).copied();
            let Some(merged) =
                merge_line(path, number, first_line, second_line, &mut report.mismatches)
            else {
                continue;
            };

            let summary = &mut report.summary;
            summary.lines_total += 1;
            if merged.covered_first {
                summary.lines_covered_first += 1;
            }
            if merged.covered_second {
                summary.lines_covered_second += 1;
            }
            if merged.is_covered() {
                summary.lines_covered_merged += 1;
            }
            summary.branches_total = summary.branches_total.saturating_add(merged.branches.total);
            summary.branches_covered_lower = summary
                .branches_covered_lower
                .saturating_add(merged.branches.covered_lower);
            summary.branches_covered_upper = summary
                .branches_covered_upper
                .saturating_add(merged.branches.covered_upper);
            if merged.branches.total > 0 {
                if merged.branches.is_exact() {
                    summary.branch_lines_exact += 1;
                } else {
                    summary.branch_lines_ambiguous += 1;
                }
            }

            lines.push(merged);
        }

        report.files.push(MergedFile {
            path: path.clone(),
            lines,
        });
    }

    report.summary.lines_gained_over_first = report
        .summary
        .lines_covered_merged
        .saturating_sub(report.summary.lines_covered_first);

    report
}

/// Parse two JaCoCo reports and merge them.
pub fn merge_xml(first: &str, second: &str) -> MergeReport {
    merge(&parse_session(first), &parse_session(second))
}

fn merge_line(
    path: &str,
    number: u32,
    first: Option<LineCoverage>,
    second: Option<LineCoverage>,
    mismatches: &mut Vec<LineMismatch>,
) -> Option<MergedLine> {
    if first.is_none() && second.is_none() {
        return None;
    }

    let in_first = first.is_some();
    let in_second = second.is_some();
    let covered_first = first.map(|line| line.is_covered()).unwrap_or(false);
    let covered_second = second.map(|line| line.is_covered()).unwrap_or(false);

    let outcome = match (in_first, in_second) {
        (true, true) => match (covered_first, covered_second) {
            (true, true) => LineOutcome::CoveredByBoth,
            (true, false) => LineOutcome::CoveredByFirstOnly,
            (false, true) => LineOutcome::CoveredBySecondOnly,
            (false, false) => LineOutcome::MissedByBoth,
        },
        (true, false) => LineOutcome::OnlyInFirst {
            covered: covered_first,
        },
        (false, true) => LineOutcome::OnlyInSecond {
            covered: covered_second,
        },
        (false, false) => return None,
    };

    let instructions = merge_count(
        first.map(|line| (line.instructions(), line.covered_instructions)),
        second.map(|line| (line.instructions(), line.covered_instructions)),
    );
    let branches = merge_count(
        first.map(|line| (line.branches(), line.covered_branches)),
        second.map(|line| (line.branches(), line.covered_branches)),
    );

    let mut instruction_totals = None;
    let mut branch_totals = None;
    if let (Some(a), Some(b)) = (first, second) {
        if a.instructions() != b.instructions() {
            instruction_totals = Some((a.instructions(), b.instructions()));
        }
        if a.branches() != b.branches() {
            branch_totals = Some((a.branches(), b.branches()));
        }
        if instruction_totals.is_some() || branch_totals.is_some() {
            mismatches.push(LineMismatch {
                path: path.to_string(),
                line: number,
                instruction_totals,
                branch_totals,
            });
        }
    }

    Some(MergedLine {
        line: number,
        in_first,
        in_second,
        covered_first,
        covered_second,
        outcome,
        instructions,
        branches,
        totals_differ: instruction_totals.is_some() || branch_totals.is_some(),
    })
}

/// Merge `(total, covered)` pairs into guaranteed/best-case bounds.
fn merge_count(first: Option<(u32, u32)>, second: Option<(u32, u32)>) -> MergedCount {
    let total = first
        .map_or(0, |value| value.0)
        .max(second.map_or(0, |value| value.0));
    let covered_lower = first
        .map_or(0, |value| value.1)
        .max(second.map_or(0, |value| value.1))
        .min(total);
    // u64 keeps the sum of two u32 counters from overflowing.
    let sum = u64::from(first.map_or(0, |value| value.1))
        + u64::from(second.map_or(0, |value| value.1));
    let covered_upper = (sum.min(u64::from(u32::MAX)) as u32).min(total);

    MergedCount {
        total,
        covered_lower,
        covered_upper,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FIRST: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<!DOCTYPE report PUBLIC "-//JACOCO//DTD Report 1.1//EN" "report.dtd">
<report name="app">
  <sessioninfo id="DEV-7f3a" start="1705312800123" dump="1705312845678"/>
  <package name="com/example/notes">
    <class name="com/example/notes/NoteValidator" sourcefilename="NoteValidator.kt">
      <counter type="LINE" missed="2" covered="3"/>
    </class>
    <sourcefile name="NoteValidator.kt">
      <line nr="12" mi="0" ci="4" mb="0" cb="2"/>
      <line nr="15" mi="3" ci="0" mb="2" cb="0"/>
      <line nr="18" mi="0" ci="2" mb="1" cb="1"/>
    </sourcefile>
  </package>
</report>"#;

    const SECOND: &str = r#"<report name="app">
  <sessioninfo id="DEV-7f3a" start="1705312800123" dump="1705312860000"/>
  <package name="com/example/notes">
    <sourcefile name="NoteValidator.kt">
      <line nr="12" mi="0" ci="4" mb="0" cb="2"/>
      <line nr="15" mi="0" ci="3" mb="0" cb="2"/>
      <line nr="18" mi="0" ci="2" mb="1" cb="1"/>
      <line nr="21" mi="1" ci="0" mb="0" cb="0"/>
    </sourcefile>
  </package>
</report>"#;

    fn session(xml: &str) -> CoverageSession {
        parse_session(xml)
    }

    #[test]
    fn parses_source_lines_and_metadata() {
        let parsed = session(FIRST);

        assert_eq!(parsed.name, "app");
        assert_eq!(parsed.infos.len(), 1);
        assert_eq!(parsed.infos[0].id, "DEV-7f3a");
        assert_eq!(parsed.infos[0].start, Some(1_705_312_800_123));
        assert_eq!(parsed.infos[0].dump, Some(1_705_312_845_678));

        let file = parsed.file("com/example/notes/NoteValidator.kt").unwrap();
        assert_eq!(file.lines.len(), 3);
        assert_eq!(
            file.lines[&12],
            LineCoverage {
                missed_instructions: 0,
                covered_instructions: 4,
                missed_branches: 0,
                covered_branches: 2,
            }
        );
        assert!(!file.lines[&15].is_covered());
        assert!(file.lines[&18].is_covered());
        assert_eq!(parsed.line_count(), 3);
        assert_eq!(parsed.covered_line_count(), 2);
    }

    #[test]
    fn file_identity_includes_the_package() {
        let xml = r#"<report>
            <package name="com/one"><sourcefile name="Main.kt"><line nr="1" ci="1"/></sourcefile></package>
            <package name="com/two"><sourcefile name="Main.kt"><line nr="1" mi="1"/></sourcefile></package>
        </report>"#;
        let parsed = session(xml);

        assert_eq!(parsed.files.len(), 2);
        assert!(parsed.line("com/one/Main.kt", 1).unwrap().is_covered());
        assert!(!parsed.line("com/two/Main.kt", 1).unwrap().is_covered());
    }

    #[test]
    fn attribute_order_quote_style_and_entities() {
        let xml = r#"<report name='A&amp;B'>
            <package name='com/example'>
                <sourcefile name='Odd &lt;Name&gt;.kt'>
                    <line mb='2' nr='7' cb='1' mi='1' ci='3'/>
                </sourcefile>
            </package>
        </report>"#;
        let parsed = session(xml);

        assert_eq!(parsed.name, "A&B");
        let file = parsed.file("com/example/Odd <Name>.kt").unwrap();
        assert_eq!(
            file.lines[&7],
            LineCoverage {
                missed_instructions: 1,
                covered_instructions: 3,
                missed_branches: 2,
                covered_branches: 1,
            }
        );
    }

    #[test]
    fn missing_or_invalid_attributes_default_to_zero() {
        let xml = r#"<report>
            <package name="p">
                <sourcefile name="S.kt">
                    <line nr="1" ci="2"/>
                    <line nr="2" mi="999999999999999999999" ci="1" mb="-3" cb="x"/>
                    <line nr="3" ci="7" mi="0" mb="0" cb="0"/>
                </sourcefile>
            </package>
        </report>"#;
        let parsed = session(xml);
        let file = parsed.file("p/S.kt").unwrap();

        assert_eq!(file.lines[&1].missed_instructions, 0);
        assert_eq!(file.lines[&1].missed_branches, 0);
        // Invalid numbers are dropped, not guessed.
        assert_eq!(file.lines[&2].missed_instructions, 0);
        assert_eq!(file.lines[&2].covered_instructions, 1);
        assert_eq!(file.lines[&2].missed_branches, 0);
        assert_eq!(file.lines[&2].covered_branches, 0);
    }

    #[test]
    fn line_zero_and_nameless_files_are_skipped() {
        let xml = r#"<report>
            <package name="p">
                <sourcefile name="">
                    <line nr="1" ci="1"/>
                </sourcefile>
                <sourcefile name="S.kt">
                    <line nr="0" ci="1"/>
                    <line nr="abc" ci="1"/>
                    <line ci="1"/>
                    <line nr="4" ci="1"/>
                </sourcefile>
            </package>
        </report>"#;
        let parsed = session(xml);

        assert_eq!(parsed.files.len(), 1);
        let file = parsed.file("p/S.kt").unwrap();
        assert_eq!(file.lines.len(), 1);
        assert!(file.lines.contains_key(&4));
    }

    #[test]
    fn duplicate_line_keeps_the_last_entry() {
        let xml = r#"<report><package name="p"><sourcefile name="S.kt">
            <line nr="1" mi="4" ci="0"/>
            <line nr="1" mi="0" ci="2"/>
        </sourcefile></package></report>"#;
        let parsed = session(xml);

        let line = parsed.line("p/S.kt", 1).unwrap();
        assert!(line.is_covered());
        assert_eq!(line.missed_instructions, 0);
        assert_eq!(line.covered_instructions, 2);
    }

    #[test]
    fn truncated_report_keeps_completed_lines() {
        let xml = r#"<report><package name="p"><sourcefile name="S.kt">
            <line nr="1" mi="0" ci="1"/>
            <line nr="2" mi="0" ci="2"#;
        let parsed = session(xml);

        let file = parsed.file("p/S.kt").unwrap();
        assert!(file.lines.contains_key(&1));
        // The incomplete tag is dropped, not guessed.
        assert!(!file.lines.contains_key(&2));
    }

    #[test]
    fn malformed_input_never_panics() {
        let inputs = [
            "",
            "not xml at all < > </ >",
            "<!-- <line nr=\"1\" ci=\"1\"/>",
            "<report><package name=\"p\"><sourcefile name=\"S.kt\"><line nr=\"1\" ci=\"1\"",
            "<line nr='1' ci='1'/>",
            "<report><line nr=\"1\" ci=\"1\"/></report>",
            "<package><sourcefile><line nr=\"1\" ci=\"1\"/><line nr=\"2\"",
            "<!DOCTYPE report [ <!ELEMENT report ANY> ]><report><package name='p'>",
            "<report><sessioninfo id='x' start='soon' dump='-1'/><package><sourcefile name='S.kt'><line nr='1' ci='4294967295' mi='4294967295' cb='4294967295' mb='4294967295'/></sourcefile></package></report>",
            "<report><package name='p'><sourcefile name='S.kt'><line nr='1' ci='1'></line></sourcefile>",
        ];

        for input in inputs {
            // The contract is that parsing returns something, never a panic;
            // individual fields of malformed input are unspecified.
            let parsed = session(input);
            let _ = parsed.line_count();
            let _ = merge(&parsed, &parsed);
        }
    }

    #[test]
    fn merge_reports_complementary_sessions() {
        let report = merge_xml(FIRST, SECOND);
        let file = report.file("com/example/notes/NoteValidator.kt").unwrap();

        assert_eq!(
            file.line(12).unwrap().outcome,
            LineOutcome::CoveredByBoth
        );
        assert_eq!(
            file.line(15).unwrap().outcome,
            LineOutcome::CoveredBySecondOnly
        );
        assert_eq!(
            file.line(18).unwrap().outcome,
            LineOutcome::CoveredByBoth
        );
        assert_eq!(
            file.line(21).unwrap().outcome,
            LineOutcome::OnlyInSecond { covered: false }
        );
        assert!(file.line(15).unwrap().is_covered());
        assert_eq!(file.newly_covered(), vec![15]);
        assert_eq!(file.covered_lines(), 3);
        assert_eq!(file.covered_by_first(), 2);
        assert_eq!(file.covered_by_second(), 3);
    }

    #[test]
    fn merge_outcomes_cover_every_combination() {
        let first = r#"<report><package name="p"><sourcefile name="S.kt">
            <line nr="1" ci="1"/>
            <line nr="2" ci="1"/>
            <line nr="3" mi="1"/>
            <line nr="4" mi="1"/>
            <line nr="5" ci="2"/>
        </sourcefile></package></report>"#;
        let second = r#"<report><package name="p"><sourcefile name="S.kt">
            <line nr="1" ci="1"/>
            <line nr="2" mi="1"/>
            <line nr="3" ci="1"/>
            <line nr="4" mi="1"/>
            <line nr="6" mi="1"/>
        </sourcefile></package></report>"#;
        let report = merge_xml(first, second);
        let file = report.file("p/S.kt").unwrap();

        assert_eq!(file.line(1).unwrap().outcome, LineOutcome::CoveredByBoth);
        assert_eq!(
            file.line(2).unwrap().outcome,
            LineOutcome::CoveredByFirstOnly
        );
        assert_eq!(
            file.line(3).unwrap().outcome,
            LineOutcome::CoveredBySecondOnly
        );
        assert_eq!(file.line(4).unwrap().outcome, LineOutcome::MissedByBoth);
        assert_eq!(
            file.line(5).unwrap().outcome,
            LineOutcome::OnlyInFirst { covered: true }
        );
        assert_eq!(
            file.line(6).unwrap().outcome,
            LineOutcome::OnlyInSecond { covered: false }
        );
        assert!(!file.line(4).unwrap().is_covered());
        assert!(!file.line(6).unwrap().is_covered());
        assert_eq!(file.line_count(), 6);
        // Every outcome has a non-empty display label.
        for line in report
            .files
            .iter()
            .flat_map(|file| file.lines.iter())
        {
            assert!(!line.outcome.label().is_empty());
        }
    }

    #[test]
    fn merge_marks_files_present_in_one_session() {
        let first = r#"<report>
            <package name="p"><sourcefile name="Both.kt"><line nr="1" ci="1"/></sourcefile></package>
            <package name="p"><sourcefile name="OnlyFirst.kt"><line nr="1" ci="1"/></sourcefile></package>
        </report>"#;
        let second = r#"<report>
            <package name="p"><sourcefile name="Both.kt"><line nr="1" ci="1"/></sourcefile></package>
            <package name="p"><sourcefile name="OnlySecond.kt"><line nr="1" mi="1"/></sourcefile></package>
        </report>"#;
        let report = merge_xml(first, second);

        assert_eq!(report.only_in_first, vec!["p/OnlyFirst.kt"]);
        assert_eq!(report.only_in_second, vec!["p/OnlySecond.kt"]);
        assert_eq!(report.files.len(), 3);
        assert_eq!(report.files[0].path, "p/Both.kt");
        assert_eq!(report.files[1].path, "p/OnlyFirst.kt");
        assert_eq!(report.files[2].path, "p/OnlySecond.kt");
    }

    #[test]
    fn branch_counts_are_bounded_when_sessions_overlap() {
        let first = r#"<report><package name="p"><sourcefile name="S.kt">
            <line nr="10" mb="1" cb="1"/>
            <line nr="11" mb="2" cb="0"/>
            <line nr="12" mb="0" cb="2"/>
        </sourcefile></package></report>"#;
        let second = r#"<report><package name="p"><sourcefile name="S.kt">
            <line nr="10" mb="1" cb="1"/>
            <line nr="11" mb="0" cb="2"/>
            <line nr="12" mb="0" cb="2"/>
        </sourcefile></package></report>"#;
        let report = merge_xml(first, second);
        let file = report.file("p/S.kt").unwrap();

        // Both sessions ran one of the two branches; whether it was the same
        // one is unknowable from JaCoCo XML.
        let overlapping = file.line(10).unwrap().branches;
        assert_eq!(overlapping.total, 2);
        assert_eq!(overlapping.covered_lower, 1);
        assert_eq!(overlapping.covered_upper, 2);
        assert!(!overlapping.is_exact());
        assert_eq!(overlapping.missed_lower(), 0);
        assert_eq!(overlapping.missed_upper(), 1);

        // Complementary sessions: every branch is provably covered.
        let complementary = file.line(11).unwrap().branches;
        assert_eq!(complementary.covered_lower, 2);
        assert_eq!(complementary.covered_upper, 2);
        assert!(complementary.is_exact());

        // Identical sessions cannot exceed the total.
        let identical = file.line(12).unwrap().branches;
        assert_eq!(identical.covered_upper, 2);
        assert!(identical.is_exact());

        assert_eq!(report.summary.branches_total, 6);
        assert_eq!(report.summary.branches_covered_lower, 5);
        assert_eq!(report.summary.branches_covered_upper, 6);
        assert_eq!(report.summary.branch_lines_exact, 2);
        assert_eq!(report.summary.branch_lines_ambiguous, 1);
    }

    #[test]
    fn merging_a_session_with_itself_keeps_counts_bounded() {
        let parsed = session(FIRST);
        let report = merge(&parsed, &parsed);

        assert!(report.mismatches.is_empty());
        for line in report.files.iter().flat_map(|file| file.lines.iter()) {
            // Same session on both sides: every line keeps its exact status.
            let expected = if line.covered_first {
                LineOutcome::CoveredByBoth
            } else {
                LineOutcome::MissedByBoth
            };
            assert_eq!(line.outcome, expected);
            assert!(line.instructions.is_exact());
            assert!(line.branches.covered_lower <= line.branches.covered_upper);
            assert!(line.branches.covered_upper <= line.branches.total);
        }

        let file = report.file("com/example/notes/NoteValidator.kt").unwrap();
        // Fully covered and fully missed branch lines are pinned down.
        assert!(file.line(12).unwrap().branches.is_exact());
        assert!(file.line(15).unwrap().branches.is_exact());
        // One of two branches ran in both copies, but JaCoCo rows do not say
        // which - the merge stays an interval instead of guessing.
        let partial = file.line(18).unwrap().branches;
        assert_eq!(partial.total, 2);
        assert_eq!(partial.covered_lower, 1);
        assert_eq!(partial.covered_upper, 2);
        assert!(!partial.is_exact());
    }

    #[test]
    fn merge_flags_total_mismatches() {
        let first = r#"<report><package name="p"><sourcefile name="S.kt">
            <line nr="5" mi="1" ci="2" mb="1" cb="0"/>
        </sourcefile></package></report>"#;
        let second = r#"<report><package name="p"><sourcefile name="S.kt">
            <line nr="5" mi="2" ci="3" mb="0" cb="2"/>
        </sourcefile></package></report>"#;
        let report = merge_xml(first, second);

        assert_eq!(report.mismatches.len(), 1);
        let mismatch = &report.mismatches[0];
        assert_eq!(mismatch.path, "p/S.kt");
        assert_eq!(mismatch.line, 5);
        assert_eq!(mismatch.instruction_totals, Some((3, 5)));
        assert_eq!(mismatch.branch_totals, Some((1, 2)));

        let line = report.file("p/S.kt").unwrap().line(5).unwrap();
        assert!(line.totals_differ);
        assert_eq!(line.instructions.total, 5);
        assert_eq!(line.instructions.covered_lower, 3);
        assert_eq!(line.instructions.covered_upper, 5);
    }

    #[test]
    fn summary_and_percentages() {
        let report = merge_xml(FIRST, SECOND);

        assert_eq!(report.summary.lines_total, 4);
        assert_eq!(report.summary.lines_covered_first, 2);
        assert_eq!(report.summary.lines_covered_second, 3);
        assert_eq!(report.summary.lines_covered_merged, 3);
        assert_eq!(report.summary.lines_gained_over_first, 1);
        assert!((report.percent_covered() - 75.0).abs() < 1e-9);
        assert!((report.percent_covered_first() - 50.0).abs() < 1e-9);
        assert!((report.percent_covered_second() - 75.0).abs() < 1e-9);
        assert!(!report.is_fully_covered());

        // An empty merge has nothing to report and no division by zero.
        let empty = merge(&CoverageSession::default(), &CoverageSession::default());
        assert_eq!(empty.summary.lines_total, 0);
        assert_eq!(empty.percent_covered(), 0.0);
        assert!(!empty.is_fully_covered());
        assert!(empty.uncovered().is_empty());
        assert_eq!(percent(2, 4), 50.0);
        assert_eq!(percent(0, 0), 0.0);

        // Covered in one session each: the merge is complete.
        let upstairs = r#"<report><package name="p"><sourcefile name="S.kt"><line nr="1" ci="1"/></sourcefile></package></report>"#;
        let downstairs = r#"<report><package name="p"><sourcefile name="S.kt"><line nr="1" mi="1"/></sourcefile></package></report>"#;
        let combined = merge_xml(upstairs, downstairs);
        assert!(combined.is_fully_covered());
    }

    #[test]
    fn verify_covered_reports_missing_and_uncovered() {
        let report = merge_xml(FIRST, SECOND);
        let path = "com/example/notes/NoteValidator.kt";

        // 12 is covered by both, 15 only by the second: the merge still covers it.
        assert!(report.verify_covered(&[(path, 12), (path, 15)]).is_empty());

        let failures = report.verify_covered(&[
            (path, 12),
            (path, 99),
            ("com/example/Missing.kt", 1),
            (path, 21),
        ]);
        assert_eq!(failures.len(), 3);
        assert_eq!(failures[0].reason, VerifyReason::MissingLine);
        assert_eq!(failures[0].line, 99);
        assert_eq!(failures[1].reason, VerifyReason::MissingFile);
        assert_eq!(failures[1].path, "com/example/Missing.kt");
        assert_eq!(failures[2].reason, VerifyReason::NotCovered);
        assert_eq!(failures[2].line, 21);
        assert_eq!(failures[2].reason.label(), "line not covered");
    }

    #[test]
    fn uncovered_lists_every_unexecuted_line() {
        let report = merge_xml(FIRST, SECOND);

        assert_eq!(
            report.uncovered(),
            vec![("com/example/notes/NoteValidator.kt".to_string(), 21)]
        );
    }
}
