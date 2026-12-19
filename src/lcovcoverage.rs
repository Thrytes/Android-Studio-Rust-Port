//! LCOV tracefile coverage import, merge, verification and export.
//!
//! Coverage in an Android project comes from more than JaCoCo: native code is
//! measured with `llvm-cov`/`gcov`, and many JVM and scripting tools emit the
//! LCOV interchange format. The coverage area asks the IDE to load real
//! execution data and mark covered and missed lines; the JaCoCo readers cover
//! the Android half, and this module covers LCOV so native and mixed-language
//! results reach the same view.
//!
//! # Tracefile format
//!
//! An LCOV tracefile is line-oriented UTF-8 text. One *record* describes one
//! source file:
//!
//! ```text
//! TN:<test name>
//! SF:<source path>
//! FN:<line>,<function name>
//! FNDA:<execution count>,<function name>
//! FNF:<functions found>
//! FNH:<functions hit>
//! BRDA:<line>,<block>,<branch>,<taken>
//! BRF:<branches found>
//! BRH:<branches hit>
//! DA:<line>,<execution count>[,<checksum>]
//! LF:<lines found>
//! LH:<lines hit>
//! end_of_record
//! ```
//!
//! - **TN** names the test or run the following records belong to, until it is
//!   changed. `TN:` with nothing after it means "no name".
//! - **SF** opens a record for one source path. The path is everything after
//!   the first colon, so a Windows path keeps its drive letter (`SF:C:\a\B.kt`).
//! - **FN** declares a function and the line it starts on; **FNDA** gives its
//!   execution count. They are joined by function name and may appear in
//!   either order. A name that only appears in `FNDA` keeps line `0`.
//! - **BRDA** is one outcome of a decision: `block` is the decision on that
//!   `line` and `branch` numbers its outcomes. A `taken` value of `-` means the
//!   block never executed, so the outcome was never reached; a number is how
//!   often it was taken.
//! - **DA** is one source line and its execution count. The optional checksum
//!   is an MD5 of the source line. Two records of the same file with different
//!   checksums were measured against different source revisions, so merging
//!   keeps every distinct checksum instead of silently picking one.
//! - **LF/LH/FNF/FNH/BRF/BRH** are counters declared by the producer.
//!   [`verify`] recomputes them from the entries.
//! - **end_of_record** closes the record. A file may be reported more than once
//!   (once per test, once per shard); [`merge`] combines the records of one
//!   source by summing counts.
//! - Unknown directives are ignored, so a newer lcov version cannot break the
//!   reader.
//!
//! Nothing here panics on malformed input: [`parse`] returns the first error
//! with its line number and [`parse_lenient`] keeps everything it understood
//! and reports the rest as warnings.
//!
//! This module is std-only and self-contained so it can be compiled and tested
//! on its own (`rustc --test src/lcovcoverage.rs`).

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

/// One `DA:` entry: a source line and how often it executed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LineData {
    /// 1-based source line number, as written by the producer.
    pub line: u32,
    /// Execution count; `0` means the line was never executed.
    pub hits: u64,
    /// Optional MD5 checksum of the source line.
    pub checksum: Option<String>,
}

/// One function: a `FN:` declaration joined with its `FNDA:` count.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FunctionData {
    /// Function name, exactly as written (may be a mangled symbol).
    pub name: String,
    /// Declaration line; `0` when only `FNDA:` was present.
    pub line: u32,
    /// Execution count.
    pub hits: u64,
}

/// One `BRDA:` entry: outcome `branch` of decision `block` on `line`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BranchData {
    pub line: u32,
    pub block: u32,
    pub branch: u32,
    /// `None` is the `-` the format writes when the block never executed.
    pub taken: Option<u64>,
}

/// Counters declared by the producer for one record.
///
/// Every field is optional because a tracefile may omit any of them. They are
/// what [`verify`] compares against the entries actually present.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct DeclaredCounters {
    pub lines_found: Option<u64>,
    pub lines_hit: Option<u64>,
    pub functions_found: Option<u64>,
    pub functions_hit: Option<u64>,
    pub branches_found: Option<u64>,
    pub branches_hit: Option<u64>,
}

/// One `SF:` record: everything reported for one source file between
/// `SF:` and `end_of_record`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Record {
    /// `TN:` in effect when the record opened, if any.
    pub test_name: Option<String>,
    /// Source path, exactly as written.
    pub source: String,
    /// `VER:` format version, if the producer wrote one.
    pub version: Option<String>,
    /// `DA:` entries in file order (a line may appear more than once).
    pub lines: Vec<LineData>,
    /// Joined `FN:`/`FNDA:` entries.
    pub functions: Vec<FunctionData>,
    /// `BRDA:` entries in file order.
    pub branches: Vec<BranchData>,
    /// Counters declared by the producer.
    pub declared: DeclaredCounters,
}

impl Record {
    fn new(source: String, test_name: Option<String>, version: Option<String>) -> Record {
        Record {
            test_name,
            source,
            version,
            lines: Vec::new(),
            functions: Vec::new(),
            branches: Vec::new(),
            declared: DeclaredCounters::default(),
        }
    }

    fn declare_function(&mut self, line: u32, name: &str) {
        if let Some(function) = self
            .functions
            .iter_mut()
            .find(|function| function.name == name)
        {
            if function.line == 0 {
                function.line = line;
            }
        } else {
            self.functions.push(FunctionData {
                name: name.to_string(),
                line,
                hits: 0,
            });
        }
    }

    fn count_function(&mut self, hits: u64, name: &str) {
        if let Some(function) = self
            .functions
            .iter_mut()
            .find(|function| function.name == name)
        {
            function.hits = function.hits.saturating_add(hits);
        } else {
            self.functions.push(FunctionData {
                name: name.to_string(),
                line: 0,
                hits,
            });
        }
    }

    /// Line, branch and function totals computed from this record's entries.
    ///
    /// Repeated `DA:` entries for one line count once, matching the LCOV
    /// definition of "lines found".
    pub fn summary(&self) -> Summary {
        let (lines_found, lines_hit) = distinct_line_hits(&self.lines);
        Summary {
            lines_found,
            lines_hit,
            branches_found: self.branches.len(),
            branches_hit: self.branches.iter().filter(|branch| branch.is_hit()).count(),
            functions_found: self.functions.len(),
            functions_hit: self
                .functions
                .iter()
                .filter(|function| function.hits > 0)
                .count(),
        }
    }
}

impl BranchData {
    /// Whether the outcome was taken at least once.
    pub fn is_hit(&self) -> bool {
        matches!(self.taken, Some(count) if count > 0)
    }
}

/// A parsed tracefile: the records in file order.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Tracefile {
    pub records: Vec<Record>,
}

impl Tracefile {
    pub fn new() -> Tracefile {
        Tracefile::default()
    }

    pub fn len(&self) -> usize {
        self.records.len()
    }

    pub fn is_empty(&self) -> bool {
        self.records.is_empty()
    }

    /// Distinct non-empty source paths in first-appearance order.
    pub fn sources(&self) -> Vec<&str> {
        let mut seen = BTreeSet::new();
        let mut sources = Vec::new();
        for record in &self.records {
            if record.source.is_empty() {
                continue;
            }
            if seen.insert(record.source.as_str()) {
                sources.push(record.source.as_str());
            }
        }
        sources
    }

    /// Distinct test names in first-appearance order.
    pub fn test_names(&self) -> Vec<&str> {
        let mut seen = BTreeSet::new();
        let mut names = Vec::new();
        for record in &self.records {
            if let Some(name) = &record.test_name {
                if seen.insert(name.as_str()) {
                    names.push(name.as_str());
                }
            }
        }
        names
    }
}

/// What went wrong while reading a tracefile.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ErrorKind {
    /// A data line appeared before any `SF:` record.
    MissingSource,
    /// A record was still open at `end_of_record` time or at end of input.
    UnclosedRecord,
    /// `end_of_record` without an open record.
    OrphanEnd,
    /// `SF:` with no path.
    EmptySource,
    /// A known directive whose payload does not fit its shape.
    MalformedEntry,
    /// A numeric field that is not a non-negative integer.
    BadNumber,
}

impl ErrorKind {
    /// One-line description of the problem.
    pub fn message(self) -> &'static str {
        match self {
            ErrorKind::MissingSource => "coverage data appears before any SF: record",
            ErrorKind::UnclosedRecord => "record is still open (missing end_of_record)",
            ErrorKind::OrphanEnd => "end_of_record without an open SF: record",
            ErrorKind::EmptySource => "SF: record has no source path",
            ErrorKind::MalformedEntry => "malformed LCOV entry",
            ErrorKind::BadNumber => "expected a non-negative integer",
        }
    }
}

/// The first problem found by [`parse`], with its 1-based line number.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParseError {
    pub kind: ErrorKind,
    pub line: usize,
    /// The offending line, trimmed of its line ending.
    pub input: String,
}

impl ParseError {
    fn new(kind: ErrorKind, line: usize, input: &str) -> ParseError {
        ParseError {
            kind,
            line,
            input: input.to_string(),
        }
    }
}

impl fmt::Display for ParseError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            formatter,
            "line {}: {} ({})",
            self.line,
            self.kind.message(),
            self.input
        )
    }
}

impl std::error::Error for ParseError {}

/// A problem [`parse_lenient`] recovered from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Warning {
    /// 1-based line number the warning refers to.
    pub line: usize,
    pub message: String,
}

impl fmt::Display for Warning {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "line {}: {}", self.line, self.message)
    }
}

/// Result of a lenient parse: what was understood plus what was skipped.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedTrace {
    pub trace: Tracefile,
    pub warnings: Vec<Warning>,
}

/// Parse a tracefile strictly: the first malformed entry is an error.
///
/// Unknown directives are ignored (the format is extensible). Empty input is
/// a valid, empty tracefile.
pub fn parse(text: &str) -> Result<Tracefile, ParseError> {
    Parser::new(true).run(text).map(|parsed| parsed.trace)
}

/// Parse a tracefile leniently: keep what was understood and report the rest.
///
/// A truncated file still yields the record it was writing, a bad entry is
/// skipped instead of losing the whole file, and data before the first `SF:`
/// is dropped with a warning.
pub fn parse_lenient(text: &str) -> ParsedTrace {
    match Parser::new(false).run(text) {
        Ok(parsed) => parsed,
        // Lenient mode never returns an error; keep this total anyway.
        Err(error) => ParsedTrace {
            trace: Tracefile::new(),
            warnings: vec![Warning {
                line: error.line,
                message: error.to_string(),
            }],
        },
    }
}

fn parse_u32(text: &str) -> Option<u32> {
    text.trim().parse().ok()
}

fn parse_u64(text: &str) -> Option<u64> {
    text.trim().parse().ok()
}

fn parse_da(value: &str) -> Option<LineData> {
    let mut parts = value.splitn(3, ',');
    let line = parse_u32(parts.next()?)?;
    let hits = parse_u64(parts.next()?)?;
    let checksum = parts
        .next()
        .map(str::trim)
        .filter(|checksum| !checksum.is_empty())
        .map(str::to_string);
    Some(LineData {
        line,
        hits,
        checksum,
    })
}

fn parse_fn(value: &str) -> Option<(u32, &str)> {
    let (line, name) = value.split_once(',')?;
    let line = parse_u32(line)?;
    let name = name.trim();
    if name.is_empty() {
        None
    } else {
        Some((line, name))
    }
}

fn parse_fnda(value: &str) -> Option<(u64, &str)> {
    let (count, name) = value.split_once(',')?;
    let count = parse_u64(count)?;
    let name = name.trim();
    if name.is_empty() {
        None
    } else {
        Some((count, name))
    }
}

fn parse_brda(value: &str) -> Option<BranchData> {
    let parts: Vec<&str> = value.split(',').collect();
    if parts.len() < 4 {
        return None;
    }
    let line = parse_u32(parts[0])?;
    let block = parse_u32(parts[1])?;
    let branch = parse_u32(parts[2])?;
    let taken_text = parts[3].trim();
    let taken = if taken_text == "-" {
        None
    } else {
        Some(parse_u64(taken_text)?)
    };
    Some(BranchData {
        line,
        block,
        branch,
        taken,
    })
}

/// Distinct line count and how many of those lines were hit.
fn distinct_line_hits(lines: &[LineData]) -> (usize, usize) {
    let mut hit_by_line: BTreeMap<u32, bool> = BTreeMap::new();
    for line in lines {
        let hit = hit_by_line.entry(line.line).or_insert(false);
        *hit = *hit || line.hits > 0;
    }
    (
        hit_by_line.len(),
        hit_by_line.values().filter(|hit| **hit).count(),
    )
}

struct Parser {
    strict: bool,
    line: usize,
    records: Vec<Record>,
    warnings: Vec<Warning>,
    current: Option<Record>,
    pending_test: Option<String>,
    pending_version: Option<String>,
}

impl Parser {
    fn new(strict: bool) -> Parser {
        Parser {
            strict,
            line: 0,
            records: Vec::new(),
            warnings: Vec::new(),
            current: None,
            pending_test: None,
            pending_version: None,
        }
    }

    fn warn(&mut self, message: impl Into<String>) {
        self.warnings.push(Warning {
            line: self.line,
            message: message.into(),
        });
    }

    /// Record a problem: an error in strict mode, a warning otherwise.
    fn problem(&mut self, kind: ErrorKind, input: &str) -> Result<(), ParseError> {
        if self.strict {
            Err(ParseError::new(kind, self.line, input))
        } else {
            self.warn(format!("{}: {}", kind.message(), input));
            Ok(())
        }
    }

    fn run(mut self, text: &str) -> Result<ParsedTrace, ParseError> {
        for (index, raw) in text.lines().enumerate() {
            self.line = index + 1;
            let line = raw.trim_end();
            if line.is_empty() {
                continue;
            }
            if line == "end_of_record" {
                if let Some(record) = self.current.take() {
                    self.records.push(record);
                } else {
                    self.problem(ErrorKind::OrphanEnd, line)?;
                }
                continue;
            }
            let Some((directive, value)) = line.split_once(':') else {
                self.problem(ErrorKind::MalformedEntry, line)?;
                continue;
            };
            self.directive(directive, value, line)?;
        }

        if let Some(record) = self.current.take() {
            if self.strict {
                return Err(ParseError::new(
                    ErrorKind::UnclosedRecord,
                    self.line,
                    &record.source,
                ));
            }
            self.warnings.push(Warning {
                line: self.line,
                message: format!(
                    "record {:?} was not terminated by end_of_record",
                    record.source
                ),
            });
            self.records.push(record);
        }

        Ok(ParsedTrace {
            trace: Tracefile {
                records: self.records,
            },
            warnings: self.warnings,
        })
    }

    fn directive(
        &mut self,
        directive: &str,
        value: &str,
        input: &str,
    ) -> Result<(), ParseError> {
        match directive {
            "TN" => {
                let name = value.trim();
                self.pending_test = if name.is_empty() {
                    None
                } else {
                    Some(name.to_string())
                };
            }
            "SF" => {
                if let Some(open) = self.current.take() {
                    if self.strict {
                        return Err(ParseError::new(
                            ErrorKind::UnclosedRecord,
                            self.line,
                            input,
                        ));
                    }
                    self.warnings.push(Warning {
                        line: self.line,
                        message: format!(
                            "record {:?} was not terminated; starting a new one",
                            open.source
                        ),
                    });
                    self.records.push(open);
                }
                if value.is_empty() {
                    self.problem(ErrorKind::EmptySource, input)?;
                    return Ok(());
                }
                self.current = Some(Record::new(
                    value.to_string(),
                    self.pending_test.clone(),
                    self.pending_version.clone(),
                ));
            }
            "VER" => {
                if let Some(record) = self.current.as_mut() {
                    record.version = Some(value.to_string());
                } else {
                    self.pending_version = Some(value.to_string());
                }
            }
            "FN" => {
                if self.current.is_none() {
                    self.problem(ErrorKind::MissingSource, input)?;
                    return Ok(());
                }
                match parse_fn(value) {
                    Some((line, name)) => {
                        if let Some(record) = self.current.as_mut() {
                            record.declare_function(line, name);
                        }
                    }
                    None => self.problem(ErrorKind::MalformedEntry, input)?,
                }
            }
            "FNDA" => {
                if self.current.is_none() {
                    self.problem(ErrorKind::MissingSource, input)?;
                    return Ok(());
                }
                match parse_fnda(value) {
                    Some((count, name)) => {
                        if let Some(record) = self.current.as_mut() {
                            record.count_function(count, name);
                        }
                    }
                    None => self.problem(ErrorKind::MalformedEntry, input)?,
                }
            }
            "DA" => {
                if self.current.is_none() {
                    self.problem(ErrorKind::MissingSource, input)?;
                    return Ok(());
                }
                match parse_da(value) {
                    Some(line) => {
                        if let Some(record) = self.current.as_mut() {
                            record.lines.push(line);
                        }
                    }
                    None => self.problem(ErrorKind::MalformedEntry, input)?,
                }
            }
            "BRDA" => {
                if self.current.is_none() {
                    self.problem(ErrorKind::MissingSource, input)?;
                    return Ok(());
                }
                match parse_brda(value) {
                    Some(branch) => {
                        if let Some(record) = self.current.as_mut() {
                            record.branches.push(branch);
                        }
                    }
                    None => self.problem(ErrorKind::MalformedEntry, input)?,
                }
            }
            "LF" | "LH" | "FNF" | "FNH" | "BRF" | "BRH" => {
                if self.current.is_none() {
                    self.problem(ErrorKind::MissingSource, input)?;
                    return Ok(());
                }
                let Some(number) = parse_u64(value) else {
                    self.problem(ErrorKind::BadNumber, input)?;
                    return Ok(());
                };
                if let Some(record) = self.current.as_mut() {
                    let counters = &mut record.declared;
                    match directive {
                        "LF" => counters.lines_found = Some(number),
                        "LH" => counters.lines_hit = Some(number),
                        "FNF" => counters.functions_found = Some(number),
                        "FNH" => counters.functions_hit = Some(number),
                        "BRF" => counters.branches_found = Some(number),
                        _ => counters.branches_hit = Some(number),
                    }
                }
            }
            _ => self.warn(format!("unknown directive {:?} ignored", directive)),
        }
        Ok(())
    }
}

/// Counting totals for a set of coverage entries.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Summary {
    pub lines_found: usize,
    pub lines_hit: usize,
    pub branches_found: usize,
    pub branches_hit: usize,
    pub functions_found: usize,
    pub functions_hit: usize,
}

impl Summary {
    /// Hit lines as a percentage of found lines (`0.0` when nothing was found).
    pub fn line_percent(&self) -> f64 {
        percent(self.lines_hit, self.lines_found)
    }

    /// Hit branches as a percentage of found branches.
    pub fn branch_percent(&self) -> f64 {
        percent(self.branches_hit, self.branches_found)
    }

    /// Hit functions as a percentage of found functions.
    pub fn function_percent(&self) -> f64 {
        percent(self.functions_hit, self.functions_found)
    }
}

fn percent(hit: usize, found: usize) -> f64 {
    if found == 0 {
        0.0
    } else {
        hit as f64 * 100.0 / found as f64
    }
}

/// Sum the summaries of every file.
pub fn total_summary(files: &[FileCoverage]) -> Summary {
    let mut total = Summary::default();
    for file in files {
        let summary = file.summary();
        total.lines_found += summary.lines_found;
        total.lines_hit += summary.lines_hit;
        total.branches_found += summary.branches_found;
        total.branches_hit += summary.branches_hit;
        total.functions_found += summary.functions_found;
        total.functions_hit += summary.functions_hit;
    }
    total
}

/// One-line summary, e.g.
/// `lines 8/10 (80.0%), branches 3/4 (75.0%), functions 2/2 (100.0%)`.
pub fn format_summary(summary: &Summary) -> String {
    format!(
        "lines {}/{} ({:.1}%), branches {}/{} ({:.1}%), functions {}/{} ({:.1}%)",
        summary.lines_hit,
        summary.lines_found,
        summary.line_percent(),
        summary.branches_hit,
        summary.branches_found,
        summary.branch_percent(),
        summary.functions_hit,
        summary.functions_found,
        summary.function_percent(),
    )
}

/// One line of a merged file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MergedLine {
    pub line: u32,
    /// Sum of every record's execution count, saturating at `u64::MAX`.
    pub hits: u64,
    /// Distinct checksums seen, in first-seen order.
    pub checksums: Vec<String>,
}

impl MergedLine {
    /// The checksum when every record agreed on exactly one.
    pub fn checksum(&self) -> Option<&str> {
        if self.checksums.len() == 1 {
            Some(&self.checksums[0])
        } else {
            None
        }
    }

    /// True when records were measured against different source revisions.
    pub fn has_checksum_conflict(&self) -> bool {
        self.checksums.len() > 1
    }
}

/// One function of a merged file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MergedFunction {
    pub name: String,
    /// Declaration line, `0` when unknown.
    pub line: u32,
    pub hits: u64,
}

/// One branch outcome of a merged file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MergedBranch {
    pub line: u32,
    pub block: u32,
    pub branch: u32,
    /// Merged taken count; `None` when no record ever executed the block.
    pub taken: Option<u64>,
}

impl MergedBranch {
    /// Whether the outcome was taken at least once.
    pub fn is_hit(&self) -> bool {
        matches!(self.taken, Some(count) if count > 0)
    }

    /// Whether the block never executed, so the outcome is unknown.
    pub fn is_never_executed(&self) -> bool {
        self.taken.is_none()
    }
}

/// Every record of one source file merged into a single view.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileCoverage {
    pub source: String,
    /// Test names whose records contributed, in first-appearance order.
    pub test_names: Vec<String>,
    /// Lines sorted by line number.
    pub lines: Vec<MergedLine>,
    /// Functions sorted by declaration line, then name.
    pub functions: Vec<MergedFunction>,
    /// Branches sorted by line, block and branch.
    pub branches: Vec<MergedBranch>,
}

impl FileCoverage {
    /// Merged execution count of one line.
    pub fn line_hits(&self, line: u32) -> Option<u64> {
        self.lines
            .iter()
            .find(|entry| entry.line == line)
            .map(|entry| entry.hits)
    }

    /// Lines executed at least once, ascending.
    pub fn covered_lines(&self) -> Vec<u32> {
        self.lines
            .iter()
            .filter(|entry| entry.hits > 0)
            .map(|entry| entry.line)
            .collect()
    }

    /// Lines that were found but never executed, ascending.
    pub fn uncovered_lines(&self) -> Vec<u32> {
        self.lines
            .iter()
            .filter(|entry| entry.hits == 0)
            .map(|entry| entry.line)
            .collect()
    }

    /// Hit lines as a percentage of found lines.
    pub fn line_percent(&self) -> f64 {
        self.summary().line_percent()
    }

    /// Hit branches as a percentage of found branches.
    pub fn branch_percent(&self) -> f64 {
        self.summary().branch_percent()
    }

    /// All branch outcomes recorded on one line.
    pub fn branches_on_line(&self, line: u32) -> Vec<&MergedBranch> {
        self.branches
            .iter()
            .filter(|branch| branch.line == line)
            .collect()
    }

    /// Branch outcomes that were never taken: never executed, or taken zero
    /// times.
    pub fn untaken_branches(&self) -> Vec<&MergedBranch> {
        self.branches
            .iter()
            .filter(|branch| !branch.is_hit())
            .collect()
    }

    /// Whether any line has conflicting source checksums.
    pub fn has_checksum_conflict(&self) -> bool {
        self.lines
            .iter()
            .any(|line| line.has_checksum_conflict())
    }

    /// Line, branch and function totals of this file.
    pub fn summary(&self) -> Summary {
        Summary {
            lines_found: self.lines.len(),
            lines_hit: self.lines.iter().filter(|line| line.hits > 0).count(),
            branches_found: self.branches.len(),
            branches_hit: self.branches.iter().filter(|branch| branch.is_hit()).count(),
            functions_found: self.functions.len(),
            functions_hit: self
                .functions
                .iter()
                .filter(|function| function.hits > 0)
                .count(),
        }
    }
}

#[derive(Default)]
struct LineAccumulator {
    hits: u64,
    checksums: Vec<String>,
}

struct FileAccumulator {
    source: String,
    test_names: Vec<String>,
    lines: BTreeMap<u32, LineAccumulator>,
    functions: BTreeMap<String, (u32, u64)>,
    branches: BTreeMap<(u32, u32, u32), Option<u64>>,
}

impl FileAccumulator {
    fn new(source: &str) -> FileAccumulator {
        FileAccumulator {
            source: source.to_string(),
            test_names: Vec::new(),
            lines: BTreeMap::new(),
            functions: BTreeMap::new(),
            branches: BTreeMap::new(),
        }
    }

    fn add(&mut self, record: &Record) {
        if let Some(name) = &record.test_name {
            if !self.test_names.contains(name) {
                self.test_names.push(name.clone());
            }
        }
        for line in &record.lines {
            let entry = self.lines.entry(line.line).or_default();
            entry.hits = entry.hits.saturating_add(line.hits);
            if let Some(checksum) = &line.checksum {
                if !entry.checksums.contains(checksum) {
                    entry.checksums.push(checksum.clone());
                }
            }
        }
        for function in &record.functions {
            let entry = self
                .functions
                .entry(function.name.clone())
                .or_insert((function.line, 0));
            if entry.0 == 0 {
                entry.0 = function.line;
            }
            entry.1 = entry.1.saturating_add(function.hits);
        }
        for branch in &record.branches {
            let entry = self
                .branches
                .entry((branch.line, branch.block, branch.branch))
                .or_insert(None);
            *entry = add_taken(*entry, branch.taken);
        }
    }

    fn finish(self) -> FileCoverage {
        FileCoverage {
            source: self.source,
            test_names: self.test_names,
            lines: self
                .lines
                .into_iter()
                .map(|(line, accumulator)| MergedLine {
                    line,
                    hits: accumulator.hits,
                    checksums: accumulator.checksums,
                })
                .collect(),
            functions: self
                .functions
                .into_iter()
                .map(|(name, (line, hits))| MergedFunction { name, line, hits })
                .collect(),
            branches: self
                .branches
                .into_iter()
                .map(|((line, block, branch), taken)| MergedBranch {
                    line,
                    block,
                    branch,
                    taken,
                })
                .collect(),
        }
    }
}

/// Combine taken counts: an unexecuted block (`None`) contributes nothing, so
/// the other side's count survives; two counts are summed.
fn add_taken(left: Option<u64>, right: Option<u64>) -> Option<u64> {
    match (left, right) {
        (None, None) => None,
        (Some(count), None) | (None, Some(count)) => Some(count),
        (Some(left), Some(right)) => Some(left.saturating_add(right)),
    }
}

/// Merge every record by source path.
///
/// Files keep first-appearance order. Line counts, function counts and branch
/// taken counts are summed with saturation; distinct checksums are kept so a
/// source-revision conflict stays visible. Records without a source are
/// skipped.
pub fn merge(records: &[Record]) -> Vec<FileCoverage> {
    let mut order: Vec<String> = Vec::new();
    let mut accumulators: BTreeMap<String, FileAccumulator> = BTreeMap::new();

    for record in records {
        if record.source.is_empty() {
            continue;
        }
        if !accumulators.contains_key(&record.source) {
            order.push(record.source.clone());
        }
        let accumulator = accumulators
            .entry(record.source.clone())
            .or_insert_with(|| FileAccumulator::new(&record.source));
        accumulator.add(record);
    }

    order
        .into_iter()
        .filter_map(|source| accumulators.remove(&source).map(FileAccumulator::finish))
        .collect()
}

/// Parse several tracefiles leniently and merge them into one coverage view.
pub fn merge_texts(texts: &[&str]) -> Vec<FileCoverage> {
    let records: Vec<Record> = texts
        .iter()
        .flat_map(|text| parse_lenient(text).trace.records)
        .collect();
    merge(&records)
}

/// A declared counter that disagrees with the entries in its record.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CounterMismatch {
    pub source: String,
    pub counter: Counter,
    /// Value the producer declared (`LF:` and friends).
    pub declared: u64,
    /// Value recomputed from the entries.
    pub actual: u64,
}

impl fmt::Display for CounterMismatch {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            formatter,
            "{} {}: declared {}, actual {}",
            self.source,
            self.counter.label(),
            self.declared,
            self.actual
        )
    }
}

/// The declared counters `verify` checks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Counter {
    LinesFound,
    LinesHit,
    FunctionsFound,
    FunctionsHit,
    BranchesFound,
    BranchesHit,
}

impl Counter {
    /// The LCOV directive that declares this counter.
    pub fn label(self) -> &'static str {
        match self {
            Counter::LinesFound => "LF",
            Counter::LinesHit => "LH",
            Counter::FunctionsFound => "FNF",
            Counter::FunctionsHit => "FNH",
            Counter::BranchesFound => "BRF",
            Counter::BranchesHit => "BRH",
        }
    }
}

/// Check every declared counter against the entries it claims to summarize.
///
/// Only counters the producer actually wrote are checked. A tracefile that was
/// truncated or edited by hand usually fails here, which is exactly the point:
/// a wrong `LF:` makes a coverage percentage lie.
pub fn verify(records: &[Record]) -> Vec<CounterMismatch> {
    let mut mismatches = Vec::new();
    for record in records {
        let (lines_found, lines_hit) = distinct_line_hits(&record.lines);
        let functions_found = record.functions.len();
        let functions_hit = record
            .functions
            .iter()
            .filter(|function| function.hits > 0)
            .count();
        let branches_found = record.branches.len();
        let branches_hit = record
            .branches
            .iter()
            .filter(|branch| branch.is_hit())
            .count();
        let declared = record.declared;
        let checks = [
            (Counter::LinesFound, declared.lines_found, lines_found),
            (Counter::LinesHit, declared.lines_hit, lines_hit),
            (
                Counter::FunctionsFound,
                declared.functions_found,
                functions_found,
            ),
            (
                Counter::FunctionsHit,
                declared.functions_hit,
                functions_hit,
            ),
            (
                Counter::BranchesFound,
                declared.branches_found,
                branches_found,
            ),
            (Counter::BranchesHit, declared.branches_hit, branches_hit),
        ];
        for (counter, declared_value, actual) in checks {
            if let Some(declared_value) = declared_value {
                if declared_value != actual as u64 {
                    mismatches.push(CounterMismatch {
                        source: record.source.clone(),
                        counter,
                        declared: declared_value,
                        actual: actual as u64,
                    });
                }
            }
        }
    }
    mismatches
}

/// Write merged files back as a tracefile.
///
/// Each file becomes one record with freshly computed `LF/LH`, `FNF/FNH` and
/// `BRF/BRH` counters, so the output passes [`verify`]. Only the first test
/// name is written, and a line with conflicting checksums is written without
/// one, because the format has room for a single value.
pub fn to_lcov(files: &[FileCoverage]) -> String {
    let mut output = String::new();
    for file in files {
        output.push_str("TN:");
        if let Some(name) = file.test_names.first() {
            output.push_str(name);
        }
        output.push('\n');
        output.push_str("SF:");
        output.push_str(&file.source);
        output.push('\n');
        for function in &file.functions {
            if function.line > 0 {
                output.push_str(&format!("FN:{},{}\n", function.line, function.name));
            }
        }
        for function in &file.functions {
            output.push_str(&format!("FNDA:{},{}\n", function.hits, function.name));
        }
        output.push_str(&format!("FNF:{}\n", file.functions.len()));
        output.push_str(&format!(
            "FNH:{}\n",
            file.functions.iter().filter(|f| f.hits > 0).count()
        ));
        for branch in &file.branches {
            let taken = match branch.taken {
                Some(count) => count.to_string(),
                None => "-".to_string(),
            };
            output.push_str(&format!(
                "BRDA:{},{},{},{}\n",
                branch.line, branch.block, branch.branch, taken
            ));
        }
        output.push_str(&format!("BRF:{}\n", file.branches.len()));
        output.push_str(&format!(
            "BRH:{}\n",
            file.branches.iter().filter(|branch| branch.is_hit()).count()
        ));
        for line in &file.lines {
            match line.checksum() {
                Some(checksum) => {
                    output.push_str(&format!("DA:{},{},{}\n", line.line, line.hits, checksum))
                }
                None => output.push_str(&format!("DA:{},{}\n", line.line, line.hits)),
            }
        }
        output.push_str(&format!("LF:{}\n", file.lines.len()));
        output.push_str(&format!(
            "LH:{}\n",
            file.lines.iter().filter(|line| line.hits > 0).count()
        ));
        output.push_str("end_of_record\n");
    }
    output
}

#[cfg(test)]
mod tests {
    use super::*;

    const NATIVE: &str = "\
TN:
SF:/work/app/src/main/cpp/native-lib.cpp
FN:12,Java_com_example_MainActivity_stringFromJNI
FNDA:3,Java_com_example_MainActivity_stringFromJNI
FNF:1
FNH:1
DA:12,3
DA:13,3
DA:14,0
LF:3
LH:2
end_of_record
";

    const TWO_SESSIONS: &str = "\
TN:testOne
SF:app/src/main/java/com/example/Foo.kt
FN:10,foo
FNDA:1,foo
DA:10,1
DA:11,0
BRDA:10,0,0,1
BRDA:10,0,1,-
BRF:2
BRH:1
end_of_record
TN:testTwo
SF:app/src/main/java/com/example/Foo.kt
FN:10,foo
FNDA:2,foo
DA:10,2
DA:11,1
BRDA:10,0,0,0
BRDA:10,0,1,1
end_of_record
";

    const MIXED: &str = "\
TN:unitTest
SF:/work/app/src/main/java/com/example/Math.kt
FN:4,add
FNDA:5,add
BRDA:5,0,0,4
BRDA:5,0,1,1
DA:4,5
DA:5,5
DA:6,0
end_of_record
";

    fn first_record(text: &str) -> Record {
        let mut trace = parse(text).expect("valid tracefile");
        assert!(!trace.records.is_empty());
        trace.records.remove(0)
    }

    #[test]
    fn parses_a_native_record() {
        let trace = parse(NATIVE).expect("valid");
        assert_eq!(trace.len(), 1);
        let record = &trace.records[0];
        assert_eq!(record.source, "/work/app/src/main/cpp/native-lib.cpp");
        assert_eq!(record.test_name, None);
        assert_eq!(record.lines.len(), 3);
        assert_eq!(
            record.lines[1],
            LineData {
                line: 13,
                hits: 3,
                checksum: None
            }
        );
        assert_eq!(
            record.functions,
            vec![FunctionData {
                name: "Java_com_example_MainActivity_stringFromJNI".to_string(),
                line: 12,
                hits: 3
            }]
        );
        assert_eq!(record.declared.lines_found, Some(3));
        assert_eq!(record.declared.lines_hit, Some(2));
        assert_eq!(record.declared.functions_found, Some(1));
        assert_eq!(record.declared.functions_hit, Some(1));
        assert_eq!(record.summary().lines_found, 3);
        assert_eq!(record.summary().lines_hit, 2);
    }

    #[test]
    fn windows_path_keeps_its_drive_letter() {
        let record =
            first_record("SF:C:\\dev\\app\\src\\main\\cpp\\native-lib.cpp\nDA:1,1\nend_of_record\n");
        assert_eq!(record.source, "C:\\dev\\app\\src\\main\\cpp\\native-lib.cpp");
    }

    #[test]
    fn crlf_and_blank_lines_are_accepted() {
        let record = first_record("TN:\r\n\r\nSF:app/Foo.kt\r\nDA:3,2\r\nend_of_record\r\n");
        assert_eq!(record.source, "app/Foo.kt");
        assert_eq!(
            record.lines,
            vec![LineData {
                line: 3,
                hits: 2,
                checksum: None
            }]
        );
        assert_eq!(record.test_name, None);
    }

    #[test]
    fn source_path_may_contain_spaces() {
        let record = first_record("SF:/work/My Project/src/My File.kt\nDA:1,1\nend_of_record\n");
        assert_eq!(record.source, "/work/My Project/src/My File.kt");
    }

    #[test]
    fn da_checksum_is_kept() {
        let record =
            first_record("SF:a.kt\nDA:5,2,9e107d9d372bb6826bd81d3542a419d6\nend_of_record\n");
        assert_eq!(
            record.lines[0].checksum.as_deref(),
            Some("9e107d9d372bb6826bd81d3542a419d6")
        );
    }

    #[test]
    fn fnda_before_fn_is_joined() {
        let record = first_record("SF:a.c\nFNDA:4,foo\nFN:7,foo\nend_of_record\n");
        assert_eq!(
            record.functions,
            vec![FunctionData {
                name: "foo".to_string(),
                line: 7,
                hits: 4
            }]
        );
    }

    #[test]
    fn fnda_without_fn_has_unknown_line() {
        let record = first_record("SF:a.c\nFNDA:2,bar\nend_of_record\n");
        assert_eq!(
            record.functions,
            vec![FunctionData {
                name: "bar".to_string(),
                line: 0,
                hits: 2
            }]
        );
    }

    #[test]
    fn test_name_carries_to_following_records() {
        let trace = parse("TN:suite\nSF:a.kt\nend_of_record\nSF:b.kt\nend_of_record\n")
            .expect("valid");
        assert_eq!(trace.records[0].test_name.as_deref(), Some("suite"));
        assert_eq!(trace.records[1].test_name.as_deref(), Some("suite"));
        assert_eq!(trace.test_names(), vec!["suite"]);
    }

    #[test]
    fn duplicate_da_entries_sum_when_merging() {
        let files = merge(
            &parse("SF:a.kt\nDA:1,2\nDA:1,3\nend_of_record\n")
                .expect("valid")
                .records,
        );
        assert_eq!(files[0].line_hits(1), Some(5));
        assert_eq!(files[0].lines.len(), 1);
    }

    #[test]
    fn merge_combines_sessions_of_one_file() {
        let files = merge(&parse(TWO_SESSIONS).expect("valid").records);
        assert_eq!(files.len(), 1);
        assert_eq!(files[0].source, "app/src/main/java/com/example/Foo.kt");
        assert_eq!(files[0].test_names, vec!["testOne", "testTwo"]);
        assert_eq!(files[0].line_hits(10), Some(3));
        assert_eq!(files[0].line_hits(11), Some(1));
        assert_eq!(files[0].functions.len(), 1);
        assert_eq!(files[0].functions[0].hits, 3);
        assert_eq!(files[0].branches[0].taken, Some(1));
        assert_eq!(files[0].branches[1].taken, Some(1));
    }

    #[test]
    fn branch_merge_combines_outcomes() {
        let records = parse(
            "SF:a.kt\nBRDA:1,0,0,-\nBRDA:1,0,1,-\nend_of_record\n\
             SF:a.kt\nBRDA:1,0,0,3\nBRDA:1,0,1,-\nend_of_record\n",
        )
        .expect("valid")
        .records;
        let files = merge(&records);
        assert_eq!(files[0].branches[0].taken, Some(3));
        assert_eq!(files[0].branches[1].taken, None);
        assert!(files[0].branches[0].is_hit());
        assert!(files[0].branches[1].is_never_executed());
    }

    #[test]
    fn huge_counts_saturate_instead_of_overflowing() {
        let records = parse(
            "SF:a.kt\nDA:1,18446744073709551615\nend_of_record\n\
             SF:a.kt\nDA:1,18446744073709551615\nend_of_record\n",
        )
        .expect("valid")
        .records;
        let files = merge(&records);
        assert_eq!(files[0].lines[0].hits, u64::MAX);
    }

    #[test]
    fn checksum_conflict_is_surfaced_not_hidden() {
        let records = parse(
            "SF:a.kt\nDA:1,1,aaa\nend_of_record\nSF:a.kt\nDA:1,1,bbb\nend_of_record\n",
        )
        .expect("valid")
        .records;
        let files = merge(&records);
        assert_eq!(files[0].lines[0].checksums, vec!["aaa", "bbb"]);
        assert_eq!(files[0].lines[0].checksum(), None);
        assert!(files[0].lines[0].has_checksum_conflict());
        assert!(files[0].has_checksum_conflict());
    }

    #[test]
    fn verify_reports_counter_mismatches() {
        let record = first_record("SF:a.kt\nDA:1,1\nDA:2,0\nLF:5\nLH:2\nend_of_record\n");
        let mismatches = verify(&[record]);
        assert_eq!(mismatches.len(), 2);
        assert_eq!(mismatches[0].counter, Counter::LinesFound);
        assert_eq!(mismatches[0].declared, 5);
        assert_eq!(mismatches[0].actual, 2);
        assert_eq!(mismatches[1].counter, Counter::LinesHit);
        assert_eq!(mismatches[1].declared, 2);
        assert_eq!(mismatches[1].actual, 1);
        assert!(mismatches[0].to_string().contains("LF: declared 5, actual 2"));
    }

    #[test]
    fn verify_accepts_consistent_counters() {
        let record = first_record("SF:a.kt\nDA:1,1\nDA:2,0\nLF:2\nLH:1\nend_of_record\n");
        assert!(verify(&[record]).is_empty());
    }

    #[test]
    fn summary_counts_merged_file() {
        let files = merge(&parse(TWO_SESSIONS).expect("valid").records);
        let summary = files[0].summary();
        assert_eq!(
            summary,
            Summary {
                lines_found: 2,
                lines_hit: 2,
                branches_found: 2,
                branches_hit: 2,
                functions_found: 1,
                functions_hit: 1,
            }
        );
        assert_eq!(summary.line_percent(), 100.0);
        assert_eq!(summary.branch_percent(), 100.0);
        assert_eq!(summary.function_percent(), 100.0);
    }

    #[test]
    fn empty_summary_has_zero_percent() {
        let summary = Summary::default();
        assert_eq!(summary.line_percent(), 0.0);
        assert_eq!(summary.branch_percent(), 0.0);
        assert_eq!(summary.function_percent(), 0.0);
        assert_eq!(
            format_summary(&summary),
            "lines 0/0 (0.0%), branches 0/0 (0.0%), functions 0/0 (0.0%)"
        );
    }

    #[test]
    fn covered_and_uncovered_lines() {
        let files = merge(
            &parse("SF:a.kt\nDA:10,3\nDA:11,0\nDA:12,1\nend_of_record\n")
                .expect("valid")
                .records,
        );
        assert_eq!(files[0].covered_lines(), vec![10, 12]);
        assert_eq!(files[0].uncovered_lines(), vec![11]);
    }

    #[test]
    fn untaken_branches_and_line_lookup() {
        let files = merge(
            &parse("SF:a.kt\nBRDA:1,0,0,-\nBRDA:1,0,1,0\nBRDA:1,0,2,2\nend_of_record\n")
                .expect("valid")
                .records,
        );
        assert_eq!(files[0].branches_on_line(1).len(), 3);
        let untaken = files[0].untaken_branches();
        assert_eq!(untaken.len(), 2);
        assert!(files[0].branches_on_line(2).is_empty());
    }

    #[test]
    fn total_summary_adds_files() {
        let files = merge(
            &parse(
                "SF:a.kt\nDA:1,1\nBRDA:1,0,0,1\nend_of_record\n\
                 SF:b.kt\nDA:1,0\nBRDA:1,0,0,0\nend_of_record\n",
            )
            .expect("valid")
            .records,
        );
        let total = total_summary(&files);
        assert_eq!(
            total,
            Summary {
                lines_found: 2,
                lines_hit: 1,
                branches_found: 2,
                branches_hit: 1,
                functions_found: 0,
                functions_hit: 0,
            }
        );
        assert_eq!(total.line_percent(), 50.0);
        assert!(format_summary(&total).starts_with("lines 1/2 (50.0%)"));
    }

    #[test]
    fn export_round_trips_through_parse() {
        let files = merge(&parse(MIXED).expect("valid").records);
        let exported = to_lcov(&files);
        let reparsed = parse(&exported).expect("exported tracefile parses");
        assert!(verify(&reparsed.records).is_empty());
        assert_eq!(merge(&reparsed.records), files);
    }

    #[test]
    fn merge_texts_combines_sessions_leniently() {
        let files = merge_texts(&[
            "SF:a.kt\nDA:1,1\nend_of_record\n",
            "SF:a.kt\nDA:1,2\nend_of_record\n",
        ]);
        assert_eq!(files.len(), 1);
        assert_eq!(files[0].lines[0].hits, 3);
    }

    #[test]
    fn sources_are_unique_in_first_appearance_order() {
        let trace = parse(
            "SF:b.kt\nend_of_record\nSF:a.kt\nend_of_record\nSF:b.kt\nend_of_record\n",
        )
        .expect("valid");
        assert_eq!(trace.sources(), vec!["b.kt", "a.kt"]);
        assert_eq!(trace.len(), 3);
        assert!(!trace.is_empty());
    }

    #[test]
    fn empty_input_is_an_empty_tracefile() {
        let trace = parse("").expect("valid");
        assert!(trace.is_empty());
        assert_eq!(trace.len(), 0);
        assert!(merge(&trace.records).is_empty());
        let report = parse_lenient("");
        assert!(report.trace.is_empty());
        assert!(report.warnings.is_empty());
    }

    #[test]
    fn merge_skips_records_without_a_source() {
        let record = Record {
            source: String::new(),
            ..first_record("SF:a.kt\nDA:1,1\nend_of_record\n")
        };
        assert!(merge(&[record]).is_empty());
    }

    #[test]
    fn strict_errors_carry_the_line_number() {
        let error = parse("SF:a.kt\nDA:1,1\nDA:2,oops\nend_of_record\n").expect_err("bad DA");
        assert_eq!(error.kind, ErrorKind::MalformedEntry);
        assert_eq!(error.line, 3);
        assert_eq!(error.input, "DA:2,oops");
        assert!(error.to_string().starts_with("line 3:"));
    }

    #[test]
    fn strict_rejects_data_before_sf() {
        let error = parse("DA:1,1\nend_of_record\n").expect_err("no SF");
        assert_eq!(error.kind, ErrorKind::MissingSource);
        assert_eq!(error.line, 1);
    }

    #[test]
    fn strict_rejects_orphan_end_of_record() {
        let error = parse("end_of_record\n").expect_err("orphan end");
        assert_eq!(error.kind, ErrorKind::OrphanEnd);
    }

    #[test]
    fn strict_rejects_unclosed_record() {
        let error = parse("SF:a.kt\nDA:1,1\n").expect_err("unterminated");
        assert_eq!(error.kind, ErrorKind::UnclosedRecord);
        assert_eq!(error.line, 2);
    }

    #[test]
    fn strict_rejects_empty_source() {
        let error = parse("SF:\nend_of_record\n").expect_err("empty SF");
        assert_eq!(error.kind, ErrorKind::EmptySource);
    }

    #[test]
    fn strict_rejects_bad_counter_number() {
        let error = parse("SF:a.kt\nLF:many\nend_of_record\n").expect_err("bad LF");
        assert_eq!(error.kind, ErrorKind::BadNumber);
        assert_eq!(error.line, 2);
    }

    #[test]
    fn lenient_keeps_partial_record_and_warns() {
        let report = parse_lenient("SF:a.kt\nDA:1,1\nDA:2,oops\n");
        assert_eq!(report.trace.records.len(), 1);
        assert_eq!(report.trace.records[0].lines.len(), 1);
        assert_eq!(report.trace.records[0].lines[0].line, 1);
        assert_eq!(report.warnings.len(), 2);
        assert_eq!(report.warnings[0].line, 3);
        assert_eq!(report.warnings[1].line, 3);
    }

    #[test]
    fn lenient_drops_data_before_sf() {
        let report = parse_lenient("DA:1,1\nSF:a.kt\nDA:2,1\nend_of_record\n");
        assert_eq!(report.warnings.len(), 1);
        assert_eq!(report.trace.records.len(), 1);
        assert_eq!(report.trace.records[0].lines.len(), 1);
        assert_eq!(report.trace.records[0].lines[0].line, 2);
    }

    #[test]
    fn unknown_directive_is_ignored_strictly_and_warned_leniently() {
        let text = "SF:a.kt\nXYZ:whatever\nDA:1,1\nend_of_record\n";
        assert!(parse(text).is_ok());
        let report = parse_lenient(text);
        assert_eq!(report.warnings.len(), 1);
        assert!(report.warnings[0].message.contains("XYZ"));
        assert_eq!(report.trace.records.len(), 1);
    }

    #[test]
    fn malformed_input_never_panics() {
        let garbage = "\u{0}\n:only-colon\nSF:\nDA:,,,\nBRDA:1\nFN:x\nLF:-1\n\
                       end_of_record\nend_of_record\nSF:a.kt\nDA:18446744073709551616,1\n\
                       DA:1,-2\nBRDA:1,2,3,4,5,6\nTN:\u{1f600}\nSF:b.kt\n\
                       FNDA:notanumber,foo\nFN:999999999999999999999,bar\nend_of_record";
        assert!(parse(garbage).is_err());
        let report = parse_lenient(garbage);
        assert!(!report.warnings.is_empty());
        // The valid records that were complete survive the garbage.
        assert!(report.trace.records.iter().any(|r| r.source == "a.kt"));
        assert!(report.trace.records.iter().any(|r| r.source == "b.kt"));
    }
}
