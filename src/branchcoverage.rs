//! Branch coverage for the editor gutter, fed by JaCoCo XML (parity item
//! RS-638, "Navigate uncovered branch").
//!
//! Line-level marks answer "did this line run"; a branch marker has to answer
//! "which outcome of this condition never ran". JaCoCo XML carries the branch
//! counters of every source line:
//!
//! ```xml
//! <sourcefile name="NoteValidator.kt">
//!   <line nr="17" mi="0" ci="6" mb="1" cb="1"/>
//! </sourcefile>
//! ```
//!
//! `mb` is the number of branch outcomes that never executed and `cb` the
//! number that did. The counters say how many outcomes are missing but not
//! which one, so [`BranchLine::two_way`] only claims what the report proves:
//! both outcomes missing, exactly one missing (ambiguous), or none. When the
//! coverage engine also keeps the per-outcome hit mask, pass it to
//! [`BranchLine::two_way_with_mask`] to turn the ambiguous case into
//! [`TwoWayOutcome::Exactly`].
//!
//! A [`BranchMask`] is one bit per outcome, bit `i` set when outcome `i`
//! executed. Outcomes follow JVM bytecode order: for `if (x)`, outcome 0 is
//! the jump (condition true) and outcome 1 the fall-through (false), see
//! [`if_outcome_label`]. At most 32 outcomes fit into one mask.
//!
//! The parser is lenient on purpose: a JaCoCo report is written while a build
//! is running, so truncated or malformed input yields what was read so far and
//! never panics. Line numbers are 1-based, matching both JaCoCo's `nr`
//! attribute and the editor.

/// Maximum number of outcomes a [`BranchMask`] can describe.
pub const MAX_MASK_OUTCOMES: u32 = 32;

/// Branch counters of one source line.
///
/// `missed` is JaCoCo's `mb` and `covered` its `cb`. A line can carry more than
/// two outcomes when the condition short-circuits (`a && b` has four paths).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BranchLine {
    pub line: u32,
    pub missed: u32,
    pub covered: u32,
}

impl BranchLine {
    /// Build a row; line numbers are 1-based.
    pub fn new(line: u32, missed: u32, covered: u32) -> Self {
        BranchLine {
            line,
            missed,
            covered,
        }
    }

    /// Total outcomes on the line (`missed + covered`), saturating.
    pub fn total(&self) -> u32 {
        self.missed.saturating_add(self.covered)
    }

    /// Every outcome executed.
    pub fn is_complete(&self) -> bool {
        self.missed == 0
    }

    /// Some outcomes executed and some did not.
    pub fn is_partial(&self) -> bool {
        self.missed > 0 && self.covered > 0
    }

    /// No outcome on the line executed, although the line has outcomes.
    pub fn is_uncovered(&self) -> bool {
        self.total() > 0 && self.covered == 0
    }

    /// Classify the line when it has exactly two outcomes.
    ///
    /// Returns `None` for any other total. The counters cannot tell which of
    /// two outcomes ran when only one did, so that case is
    /// [`TwoWayOutcome::OneOf`]; use [`BranchLine::two_way_with_mask`] to
    /// resolve it.
    pub fn two_way(&self) -> Option<TwoWayOutcome> {
        if self.total() != 2 {
            return None;
        }
        Some(if self.missed == 0 {
            TwoWayOutcome::Complete
        } else if self.covered == 0 {
            TwoWayOutcome::Both
        } else {
            TwoWayOutcome::OneOf
        })
    }

    /// Like [`BranchLine::two_way`], naming the missing outcome when the
    /// engine's [`BranchMask`] agrees with the report.
    ///
    /// The mask is only consulted for the ambiguous case, and only when its
    /// hit count matches `covered`; otherwise the two sources describe
    /// different runs and the counters win.
    pub fn two_way_with_mask(&self, mask: BranchMask) -> Option<TwoWayOutcome> {
        let state = self.two_way()?;
        if state != TwoWayOutcome::OneOf {
            return Some(state);
        }
        if mask.hit_count_within(2) != self.covered {
            return Some(TwoWayOutcome::OneOf);
        }
        let missing = mask.missing(2);
        if missing.len() == 1 {
            Some(TwoWayOutcome::Exactly(missing[0]))
        } else {
            Some(TwoWayOutcome::OneOf)
        }
    }

    /// Gutter tooltip, e.g. `line 17: 1 of 2 branches missed`.
    pub fn label(&self) -> String {
        if self.total() == 0 {
            return format!("line {}: no branches", self.line);
        }
        format!(
            "line {}: {} of {} branches missed",
            self.line,
            self.missed,
            self.total()
        )
    }
}

/// What the branch counters prove about a two-way condition.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TwoWayOutcome {
    /// Both outcomes executed.
    Complete,
    /// Neither outcome executed: the condition never evaluated.
    Both,
    /// Exactly one outcome executed, but the counters do not say which.
    OneOf,
    /// Exactly one outcome executed and the mask identified the missing one,
    /// as an index in JVM order.
    Exactly(usize),
}

impl TwoWayOutcome {
    /// How many outcomes are missing: 0, 1 or 2.
    pub fn missing_count(self) -> u32 {
        match self {
            TwoWayOutcome::Complete => 0,
            TwoWayOutcome::Both => 2,
            TwoWayOutcome::OneOf | TwoWayOutcome::Exactly(_) => 1,
        }
    }

    /// Whether the missing outcome is known exactly.
    pub fn is_resolved(self) -> bool {
        !matches!(self, TwoWayOutcome::OneOf)
    }

    /// Outcomes that are certainly missing.
    ///
    /// Empty for [`TwoWayOutcome::OneOf`]: one of the two is missing, but which
    /// one is unknown, see [`TwoWayOutcome::candidates`].
    pub fn missing_outcomes(self) -> Vec<usize> {
        match self {
            TwoWayOutcome::Complete | TwoWayOutcome::OneOf => Vec::new(),
            TwoWayOutcome::Both => vec![0, 1],
            TwoWayOutcome::Exactly(index) => vec![index],
        }
    }

    /// Outcomes still possible as the missing one.
    pub fn candidates(self) -> Vec<usize> {
        match self {
            TwoWayOutcome::Complete => Vec::new(),
            TwoWayOutcome::Both | TwoWayOutcome::OneOf => vec![0, 1],
            TwoWayOutcome::Exactly(index) => vec![index],
        }
    }

    /// One-line description for a tooltip.
    pub fn label(self) -> String {
        match self {
            TwoWayOutcome::Complete => "both outcomes executed".to_string(),
            TwoWayOutcome::Both => "neither outcome executed".to_string(),
            TwoWayOutcome::OneOf => "one of two outcomes executed (unknown which)".to_string(),
            TwoWayOutcome::Exactly(index) => format!("outcome {index} never executed"),
        }
    }
}

/// Per-outcome hit bits kept by the coverage engine.
///
/// Bit `i` is set when outcome `i` executed, in JVM bytecode order. Outcomes
/// beyond [`MAX_MASK_OUTCOMES`] cannot be represented.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct BranchMask(u32);

impl BranchMask {
    /// No outcome executed.
    pub const EMPTY: BranchMask = BranchMask(0);

    /// Wrap raw bits.
    pub const fn new(bits: u32) -> Self {
        BranchMask(bits)
    }

    /// Raw bits.
    pub const fn bits(self) -> u32 {
        self.0
    }

    /// Whether outcome `outcome` executed; indices past 31 are never hit.
    pub fn hit(self, outcome: usize) -> bool {
        outcome < MAX_MASK_OUTCOMES as usize && self.0 & (1 << outcome) != 0
    }

    /// Number of hit outcomes in the whole mask.
    pub fn hit_count(self) -> u32 {
        self.0.count_ones()
    }

    /// Number of hit outcomes among the first `total` outcomes.
    pub fn hit_count_within(self, total: u32) -> u32 {
        let limit = total.min(MAX_MASK_OUTCOMES) as usize;
        (0..limit).filter(|&index| self.hit(index)).count() as u32
    }

    /// Indices of the first `total` outcomes that never executed.
    pub fn missing(self, total: u32) -> Vec<usize> {
        let limit = total.min(MAX_MASK_OUTCOMES) as usize;
        (0..limit).filter(|&index| !self.hit(index)).collect()
    }
}

impl From<u32> for BranchMask {
    fn from(bits: u32) -> Self {
        BranchMask(bits)
    }
}

/// Human-readable name of a two-way outcome for an `if`-style condition.
///
/// Outcome 0 is the jump (the condition was true), outcome 1 the fall-through
/// (false). Other indices are reported as `"unknown"`.
pub fn if_outcome_label(outcome: usize) -> &'static str {
    match outcome {
        0 => "true",
        1 => "false",
        _ => "unknown",
    }
}

/// Branch rows of one source file.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SourceBranches {
    pub package: String,
    pub source: String,
    pub lines: Vec<BranchLine>,
}

impl SourceBranches {
    /// Package and file name joined into a JaCoCo-style path.
    pub fn path(&self) -> String {
        let package = self.package.trim_matches('/');
        if package.is_empty() {
            self.source.clone()
        } else {
            format!("{package}/{}", self.source)
        }
    }

    /// Whether the file has no branch rows.
    pub fn is_empty(&self) -> bool {
        self.lines.is_empty()
    }

    /// The row for one line, if the report has branch data for it.
    pub fn line(&self, line: u32) -> Option<&BranchLine> {
        self.lines.iter().find(|row| row.line == line)
    }

    /// Rows with at least one missed outcome, in file order.
    pub fn missed(&self) -> Vec<&BranchLine> {
        self.lines.iter().filter(|row| row.missed > 0).collect()
    }

    /// Rows where no outcome executed at all.
    pub fn fully_uncovered(&self) -> Vec<&BranchLine> {
        self.lines.iter().filter(|row| row.is_uncovered()).collect()
    }

    /// Two-way rows together with their classification.
    pub fn two_way(&self) -> Vec<(&BranchLine, TwoWayOutcome)> {
        self.lines
            .iter()
            .filter_map(|row| row.two_way().map(|state| (row, state)))
            .collect()
    }

    /// First row with a missed outcome.
    pub fn first_missed(&self) -> Option<&BranchLine> {
        self.lines.iter().find(|row| row.missed > 0)
    }

    /// First row with a missed outcome after `from_line` (strictly greater).
    pub fn next_missed(&self, from_line: u32) -> Option<&BranchLine> {
        self.lines
            .iter()
            .find(|row| row.line > from_line && row.missed > 0)
    }

    /// Last row with a missed outcome before `from_line` (strictly less).
    pub fn previous_missed(&self, from_line: u32) -> Option<&BranchLine> {
        self.lines
            .iter()
            .rev()
            .find(|row| row.line < from_line && row.missed > 0)
    }

    /// Totals over every row of the file.
    pub fn summary(&self) -> BranchSummary {
        let mut summary = BranchSummary::default();
        for row in &self.lines {
            summary.add(row);
        }
        summary
    }
}

/// Aggregated branch counters.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct BranchSummary {
    /// Number of lines that carry branch data.
    pub lines: usize,
    /// Total outcomes on those lines.
    pub total: u32,
    /// Outcomes that never executed.
    pub missed: u32,
    /// Outcomes that executed.
    pub covered: u32,
    /// Lines with some executed and some missed outcomes.
    pub partial_lines: usize,
    /// Lines where no outcome executed.
    pub uncovered_lines: usize,
}

impl BranchSummary {
    fn add(&mut self, row: &BranchLine) {
        self.lines += 1;
        self.total = self.total.saturating_add(row.total());
        self.missed = self.missed.saturating_add(row.missed);
        self.covered = self.covered.saturating_add(row.covered);
        if row.is_partial() {
            self.partial_lines += 1;
        }
        if row.is_uncovered() {
            self.uncovered_lines += 1;
        }
    }

    fn merge(&mut self, other: BranchSummary) {
        self.lines += other.lines;
        self.total = self.total.saturating_add(other.total);
        self.missed = self.missed.saturating_add(other.missed);
        self.covered = self.covered.saturating_add(other.covered);
        self.partial_lines += other.partial_lines;
        self.uncovered_lines += other.uncovered_lines;
    }

    /// No missed outcome anywhere.
    pub fn is_complete(&self) -> bool {
        self.missed == 0
    }

    /// Covered fraction of all outcomes, in `0.0..=1.0`; `0.0` when empty.
    pub fn ratio(&self) -> f32 {
        if self.total == 0 {
            0.0
        } else {
            self.covered as f32 / self.total as f32
        }
    }

    /// One-line total, e.g. `12 branches on 5 lines: 8 covered (67%), 4 missed`.
    pub fn summary(&self) -> String {
        let percent = (self.ratio() * 100.0).round() as u32;
        format!(
            "{} branches on {} lines: {} covered ({}%), {} missed",
            self.total, self.lines, self.covered, percent, self.missed
        )
    }
}

/// Every source file of one JaCoCo report that carries branch data.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct BranchReport {
    pub files: Vec<SourceBranches>,
}

impl BranchReport {
    /// Whether the report has no branch rows at all.
    pub fn is_empty(&self) -> bool {
        self.files.is_empty()
    }

    /// The parsed files, in document order.
    pub fn files(&self) -> &[SourceBranches] {
        &self.files
    }

    /// Find a file by path.
    ///
    /// Matching is suffix-based on whole segments after normalizing `\` to `/`
    /// and dropping a leading `./`, so `NoteValidator.kt`,
    /// `notes/NoteValidator.kt` and the full package path all match.
    pub fn find(&self, path: &str) -> Option<&SourceBranches> {
        let needle = normalize_path(path);
        self.files
            .iter()
            .find(|file| path_matches(&needle, &file.path()))
    }

    /// Find a file by its bare source name (`NoteValidator.kt`), first match.
    pub fn find_source(&self, source: &str) -> Option<&SourceBranches> {
        self.files.iter().find(|file| file.source == source)
    }

    /// Files that still have a missed outcome.
    pub fn with_missed(&self) -> Vec<&SourceBranches> {
        self.files
            .iter()
            .filter(|file| file.lines.iter().any(|row| row.missed > 0))
            .collect()
    }

    /// Totals over every file.
    pub fn summary(&self) -> BranchSummary {
        let mut summary = BranchSummary::default();
        for file in &self.files {
            summary.merge(file.summary());
        }
        summary
    }
}

/// Parse the branch rows out of a JaCoCo XML report.
///
/// Only `<line>` elements inside a `<sourcefile>` contribute. `nr`, `mb` and
/// `cb` are read from any attribute order and either quote style; a row with
/// no branch counters (`mb + cb == 0`) is not a branch row and is dropped, just
/// like rows without a positive `nr`. Invalid numbers count as zero, duplicate
/// rows for one line keep the larger counters, and rows are sorted by line.
/// Files without branch rows do not appear in the result.
pub fn parse_jacoco(xml: &str) -> BranchReport {
    let mut report = BranchReport::default();
    let mut package = String::new();
    let mut open: Option<OpenFile> = None;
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
            match tag_name(body) {
                "sourcefile" => flush(&mut open, &mut report.files),
                "package" => package.clear(),
                _ => {}
            }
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

        match tag_name(content) {
            "package" => {
                package = attr_value(content, "name").unwrap_or("").to_string();
            }
            "sourcefile" => {
                // A second opening tag without a close is truncated input;
                // keep what the first file already collected.
                flush(&mut open, &mut report.files);
                if !self_closing {
                    open = Some(OpenFile {
                        package: package.clone(),
                        source: attr_value(content, "name").unwrap_or("").to_string(),
                        lines: Vec::new(),
                    });
                }
            }
            "line" => {
                // A line row only means something inside a source file.
                let Some(file) = open.as_mut() else { continue };
                let Some(nr) = line_number(content) else {
                    continue;
                };
                let missed = count_attr(content, "mb");
                let covered = count_attr(content, "cb");
                if missed.saturating_add(covered) == 0 {
                    continue;
                }
                file.lines.push(BranchLine::new(nr, missed, covered));
            }
            _ => {}
        }
    }

    // A truncated report still yields the rows of the file that was open.
    flush(&mut open, &mut report.files);
    report
}

/// One `<sourcefile>` while it is being read.
struct OpenFile {
    package: String,
    source: String,
    lines: Vec<BranchLine>,
}

/// Finish the open file: sort by line, merge duplicates, keep non-empty files.
fn flush(open: &mut Option<OpenFile>, files: &mut Vec<SourceBranches>) {
    let Some(file) = open.take() else { return };
    let mut lines = file.lines;
    lines.sort_by_key(|row| row.line);

    let mut merged: Vec<BranchLine> = Vec::with_capacity(lines.len());
    for row in lines {
        if let Some(last) = merged.last_mut() {
            if last.line == row.line {
                last.missed = last.missed.max(row.missed);
                last.covered = last.covered.max(row.covered);
                continue;
            }
        }
        merged.push(row);
    }

    if !merged.is_empty() {
        files.push(SourceBranches {
            package: file.package,
            source: file.source,
            lines: merged,
        });
    }
}

/// Normalize a caller-supplied path for suffix matching.
fn normalize_path(path: &str) -> String {
    let replaced = path.trim().replace('\\', "/");
    let mut path = replaced.as_str();
    while let Some(rest) = path.strip_prefix("./") {
        path = rest;
    }
    path.to_string()
}

/// Whether `needle` is `candidate` or a whole-segment suffix of it.
fn path_matches(needle: &str, candidate: &str) -> bool {
    if needle.is_empty() {
        return false;
    }
    if candidate == needle {
        return true;
    }
    candidate.len() > needle.len()
        && candidate.ends_with(needle)
        && candidate.as_bytes()[candidate.len() - needle.len() - 1] == b'/'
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

/// Numeric attribute, with missing, negative or overflowing values at zero.
fn count_attr(tag: &str, name: &str) -> u32 {
    attr_value(tag, name)
        .and_then(|value| value.trim().parse().ok())
        .unwrap_or(0)
}

/// Positive 1-based line number; `nr="0"` and invalid values are rejected.
fn line_number(tag: &str) -> Option<u32> {
    let nr = count_attr(tag, "nr");
    if nr == 0 {
        None
    } else {
        Some(nr)
    }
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

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<!DOCTYPE report PUBLIC "-//JACOCO//DTD Report 1.1//EN" "report.dtd">
<report name="notes">
  <package name="com/example/notes">
    <class name="com/example/notes/NoteValidator" sourcefilename="NoteValidator.kt">
      <method name="validate" desc="(Ljava/lang/String;)Z">
        <counter type="BRANCH" missed="1" covered="1"/>
      </method>
      <counter type="BRANCH" missed="3" covered="3"/>
    </class>
    <sourcefile name="NoteValidator.kt">
      <line nr="17" mi="0" ci="6" mb="1" cb="1"/>
      <line nr="21" mi="3" ci="0" mb="2" cb="0"/>
      <line nr="24" mi="0" ci="4" mb="0" cb="2"/>
      <line nr="28" mi="2" ci="0" mb="0" cb="0"/>
    </sourcefile>
    <counter type="BRANCH" missed="3" covered="3"/>
  </package>
  <package name="com/example/ui">
    <sourcefile name="DetailScreen.kt">
      <line nr="40" mi="0" ci="2" mb="0" cb="4"/>
      <line nr="44" mi="1" ci="3" mb="1" cb="1"/>
    </sourcefile>
    <counter type="BRANCH" missed="1" covered="5"/>
  </package>
  <counter type="BRANCH" missed="4" covered="8"/>
</report>
"#;

    #[test]
    fn parses_branch_rows_per_source_file() {
        let report = parse_jacoco(SAMPLE);
        assert_eq!(report.files.len(), 2);

        let validator = report.find("com/example/notes/NoteValidator.kt").unwrap();
        assert_eq!(validator.package, "com/example/notes");
        assert_eq!(validator.source, "NoteValidator.kt");
        assert_eq!(
            validator.lines,
            vec![
                BranchLine::new(17, 1, 1),
                BranchLine::new(21, 2, 0),
                BranchLine::new(24, 0, 2),
            ]
        );

        let detail = report.find("com/example/ui/DetailScreen.kt").unwrap();
        assert_eq!(
            detail.lines,
            vec![BranchLine::new(40, 0, 4), BranchLine::new(44, 1, 1)]
        );
    }

    #[test]
    fn drops_rows_without_branch_counters() {
        let report = parse_jacoco(SAMPLE);
        let validator = report.find_source("NoteValidator.kt").unwrap();
        // nr="28" has only instruction counters.
        assert!(validator.line(28).is_none());
        assert_eq!(validator.lines.len(), 3);
    }

    #[test]
    fn ignores_class_and_report_counters() {
        let report = parse_jacoco(SAMPLE);
        // Only the five `<line>` rows survive; the BRANCH `<counter>`s do not
        // become rows.
        assert_eq!(report.summary().lines, 5);
    }

    #[test]
    fn attribute_order_and_quote_style_do_not_matter() {
        let xml = r#"<report><package name="p"><sourcefile name="A.kt">
            <line mb='1' cb='1' nr='9' mi="0" ci="1"/>
            <line nr=12 mb=2 cb=0/>
        </sourcefile></package></report>"#;
        let report = parse_jacoco(xml);
        assert_eq!(
            report.files[0].lines,
            vec![BranchLine::new(9, 1, 1), BranchLine::new(12, 2, 0)]
        );
    }

    #[test]
    fn line_outside_a_sourcefile_is_ignored() {
        let xml = r#"<report><line nr="3" mb="1" cb="0"/>
            <package name="p"><sourcefile name="A.kt"><line nr="4" mb="0" cb="1"/></sourcefile></package>
        </report>"#;
        let report = parse_jacoco(xml);
        assert_eq!(report.files.len(), 1);
        assert_eq!(report.files[0].lines, vec![BranchLine::new(4, 0, 1)]);
    }

    #[test]
    fn malformed_numbers_count_as_zero() {
        let xml = r#"<report><sourcefile name="A.kt">
            <line nr="7" mb="oops" cb="2"/>
            <line nr="8" mb="1" cb="-2"/>
            <line nr="9" mb="4294967296" cb="1"/>
        </sourcefile></report>"#;
        let report = parse_jacoco(xml);
        assert_eq!(
            report.files[0].lines,
            vec![
                BranchLine::new(7, 0, 2),
                BranchLine::new(8, 1, 0),
                BranchLine::new(9, 0, 1),
            ]
        );
    }

    #[test]
    fn missing_or_zero_line_number_is_skipped() {
        let xml = r#"<report><sourcefile name="A.kt">
            <line mb="1" cb="1"/>
            <line nr="0" mb="1" cb="1"/>
            <line nr="5" mb="1" cb="1"/>
        </sourcefile></report>"#;
        let report = parse_jacoco(xml);
        assert_eq!(report.files[0].lines, vec![BranchLine::new(5, 1, 1)]);
    }

    #[test]
    fn duplicate_rows_keep_the_larger_counters() {
        let xml = r#"<report><sourcefile name="A.kt">
            <line nr="5" mb="1" cb="0"/>
            <line nr="5" mb="0" cb="1"/>
        </sourcefile></report>"#;
        let report = parse_jacoco(xml);
        assert_eq!(report.files[0].lines, vec![BranchLine::new(5, 1, 1)]);
    }

    #[test]
    fn rows_are_sorted_by_line() {
        let xml = r#"<report><sourcefile name="A.kt">
            <line nr="30" mb="1" cb="0"/>
            <line nr="10" mb="0" cb="1"/>
            <line nr="20" mb="1" cb="1"/>
        </sourcefile></report>"#;
        let lines: Vec<u32> = parse_jacoco(xml).files[0]
            .lines
            .iter()
            .map(|row| row.line)
            .collect();
        assert_eq!(lines, vec![10, 20, 30]);
    }

    #[test]
    fn empty_input_is_an_empty_report() {
        let report = parse_jacoco("");
        assert!(report.is_empty());
        assert_eq!(report.summary(), BranchSummary::default());
    }

    #[test]
    fn truncated_input_keeps_what_was_read() {
        let xml = r#"<report><package name="p"><sourcefile name="A.kt">
            <line nr="4" mb="1" cb="1"/>
            <line nr="5" mb="#;
        let report = parse_jacoco(xml);
        assert_eq!(report.files.len(), 1);
        assert_eq!(report.files[0].lines, vec![BranchLine::new(4, 1, 1)]);
    }

    #[test]
    fn garbage_never_panics() {
        for input in [
            "<<<>>>",
            "<line",
            "<line nr=",
            "<sourcefile name='A.kt'><line nr='1' mb='' cb=''/>",
            "<!DOCTYPE report [ <!ELEMENT report ANY> ]><report>",
        ] {
            let _ = parse_jacoco(input);
        }
    }

    #[test]
    fn comments_and_cdata_are_skipped() {
        let xml = r#"<report><sourcefile name="A.kt">
            <!-- <line nr="1" mb="2" cb="0"/> -->
            <![CDATA[<line nr="2" mb="2" cb="0"/>]]>
            <line nr="3" mb="1" cb="0"/>
        </sourcefile></report>"#;
        let report = parse_jacoco(xml);
        assert_eq!(report.files[0].lines, vec![BranchLine::new(3, 1, 0)]);
    }

    #[test]
    fn quoted_angle_bracket_stays_in_the_attribute() {
        let xml = r#"<report><sourcefile name="Weird>Name.kt"><line nr="1" mb="1" cb="0"/></sourcefile></report>"#;
        let report = parse_jacoco(xml);
        assert_eq!(report.files[0].source, "Weird>Name.kt");
    }

    #[test]
    fn self_closing_sourcefile_has_no_rows() {
        let xml = r#"<report><package name="p"><sourcefile name="Empty.kt"/></package></report>"#;
        assert!(parse_jacoco(xml).is_empty());
    }

    #[test]
    fn path_lookup_is_a_segment_suffix() {
        let report = parse_jacoco(SAMPLE);
        assert!(report.find("NoteValidator.kt").is_some());
        assert!(report.find("notes/NoteValidator.kt").is_some());
        assert!(report.find("com\\example\\notes\\NoteValidator.kt").is_some());
        assert!(report.find("./com/example/notes/NoteValidator.kt").is_some());
        // A partial segment is not a match.
        assert!(report.find("Validator.kt").is_none());
        assert!(report.find("").is_none());
    }

    #[test]
    fn two_way_classification_from_counters() {
        assert_eq!(BranchLine::new(1, 0, 2).two_way(), Some(TwoWayOutcome::Complete));
        assert_eq!(BranchLine::new(1, 2, 0).two_way(), Some(TwoWayOutcome::Both));
        assert_eq!(BranchLine::new(1, 1, 1).two_way(), Some(TwoWayOutcome::OneOf));
        // More or fewer than two outcomes is not a two-way condition.
        assert_eq!(BranchLine::new(1, 2, 1).two_way(), None);
        assert_eq!(BranchLine::new(1, 0, 4).two_way(), None);
        assert_eq!(BranchLine::new(1, 0, 0).two_way(), None);
    }

    #[test]
    fn mask_names_the_missing_outcome() {
        let row = BranchLine::new(10, 1, 1);
        assert_eq!(
            row.two_way_with_mask(BranchMask::new(0b01)),
            Some(TwoWayOutcome::Exactly(1))
        );
        assert_eq!(
            row.two_way_with_mask(BranchMask::new(0b10)),
            Some(TwoWayOutcome::Exactly(0))
        );
    }

    #[test]
    fn mask_disagreeing_with_counters_stays_ambiguous() {
        let row = BranchLine::new(10, 1, 1);
        assert_eq!(
            row.two_way_with_mask(BranchMask::new(0b11)),
            Some(TwoWayOutcome::OneOf)
        );
        assert_eq!(
            row.two_way_with_mask(BranchMask::EMPTY),
            Some(TwoWayOutcome::OneOf)
        );
    }

    #[test]
    fn mask_does_not_override_proven_states() {
        assert_eq!(
            BranchLine::new(1, 0, 2).two_way_with_mask(BranchMask::EMPTY),
            Some(TwoWayOutcome::Complete)
        );
        assert_eq!(
            BranchLine::new(1, 2, 0).two_way_with_mask(BranchMask::new(0b10)),
            Some(TwoWayOutcome::Both)
        );
    }

    #[test]
    fn mask_helpers() {
        let mask = BranchMask::new(0b1010);
        assert!(mask.hit(1));
        assert!(!mask.hit(0));
        assert!(!mask.hit(32));
        assert_eq!(mask.hit_count(), 2);
        assert_eq!(mask.hit_count_within(2), 1);
        assert_eq!(mask.missing(4), vec![0, 2]);
        assert_eq!(BranchMask::from(0b11), BranchMask::new(3));
        assert_eq!(BranchMask::EMPTY.bits(), 0);
    }

    #[test]
    fn two_way_outcome_properties() {
        assert_eq!(TwoWayOutcome::Complete.missing_count(), 0);
        assert_eq!(TwoWayOutcome::Both.missing_count(), 2);
        assert_eq!(TwoWayOutcome::OneOf.missing_count(), 1);
        assert_eq!(TwoWayOutcome::Exactly(1).missing_count(), 1);

        assert_eq!(TwoWayOutcome::Both.missing_outcomes(), vec![0, 1]);
        assert!(TwoWayOutcome::OneOf.missing_outcomes().is_empty());
        assert_eq!(TwoWayOutcome::OneOf.candidates(), vec![0, 1]);
        assert_eq!(TwoWayOutcome::Exactly(1).candidates(), vec![1]);
        assert!(TwoWayOutcome::Complete.candidates().is_empty());

        assert!(!TwoWayOutcome::OneOf.is_resolved());
        assert!(TwoWayOutcome::Exactly(0).is_resolved());
        assert!(TwoWayOutcome::Both.is_resolved());
    }

    #[test]
    fn if_outcome_labels_follow_jvm_order() {
        assert_eq!(if_outcome_label(0), "true");
        assert_eq!(if_outcome_label(1), "false");
        assert_eq!(if_outcome_label(2), "unknown");
    }

    #[test]
    fn row_predicates_and_label() {
        let partial = BranchLine::new(17, 1, 1);
        assert!(partial.is_partial());
        assert!(!partial.is_complete());
        assert!(!partial.is_uncovered());
        assert_eq!(partial.total(), 2);
        assert_eq!(partial.label(), "line 17: 1 of 2 branches missed");

        let uncovered = BranchLine::new(18, 2, 0);
        assert!(uncovered.is_uncovered());
        assert!(!uncovered.is_partial());

        assert!(BranchLine::new(19, 0, 3).is_complete());
        assert_eq!(BranchLine::new(9, 0, 0).label(), "line 9: no branches");
    }

    #[test]
    fn navigation_visits_only_rows_with_missed_outcomes() {
        let report = parse_jacoco(SAMPLE);
        let file = report.find_source("NoteValidator.kt").unwrap();

        assert_eq!(file.first_missed().map(|row| row.line), Some(17));
        assert_eq!(file.next_missed(0).map(|row| row.line), Some(17));
        assert_eq!(file.next_missed(17).map(|row| row.line), Some(21));
        // Line 24 is complete, so nothing comes after 21.
        assert_eq!(file.next_missed(21), None);
        assert_eq!(file.previous_missed(24).map(|row| row.line), Some(21));
        assert_eq!(file.previous_missed(21).map(|row| row.line), Some(17));
        assert_eq!(file.previous_missed(17), None);
        assert_eq!(file.missed().len(), 2);
        assert_eq!(file.fully_uncovered().len(), 1);
    }

    #[test]
    fn file_summary_totals() {
        let report = parse_jacoco(SAMPLE);
        let summary = report.find_source("NoteValidator.kt").unwrap().summary();
        assert_eq!(
            summary,
            BranchSummary {
                lines: 3,
                total: 6,
                missed: 3,
                covered: 3,
                partial_lines: 1,
                uncovered_lines: 1,
            }
        );
        assert_eq!(summary.ratio(), 0.5);
        assert_eq!(summary.summary(), "6 branches on 3 lines: 3 covered (50%), 3 missed");
        assert!(!summary.is_complete());
    }

    #[test]
    fn report_summary_aggregates_files() {
        let summary = parse_jacoco(SAMPLE).summary();
        assert_eq!(summary.lines, 5);
        assert_eq!(summary.total, 12);
        assert_eq!(summary.missed, 4);
        assert_eq!(summary.covered, 8);
        assert_eq!(summary.summary(), "12 branches on 5 lines: 8 covered (67%), 4 missed");
        assert_eq!(parse_jacoco(SAMPLE).with_missed().len(), 2);
    }

    #[test]
    fn empty_summary_ratio_is_zero() {
        let summary = BranchSummary::default();
        assert_eq!(summary.ratio(), 0.0);
        assert!(summary.is_complete());
    }

    #[test]
    fn totals_saturate() {
        let row = BranchLine::new(1, u32::MAX, u32::MAX);
        assert_eq!(row.total(), u32::MAX);
        let mut summary = BranchSummary::default();
        summary.add(&row);
        summary.add(&row);
        assert_eq!(summary.total, u32::MAX);
        assert_eq!(summary.missed, u32::MAX);
    }
}
