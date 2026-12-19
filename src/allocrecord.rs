//! Allocation records for the Memory Profiler (catalog RS-245).
//!
//! The Memory Profiler lists every recorded allocation grouped by class and by
//! allocation site. This module is the headless half of that view: it parses
//! the text form of an allocation table, aggregates it per class and per site,
//! and compares two recordings so a workload can be judged by what grew rather
//! than by raw totals.
//!
//! # Input format
//!
//! A dump is a UTF-8 text table - the shape a table paste from the profiler
//! produces - with LF or CRLF line endings:
//!
//! ```text
//! # label: checkout, before
//! Class name	Allocations	Shallow size	Allocation call stack
//! java.lang.String	18,432	737,280	java.lang.String.<init>(String.java:302);com.example.OrderFormatter.format(OrderFormatter.kt:64)
//! com.example.CartItem	1,204	57,792	com.example.CartItem.<init>(CartItem.kt:18)
//! ```
//!
//! * Blank lines and lines starting with `#` are ignored. A comment
//!   `# label: text` (or `# snapshot: text`) names the snapshot; the last one
//!   wins.
//! * Columns are separated by a tab (a table paste) or by `|` (a hand-written
//!   dump). A line without either separator is reported, never guessed at.
//! * The first table line may be a header. Header names are matched
//!   case-insensitively: `class`, `class name` or `type`; `allocations`,
//!   `allocation count`, `count`, `total count` or `instances`; `shallow
//!   size`, `size`, `bytes` or `size (bytes)`; and `allocation call stack`,
//!   `allocation stack`, `call stack`, `stack`, `alloc site` or
//!   `allocation site`. Columns may appear in any order and unknown columns
//!   are ignored.
//! * Without a header the order is class, allocations, shallow size and an
//!   optional call stack.
//! * Counts and sizes are unsigned decimal integers; `,` thousands separators
//!   are accepted. Anything else is an error with its line number.
//! * A call stack is a `;` separated list of frames, allocation point first:
//!   `pkg.Class.method(File.kt:42)`. The location is optional, as is the class
//!   for a free-standing method. Unreadable frames are skipped - the stack is
//!   descriptive metadata, not identity.
//!
//! [`Snapshot::parse`] is strict: the first bad line fails the parse.
//! [`Snapshot::parse_lossy`] keeps the good rows and returns a [`Warning`] per
//! skipped line. No input - however malformed - can panic.
//!
//! # Aggregation and comparison
//!
//! [`Snapshot::class_summaries`] sums each class, [`Snapshot::site_summaries`]
//! groups by (allocation site, class), and both sort by bytes descending so
//! the biggest consumer is first. [`Snapshot::diff_classes`] and
//! [`Snapshot::diff_sites`] join two snapshots on their keys and report signed
//! deltas: a key absent from one side is compared against zero, so a new leak
//! shows up as growth. Sums saturate instead of overflowing, and deltas clamp
//! to `i64` for absurd inputs.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

/// One frame of an allocation call stack.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct StackFrame {
    /// Declaring class (`com.example.CartRepository`), empty for a
    /// free-standing method.
    pub class: String,
    /// Method name (`load`, `<init>`).
    pub method: String,
    /// Source file the frame points at, when the dump recorded one.
    pub file: Option<String>,
    /// 1-based source line, when the dump recorded one.
    pub line: Option<u32>,
}

impl StackFrame {
    /// Parse one frame such as `com.example.Foo.bar(Foo.kt:12)`.
    ///
    /// The location is optional (`com.example.Foo.bar`), and a frame without a
    /// class (`nativePollOnce`) is accepted. Empty text, or a frame with no
    /// method or class at all, is `None` - callers skip it.
    pub fn parse(text: &str) -> Option<Self> {
        let text = text.trim();
        if text.is_empty() {
            return None;
        }
        let (name, location) = match text.rfind('(') {
            Some(open) if text.ends_with(')') => (&text[..open], Some(text[open + 1..text.len() - 1].trim())),
            _ => (text, None),
        };
        let name = name.trim();
        if name.is_empty() {
            return None;
        }
        let (class, method) = match name.rfind('.') {
            Some(dot) => (name[..dot].trim().to_string(), name[dot + 1..].trim().to_string()),
            None => (String::new(), name.to_string()),
        };
        if class.is_empty() && method.is_empty() {
            return None;
        }
        let (file, line) = match location {
            Some(location) if !location.is_empty() => split_location(location),
            _ => (None, None),
        };
        Some(Self { class, method, file, line })
    }

    /// The `File.kt:42` part of the frame, when the dump recorded one.
    pub fn location(&self) -> Option<String> {
        match (&self.file, self.line) {
            (Some(file), Some(line)) => Some(format!("{file}:{line}")),
            (Some(file), None) => Some(file.clone()),
            (None, _) => None,
        }
    }
}

impl fmt::Display for StackFrame {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.class.is_empty() {
            f.write_str(&self.method)?;
        } else if self.method.is_empty() {
            f.write_str(&self.class)?;
        } else {
            write!(f, "{}.{}", self.class, self.method)?;
        }
        if let Some(location) = self.location() {
            write!(f, "({location})")?;
        }
        Ok(())
    }
}

/// Split a frame location into file and line.
///
/// The line is the digits after the *last* colon, so a Windows path such as
/// `C:\work\Foo.kt:12` keeps its drive colon in the file name.
fn split_location(location: &str) -> (Option<String>, Option<u32>) {
    match location.rfind(':') {
        Some(colon) => {
            let file = location[..colon].trim();
            let tail = location[colon + 1..].trim();
            if !tail.is_empty() && tail.chars().all(|c| c.is_ascii_digit()) {
                let line = tail.parse::<u32>().ok();
                let file = if file.is_empty() { None } else { Some(file.to_string()) };
                (file, line)
            } else {
                let file = location.trim();
                let file = if file.is_empty() { None } else { Some(file.to_string()) };
                (file, None)
            }
        }
        None => {
            let file = location.trim();
            let file = if file.is_empty() { None } else { Some(file.to_string()) };
            (file, None)
        }
    }
}

/// One allocation row: a class, how often it was allocated and how many bytes
/// those instances kept alive, plus the call stack that allocated them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AllocationRecord {
    /// Class of the allocated objects (`com.example.CartItem`, `[B`).
    pub class: String,
    /// Number of live allocations attributed to this row.
    pub count: u64,
    /// Shallow size of those allocations in bytes.
    pub bytes: u64,
    /// Call stack, allocation point first. May be empty.
    pub stack: Vec<StackFrame>,
}

impl AllocationRecord {
    /// The frame that allocated the objects, when the dump had a stack.
    pub fn site(&self) -> Option<&StackFrame> {
        self.stack.first()
    }

    /// The allocation site as display text, or `<unknown site>`.
    pub fn site_label(&self) -> String {
        match self.site() {
            Some(frame) => frame.to_string(),
            None => "<unknown site>".to_string(),
        }
    }
}

/// One recording: the rows of an allocation table plus an optional label.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Snapshot {
    label: Option<String>,
    records: Vec<AllocationRecord>,
}

impl Snapshot {
    /// Parse a dump strictly.
    ///
    /// The first line that cannot be read is returned as an error together
    /// with its 1-based line number.
    pub fn parse(text: &str) -> Result<Self, ParseError> {
        let (snapshot, warnings) = Self::parse_inner(text);
        match warnings.into_iter().next() {
            Some(warning) => Err(ParseError { line: warning.line, kind: warning.kind }),
            None => Ok(snapshot),
        }
    }

    /// Parse a dump tolerantly: keep every readable row and report the rest.
    ///
    /// Warnings are in line order; a dump with warnings is still usable.
    pub fn parse_lossy(text: &str) -> (Self, Vec<Warning>) {
        Self::parse_inner(text)
    }

    /// Build a snapshot directly from records (for tests and for callers that
    /// already have typed rows).
    pub fn from_records(label: Option<String>, records: Vec<AllocationRecord>) -> Self {
        Self { label, records }
    }

    /// The snapshot's label, from `# label:` or `# snapshot:`.
    pub fn label(&self) -> Option<&str> {
        self.label.as_deref()
    }

    /// The rows, in dump order.
    pub fn records(&self) -> &[AllocationRecord] {
        &self.records
    }

    /// True when no row was recorded.
    pub fn is_empty(&self) -> bool {
        self.records.is_empty()
    }

    /// Total allocations, saturating at [`u64::MAX`].
    pub fn total_count(&self) -> u64 {
        self.records.iter().fold(0, |total, record| total.saturating_add(record.count))
    }

    /// Total shallow bytes, saturating at [`u64::MAX`].
    pub fn total_bytes(&self) -> u64 {
        self.records.iter().fold(0, |total, record| total.saturating_add(record.bytes))
    }

    /// Per-class totals, biggest byte consumer first.
    pub fn class_summaries(&self) -> Vec<ClassSummary> {
        let mut totals: BTreeMap<&str, (u64, u64)> = BTreeMap::new();
        let mut sites: BTreeMap<&str, BTreeSet<String>> = BTreeMap::new();
        for record in &self.records {
            let entry = totals.entry(record.class.as_str()).or_default();
            entry.0 = entry.0.saturating_add(record.count);
            entry.1 = entry.1.saturating_add(record.bytes);
            sites.entry(record.class.as_str()).or_default().insert(record.site_label());
        }
        let mut summaries: Vec<ClassSummary> = totals
            .into_iter()
            .map(|(class, (count, bytes))| ClassSummary {
                class: class.to_string(),
                count,
                bytes,
                sites: sites.get(class).map_or(0, BTreeSet::len),
            })
            .collect();
        summaries.sort_by(|a, b| b.bytes.cmp(&a.bytes).then(b.count.cmp(&a.count)).then(a.class.cmp(&b.class)));
        summaries
    }

    /// Per-(site, class) totals, biggest byte consumer first.
    pub fn site_summaries(&self) -> Vec<SiteSummary> {
        let mut totals: BTreeMap<(String, String), (u64, u64)> = BTreeMap::new();
        for record in &self.records {
            let entry = totals.entry((record.site_label(), record.class.clone())).or_default();
            entry.0 = entry.0.saturating_add(record.count);
            entry.1 = entry.1.saturating_add(record.bytes);
        }
        let mut summaries: Vec<SiteSummary> = totals
            .into_iter()
            .map(|((site, class), (count, bytes))| SiteSummary { site, class, count, bytes })
            .collect();
        summaries.sort_by(|a, b| {
            b.bytes
                .cmp(&a.bytes)
                .then(b.count.cmp(&a.count))
                .then(a.site.cmp(&b.site))
                .then(a.class.cmp(&b.class))
        });
        summaries
    }

    /// A copy holding only rows whose class contains `needle`.
    ///
    /// Matching is ASCII case-insensitive; a non-ASCII class keeps its case.
    pub fn class_containing(&self, needle: &str) -> Self {
        let needle = needle.to_ascii_lowercase();
        Self {
            label: self.label.clone(),
            records: self
                .records
                .iter()
                .filter(|record| record.class.to_ascii_lowercase().contains(&needle))
                .cloned()
                .collect(),
        }
    }

    /// Compare this snapshot ("before") with `after` per class.
    ///
    /// Classes present on one side only are compared against zero. Sorted by
    /// byte growth descending, then by count growth, then by name.
    pub fn diff_classes(&self, after: &Snapshot) -> Vec<ClassDelta> {
        let before_totals = totals_by_class(self);
        let after_totals = totals_by_class(after);
        let mut names: BTreeSet<String> = before_totals.keys().cloned().collect();
        names.extend(after_totals.keys().cloned());
        let mut deltas: Vec<ClassDelta> = names
            .into_iter()
            .map(|class| {
                let (before_count, before_bytes) = before_totals.get(&class).copied().unwrap_or((0, 0));
                let (after_count, after_bytes) = after_totals.get(&class).copied().unwrap_or((0, 0));
                ClassDelta {
                    class,
                    before_count,
                    after_count,
                    count_delta: delta(before_count, after_count),
                    before_bytes,
                    after_bytes,
                    bytes_delta: delta(before_bytes, after_bytes),
                }
            })
            .collect();
        deltas.sort_by(|a, b| {
            b.bytes_delta
                .cmp(&a.bytes_delta)
                .then(b.count_delta.cmp(&a.count_delta))
                .then(a.class.cmp(&b.class))
        });
        deltas
    }

    /// Compare this snapshot ("before") with `after` per (site, class).
    ///
    /// Sorted like [`Snapshot::diff_classes`].
    pub fn diff_sites(&self, after: &Snapshot) -> Vec<SiteDelta> {
        let before_totals = totals_by_site(self);
        let after_totals = totals_by_site(after);
        let mut keys: BTreeSet<(String, String)> = before_totals.keys().cloned().collect();
        keys.extend(after_totals.keys().cloned());
        let mut deltas: Vec<SiteDelta> = keys
            .into_iter()
            .map(|(site, class)| {
                let (before_count, before_bytes) = before_totals.get(&(site.clone(), class.clone())).copied().unwrap_or((0, 0));
                let (after_count, after_bytes) = after_totals.get(&(site.clone(), class.clone())).copied().unwrap_or((0, 0));
                SiteDelta {
                    site,
                    class,
                    before_count,
                    after_count,
                    count_delta: delta(before_count, after_count),
                    before_bytes,
                    after_bytes,
                    bytes_delta: delta(before_bytes, after_bytes),
                }
            })
            .collect();
        deltas.sort_by(|a, b| {
            b.bytes_delta
                .cmp(&a.bytes_delta)
                .then(b.count_delta.cmp(&a.count_delta))
                .then(a.site.cmp(&b.site))
                .then(a.class.cmp(&b.class))
        });
        deltas
    }

    /// The shared parser behind [`Snapshot::parse`] and
    /// [`Snapshot::parse_lossy`].
    fn parse_inner(text: &str) -> (Self, Vec<Warning>) {
        let mut snapshot = Snapshot::default();
        let mut warnings = Vec::new();
        let mut layout: Option<Layout> = None;
        for (index, raw) in text.split('\n').enumerate() {
            let line_number = index + 1;
            let line = raw.strip_suffix('\r').unwrap_or(raw);
            let trimmed = line.trim();
            if trimmed.is_empty() {
                continue;
            }
            if let Some(comment) = trimmed.strip_prefix('#') {
                if let Some(label) = parse_label(comment) {
                    snapshot.label = Some(label);
                }
                continue;
            }
            let Some(fields) = split_fields(line) else {
                warnings.push(Warning { line: line_number, kind: ParseErrorKind::NoSeparator });
                continue;
            };
            let fields: Vec<&str> = fields.into_iter().map(str::trim).collect();
            if layout.is_none() {
                match Layout::detect(&fields) {
                    Header::None => {}
                    Header::Valid(found) => {
                        layout = Some(found);
                        continue;
                    }
                    Header::Incomplete => {
                        warnings.push(Warning { line: line_number, kind: ParseErrorKind::MissingColumns });
                        continue;
                    }
                }
            }
            let current = layout.unwrap_or_else(|| Layout::default_for(fields.len()));
            match current.read(&fields) {
                Ok(record) => snapshot.records.push(record),
                Err(kind) => warnings.push(Warning { line: line_number, kind }),
            }
        }
        (snapshot, warnings)
    }
}

/// Per-class totals: allocations, bytes and distinct allocation sites.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClassSummary {
    /// Class name.
    pub class: String,
    /// Sum of the allocation counts.
    pub count: u64,
    /// Sum of the shallow bytes.
    pub bytes: u64,
    /// Distinct allocation sites seen for this class.
    pub sites: usize,
}

/// Per-(allocation site, class) totals.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SiteSummary {
    /// Display text of the allocating frame, or `<unknown site>`.
    pub site: String,
    /// Class allocated at that site.
    pub class: String,
    /// Sum of the allocation counts.
    pub count: u64,
    /// Sum of the shallow bytes.
    pub bytes: u64,
}

/// Change of one class between two snapshots.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClassDelta {
    /// Class name.
    pub class: String,
    /// Allocations in the "before" snapshot.
    pub before_count: u64,
    /// Allocations in the "after" snapshot.
    pub after_count: u64,
    /// `after - before`, clamped to `i64`.
    pub count_delta: i64,
    /// Bytes in the "before" snapshot.
    pub before_bytes: u64,
    /// Bytes in the "after" snapshot.
    pub after_bytes: u64,
    /// `after - before`, clamped to `i64`.
    pub bytes_delta: i64,
}

impl ClassDelta {
    /// True when either the byte or the allocation count grew.
    pub fn grew(&self) -> bool {
        self.bytes_delta > 0 || self.count_delta > 0
    }
}

/// Change of one (allocation site, class) pair between two snapshots.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SiteDelta {
    /// Display text of the allocating frame.
    pub site: String,
    /// Class allocated at that site.
    pub class: String,
    /// Allocations in the "before" snapshot.
    pub before_count: u64,
    /// Allocations in the "after" snapshot.
    pub after_count: u64,
    /// `after - before`, clamped to `i64`.
    pub count_delta: i64,
    /// Bytes in the "before" snapshot.
    pub before_bytes: u64,
    /// Bytes in the "after" snapshot.
    pub after_bytes: u64,
    /// `after - before`, clamped to `i64`.
    pub bytes_delta: i64,
}

impl SiteDelta {
    /// True when either the byte or the allocation count grew.
    pub fn grew(&self) -> bool {
        self.bytes_delta > 0 || self.count_delta > 0
    }
}

/// A strict-parse failure: what went wrong and on which 1-based line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParseError {
    /// 1-based line number.
    pub line: usize,
    /// What could not be read.
    pub kind: ParseErrorKind,
}

impl fmt::Display for ParseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "line {}: {}", self.line, self.kind)
    }
}

impl std::error::Error for ParseError {}

/// A row skipped by [`Snapshot::parse_lossy`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Warning {
    /// 1-based line number.
    pub line: usize,
    /// What could not be read.
    pub kind: ParseErrorKind,
}

impl fmt::Display for Warning {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "line {}: {}", self.line, self.kind)
    }
}

/// The reason a line was rejected.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ParseErrorKind {
    /// The line has neither a tab nor a `|` separator.
    NoSeparator,
    /// A header was recognised but lacks class, count or size.
    MissingColumns,
    /// The class cell was empty.
    EmptyClass,
    /// The allocation count was not an unsigned integer.
    BadCount(String),
    /// The shallow size was not an unsigned integer.
    BadSize(String),
    /// The row has fewer columns than the layout needs.
    TooFewColumns {
        /// Columns the layout needs.
        expected: usize,
        /// Columns the row has.
        found: usize,
    },
}

impl fmt::Display for ParseErrorKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NoSeparator => f.write_str("expected a tab or '|' separated row"),
            Self::MissingColumns => f.write_str("header is missing a class, count or size column"),
            Self::EmptyClass => f.write_str("class name is empty"),
            Self::BadCount(raw) => write!(f, "allocation count {raw:?} is not an unsigned integer"),
            Self::BadSize(raw) => write!(f, "shallow size {raw:?} is not an unsigned integer"),
            Self::TooFewColumns { expected, found } => {
                write!(f, "expected at least {expected} columns, found {found}")
            }
        }
    }
}

/// Which header column a cell names.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Class,
    Count,
    Size,
    Stack,
}

/// What the first table line turned out to be.
enum Header {
    None,
    Valid(Layout),
    Incomplete,
}

/// Where each known column sits in a row.
#[derive(Debug, Clone, Copy)]
struct Layout {
    class: Option<usize>,
    count: Option<usize>,
    size: Option<usize>,
    stack: Option<usize>,
}

impl Layout {
    /// The headerless order: class, allocations, size, optional stack.
    fn default_for(columns: usize) -> Self {
        Self {
            class: Some(0),
            count: Some(1),
            size: Some(2),
            stack: if columns > 3 { Some(3) } else { None },
        }
    }

    /// Recognise a header row and map its columns.
    fn detect(fields: &[&str]) -> Header {
        let mut class = None;
        let mut count = None;
        let mut size = None;
        let mut stack = None;
        let mut recognised = false;
        for (index, field) in fields.iter().enumerate() {
            match column_kind(field) {
                Some(Kind::Class) => {
                    recognised = true;
                    if class.is_none() {
                        class = Some(index);
                    }
                }
                Some(Kind::Count) => {
                    recognised = true;
                    if count.is_none() {
                        count = Some(index);
                    }
                }
                Some(Kind::Size) => {
                    recognised = true;
                    if size.is_none() {
                        size = Some(index);
                    }
                }
                Some(Kind::Stack) => {
                    recognised = true;
                    if stack.is_none() {
                        stack = Some(index);
                    }
                }
                None => {}
            }
        }
        if !recognised {
            return Header::None;
        }
        let layout = Layout { class, count, size, stack };
        if layout.class.is_some() && layout.count.is_some() && layout.size.is_some() {
            Header::Valid(layout)
        } else {
            Header::Incomplete
        }
    }

    /// Read one data row with this layout.
    fn read(self, fields: &[&str]) -> Result<AllocationRecord, ParseErrorKind> {
        let (Some(class), Some(count), Some(size)) = (self.class, self.count, self.size) else {
            return Err(ParseErrorKind::MissingColumns);
        };
        let needed = class.max(count).max(size) + 1;
        if fields.len() < needed {
            return Err(ParseErrorKind::TooFewColumns { expected: needed, found: fields.len() });
        }
        let class_text = fields[class];
        if class_text.is_empty() {
            return Err(ParseErrorKind::EmptyClass);
        }
        let count_text = fields[count];
        let count = parse_number(count_text).map_err(|_| ParseErrorKind::BadCount(count_text.to_string()))?;
        let size_text = fields[size];
        let bytes = parse_number(size_text).map_err(|_| ParseErrorKind::BadSize(size_text.to_string()))?;
        let stack = self
            .stack
            .and_then(|index| fields.get(index))
            .map(|text| parse_stack(text))
            .unwrap_or_default();
        Ok(AllocationRecord { class: class_text.to_string(), count, bytes, stack })
    }
}

/// Split a row on its separator. Tabs win when a line has both.
fn split_fields(line: &str) -> Option<Vec<&str>> {
    if line.contains('\t') {
        Some(line.split('\t').collect())
    } else if line.contains('|') {
        Some(line.split('|').collect())
    } else {
        None
    }
}

/// Map a header cell to its column kind, ignoring case and spacing.
fn column_kind(name: &str) -> Option<Kind> {
    let normalized: String = name
        .trim()
        .to_ascii_lowercase()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    match normalized.as_str() {
        "class" | "class name" | "type" => Some(Kind::Class),
        "allocations" | "allocation count" | "count" | "total count" | "instances" => Some(Kind::Count),
        "shallow size" | "shallow size (bytes)" | "size" | "size (bytes)" | "bytes" => Some(Kind::Size),
        "allocation call stack" | "allocation stack" | "call stack" | "stack" | "alloc site"
        | "allocation site" => Some(Kind::Stack),
        _ => None,
    }
}

/// Parse an unsigned decimal integer with optional `,` thousands separators.
fn parse_number(raw: &str) -> Result<u64, ()> {
    let raw = raw.trim();
    if raw.is_empty() {
        return Err(());
    }
    let digits: String = raw.chars().filter(|c| *c != ',').collect();
    if digits.is_empty() || !digits.chars().all(|c| c.is_ascii_digit()) {
        return Err(());
    }
    digits.parse::<u64>().map_err(|_| ())
}

/// Parse a `;` separated call stack, skipping frames that cannot be read.
fn parse_stack(text: &str) -> Vec<StackFrame> {
    text.split(';').filter_map(StackFrame::parse).collect()
}

/// Read a `# label: ...` or `# snapshot: ...` comment.
fn parse_label(comment: &str) -> Option<String> {
    let (head, rest) = comment.split_once(':')?;
    let head = head.trim();
    if head.eq_ignore_ascii_case("label") || head.eq_ignore_ascii_case("snapshot") {
        let rest = rest.trim();
        if !rest.is_empty() {
            return Some(rest.to_string());
        }
    }
    None
}

/// `after - before` as an `i64`, clamped instead of overflowing.
fn delta(before: u64, after: u64) -> i64 {
    let difference = after as i128 - before as i128;
    difference.clamp(i64::MIN as i128, i64::MAX as i128) as i64
}

fn totals_by_class(snapshot: &Snapshot) -> BTreeMap<String, (u64, u64)> {
    snapshot
        .class_summaries()
        .into_iter()
        .map(|summary| (summary.class, (summary.count, summary.bytes)))
        .collect()
}

fn totals_by_site(snapshot: &Snapshot) -> BTreeMap<(String, String), (u64, u64)> {
    snapshot
        .site_summaries()
        .into_iter()
        .map(|summary| ((summary.site, summary.class), (summary.count, summary.bytes)))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = "\
# label: checkout, before\n\
Class name\tAllocations\tShallow size\tAllocation call stack\n\
java.lang.String\t18,432\t737,280\tjava.lang.String.<init>(String.java:302);com.example.checkout.OrderFormatter.format(OrderFormatter.kt:64)\n\
com.example.checkout.CartItem\t1,204\t57,792\tcom.example.checkout.CartItem.<init>(CartItem.kt:18);com.example.checkout.CartRepository.load(CartRepository.kt:91)\n\
com.example.checkout.CartRepository\t96\t15,360\tcom.example.checkout.CartRepository.load(CartRepository.kt:88);com.example.checkout.CheckoutViewModel.refresh(CheckoutViewModel.kt:41)\n\
[B\t512\t1,048,576\tcom.example.network.ImageCache.read(ImageCache.kt:120)\n\
";

    const AFTER: &str = "\
# label: checkout, after\n\
Class name\tAllocations\tShallow size\tAllocation call stack\n\
java.lang.String\t20,000\t800,000\tjava.lang.String.<init>(String.java:302);com.example.checkout.OrderFormatter.format(OrderFormatter.kt:64)\n\
com.example.checkout.CartItem\t2,408\t115,584\tcom.example.checkout.CartItem.<init>(CartItem.kt:18);com.example.checkout.CartRepository.load(CartRepository.kt:91)\n\
com.example.checkout.CartRepository\t96\t15,360\tcom.example.checkout.CartRepository.load(CartRepository.kt:88);com.example.checkout.CheckoutViewModel.refresh(CheckoutViewModel.kt:41)\n\
[B\t900\t1,800,000\tcom.example.network.ImageCache.read(ImageCache.kt:120)\n\
";

    #[test]
    fn parses_a_memory_profiler_table() {
        let snapshot = Snapshot::parse(SAMPLE).expect("sample parses");
        assert_eq!(snapshot.records().len(), 4);
        let first = &snapshot.records()[0];
        assert_eq!(first.class, "java.lang.String");
        assert_eq!(first.count, 18_432);
        assert_eq!(first.bytes, 737_280);
        assert_eq!(first.stack.len(), 2);
        assert_eq!(first.stack[0].class, "java.lang.String");
        assert_eq!(first.stack[0].method, "<init>");
        assert_eq!(first.stack[0].file.as_deref(), Some("String.java"));
        assert_eq!(first.stack[0].line, Some(302));
        assert_eq!(first.stack[1].class, "com.example.checkout.OrderFormatter");
        assert_eq!(
            first.site_label(),
            "java.lang.String.<init>(String.java:302)"
        );
    }

    #[test]
    fn reads_the_snapshot_label_from_comments() {
        let snapshot = Snapshot::parse(SAMPLE).expect("sample parses");
        assert_eq!(snapshot.label(), Some("checkout, before"));
        let (snapshot, warnings) = Snapshot::parse_lossy("# snapshot: launch\n# something else\ncom.example.Foo\t1\t2");
        assert!(warnings.is_empty());
        assert_eq!(snapshot.label(), Some("launch"));
        let (snapshot, _) = Snapshot::parse_lossy("# label:\n# label:   \ncom.example.Foo\t1\t2");
        assert_eq!(snapshot.label(), None);
    }

    #[test]
    fn header_columns_may_be_reordered_and_aliased() {
        let text = "Shallow size (bytes)\tClass name\tTotal count\tAllocation site\n\
                    320\tcom.example.Foo\t10\tcom.example.Foo.make(Foo.kt:7)";
        let snapshot = Snapshot::parse(text).expect("reordered header parses");
        let record = &snapshot.records()[0];
        assert_eq!(record.class, "com.example.Foo");
        assert_eq!(record.count, 10);
        assert_eq!(record.bytes, 320);
        assert_eq!(record.stack.len(), 1);
        assert_eq!(record.stack[0].method, "make");
    }

    #[test]
    fn header_matching_is_case_insensitive() {
        let text = "CLASS NAME\tCOUNT\tSIZE\tSTACK\ncom.example.Foo\t3\t30\tcom.example.Foo.a(Foo.kt:1)";
        let snapshot = Snapshot::parse(text).expect("uppercase header parses");
        assert_eq!(snapshot.records()[0].count, 3);
        assert_eq!(snapshot.records()[0].stack.len(), 1);
    }

    #[test]
    fn without_a_header_the_default_order_applies() {
        let text = "com.example.Foo\t10\t320\ncom.example.Bar\t5\t64\tcom.example.Bar.make(Bar.kt:7)";
        let snapshot = Snapshot::parse(text).expect("headerless rows parse");
        assert_eq!(snapshot.records().len(), 2);
        assert_eq!(snapshot.records()[0].stack, Vec::new());
        assert_eq!(snapshot.records()[1].stack.len(), 1);
    }

    #[test]
    fn pipe_separated_rows_are_supported() {
        let text = "Class name | Allocations | Shallow size | Stack\n\
                    com.example.Foo | 12 | 480 | com.example.Foo.make(Foo.kt:9)";
        let snapshot = Snapshot::parse(text).expect("pipe table parses");
        let record = &snapshot.records()[0];
        assert_eq!(record.class, "com.example.Foo");
        assert_eq!(record.count, 12);
        assert_eq!(record.bytes, 480);
        assert_eq!(record.stack[0].line, Some(9));
    }

    #[test]
    fn crlf_input_parses_the_same_as_lf() {
        let crlf = SAMPLE.replace('\n', "\r\n");
        let from_crlf = Snapshot::parse(&crlf).expect("CRLF parses");
        let from_lf = Snapshot::parse(SAMPLE).expect("LF parses");
        assert_eq!(from_crlf, from_lf);
    }

    #[test]
    fn thousands_separators_are_accepted() {
        let snapshot = Snapshot::parse(SAMPLE).expect("sample parses");
        assert_eq!(snapshot.total_count(), 20_244);
        assert_eq!(snapshot.total_bytes(), 1_859_008);
    }

    #[test]
    fn totals_saturate_instead_of_overflowing() {
        let records = vec![
            AllocationRecord { class: "a.A".into(), count: u64::MAX, bytes: u64::MAX, stack: Vec::new() },
            AllocationRecord { class: "b.B".into(), count: 1, bytes: 1, stack: Vec::new() },
        ];
        let snapshot = Snapshot::from_records(None, records);
        assert_eq!(snapshot.total_count(), u64::MAX);
        assert_eq!(snapshot.total_bytes(), u64::MAX);
    }

    #[test]
    fn class_summaries_aggregate_and_sort_by_bytes() {
        let text = "Class name\tAllocations\tShallow size\tAllocation call stack\n\
                    com.example.Foo\t2\t20\tcom.example.Foo.a(Foo.kt:1)\n\
                    com.example.Foo\t3\t30\tcom.example.Foo.b(Foo.kt:2)\n\
                    com.example.Bar\t1\t100\tcom.example.Bar.c(Bar.kt:3)\n\
                    com.example.Foo\t1\t10\tcom.example.Foo.a(Foo.kt:1)";
        let snapshot = Snapshot::parse(text).expect("aggregation input parses");
        let summaries = snapshot.class_summaries();
        assert_eq!(summaries.len(), 2);
        assert_eq!(summaries[0].class, "com.example.Bar");
        assert_eq!(summaries[0].bytes, 100);
        assert_eq!(summaries[1].class, "com.example.Foo");
        assert_eq!(summaries[1].count, 6);
        assert_eq!(summaries[1].bytes, 60);
        assert_eq!(summaries[1].sites, 2);
    }

    #[test]
    fn site_summaries_group_by_site_and_class() {
        let text = "Class name\tAllocations\tShallow size\tAllocation call stack\n\
                    com.example.Foo\t2\t20\tcom.example.Foo.a(Foo.kt:1)\n\
                    com.example.Foo\t3\t30\tcom.example.Foo.a(Foo.kt:1)\n\
                    com.example.Bar\t4\t40\tcom.example.Foo.a(Foo.kt:1)";
        let snapshot = Snapshot::parse(text).expect("site input parses");
        let sites = snapshot.site_summaries();
        assert_eq!(sites.len(), 2);
        let foo = sites.iter().find(|site| site.class == "com.example.Foo").expect("Foo site");
        assert_eq!(foo.site, "com.example.Foo.a(Foo.kt:1)");
        assert_eq!(foo.count, 5);
        assert_eq!(foo.bytes, 50);
        let bar = sites.iter().find(|site| site.class == "com.example.Bar").expect("Bar site");
        assert_eq!(bar.count, 4);
    }

    #[test]
    fn records_without_a_stack_get_an_unknown_site() {
        let snapshot = Snapshot::parse("com.example.Foo\t3\t30").expect("row parses");
        assert_eq!(snapshot.records()[0].site_label(), "<unknown site>");
        let sites = snapshot.site_summaries();
        assert_eq!(sites[0].site, "<unknown site>");
        assert_eq!(sites[0].class, "com.example.Foo");
    }

    #[test]
    fn filtering_by_class_is_ascii_case_insensitive() {
        let snapshot = Snapshot::parse(SAMPLE).expect("sample parses");
        let filtered = snapshot.class_containing("CART");
        assert_eq!(filtered.records().len(), 2);
        assert!(filtered.records().iter().all(|record| record.class.contains("Cart")));
        assert_eq!(filtered.label(), Some("checkout, before"));
        assert!(snapshot.class_containing("nothing-like-this").is_empty());
    }

    #[test]
    fn diff_classes_reports_growth() {
        let before = Snapshot::parse(SAMPLE).expect("before parses");
        let after = Snapshot::parse(AFTER).expect("after parses");
        let deltas = before.diff_classes(&after);
        assert_eq!(deltas.len(), 4);
        assert_eq!(deltas[0].class, "[B");
        assert_eq!(deltas[0].bytes_delta, 751_424);
        assert_eq!(deltas[0].count_delta, 388);
        assert!(deltas[0].grew());
        let string = deltas.iter().find(|delta| delta.class == "java.lang.String").expect("String delta");
        assert_eq!(string.count_delta, 1_568);
        assert_eq!(string.bytes_delta, 62_720);
        let repo = deltas.iter().find(|delta| delta.class == "com.example.checkout.CartRepository").expect("repo delta");
        assert_eq!(repo.bytes_delta, 0);
        assert!(!repo.grew());
        // A class only in the new snapshot is compared against zero.
        let new_class = Snapshot::from_records(None, vec![AllocationRecord { class: "com.example.New".into(), count: 5, bytes: 50, stack: Vec::new() }]);
        let deltas = Snapshot::default().diff_classes(&new_class);
        assert_eq!(deltas[0].class, "com.example.New");
        assert_eq!(deltas[0].before_count, 0);
        assert_eq!(deltas[0].count_delta, 5);
    }

    #[test]
    fn diff_sites_reports_growth() {
        let before = Snapshot::parse(SAMPLE).expect("before parses");
        let after = Snapshot::parse(AFTER).expect("after parses");
        let deltas = before.diff_sites(&after);
        let item = deltas
            .iter()
            .find(|delta| delta.site == "com.example.checkout.CartItem.<init>(CartItem.kt:18)" && delta.class == "com.example.checkout.CartItem")
            .expect("CartItem site delta");
        assert_eq!(item.count_delta, 1_204);
        assert_eq!(item.bytes_delta, 57_792);
        assert!(item.grew());
        assert_eq!(deltas[0].class, "[B");
    }

    #[test]
    fn delta_clamps_at_i64_bounds() {
        assert_eq!(delta(10, 4), -6);
        assert_eq!(delta(4, 10), 6);
        assert_eq!(delta(7, 7), 0);
        assert_eq!(delta(0, u64::MAX), i64::MAX);
        assert_eq!(delta(u64::MAX, 0), i64::MIN);
    }

    #[test]
    fn frames_parse_class_method_and_location() {
        let frame = StackFrame::parse("com.example.repo.UserRepo.load(UserRepo.kt:41)").expect("frame parses");
        assert_eq!(frame.class, "com.example.repo.UserRepo");
        assert_eq!(frame.method, "load");
        assert_eq!(frame.file.as_deref(), Some("UserRepo.kt"));
        assert_eq!(frame.line, Some(41));
        assert_eq!(frame.location().as_deref(), Some("UserRepo.kt:41"));

        let windows = StackFrame::parse(r"com.example.Foo.bar(C:\work\Foo.kt:12)").expect("windows path parses");
        assert_eq!(windows.file.as_deref(), Some(r"C:\work\Foo.kt"));
        assert_eq!(windows.line, Some(12));
    }

    #[test]
    fn frames_tolerate_missing_locations_and_classes() {
        let native = StackFrame::parse("nativePollOnce").expect("native frame parses");
        assert_eq!(native.class, "");
        assert_eq!(native.method, "nativePollOnce");
        assert_eq!(native.location(), None);

        let no_line = StackFrame::parse("com.example.Foo.bar(Foo.kt)").expect("file-only frame parses");
        assert_eq!(no_line.file.as_deref(), Some("Foo.kt"));
        assert_eq!(no_line.line, None);

        assert!(StackFrame::parse("").is_none());
        assert!(StackFrame::parse("   ").is_none());
        assert!(StackFrame::parse("(Foo.kt:1)").is_none());
    }

    #[test]
    fn frame_display_round_trips() {
        let cases = [
            "com.example.Foo.bar(Foo.kt:12)",
            r"com.example.Foo.bar(C:\work\Foo.kt:12)",
            "com.example.Foo.bar(Foo.kt)",
            "nativePollOnce",
        ];
        for text in cases {
            let frame = StackFrame::parse(text).expect("frame parses");
            assert_eq!(frame.to_string(), text);
        }
    }

    #[test]
    fn malformed_count_is_an_error_with_its_line() {
        let error = Snapshot::parse("Class name\tAllocations\tShallow size\ncom.example.Foo\tenough\t100").expect_err("bad count fails");
        assert_eq!(error.line, 2);
        assert_eq!(error.kind, ParseErrorKind::BadCount("enough".into()));
        assert!(error.to_string().contains("line 2"));
    }

    #[test]
    fn malformed_size_is_an_error() {
        let error = Snapshot::parse("Class name\tAllocations\tShallow size\ncom.example.Foo\t10\tlots").expect_err("bad size fails");
        assert_eq!(error.kind, ParseErrorKind::BadSize("lots".into()));
        let negative = Snapshot::parse("com.example.Foo\t10\t-5").expect_err("negative size fails");
        assert_eq!(negative.kind, ParseErrorKind::BadSize("-5".into()));
    }

    #[test]
    fn empty_class_is_an_error() {
        let error = Snapshot::parse("Class name\tAllocations\tShallow size\n\t10\t100").expect_err("empty class fails");
        assert_eq!(error.kind, ParseErrorKind::EmptyClass);
    }

    #[test]
    fn too_few_columns_is_an_error() {
        let error = Snapshot::parse("Class name\tAllocations\tShallow size\ncom.example.Foo\t10").expect_err("short row fails");
        assert_eq!(error.kind, ParseErrorKind::TooFewColumns { expected: 3, found: 2 });
    }

    #[test]
    fn incomplete_header_is_an_error() {
        let error = Snapshot::parse("Class name\tAllocations\ncom.example.Foo\t10\t100").expect_err("incomplete header fails");
        assert_eq!(error.line, 1);
        assert_eq!(error.kind, ParseErrorKind::MissingColumns);
    }

    #[test]
    fn missing_separator_is_an_error() {
        let error = Snapshot::parse("com.example.Foo 10 100").expect_err("space separated row fails");
        assert_eq!(error.kind, ParseErrorKind::NoSeparator);
    }

    #[test]
    fn overflowing_number_is_an_error() {
        let error = Snapshot::parse("com.example.Foo\t99999999999999999999999999\t1").expect_err("overflow fails");
        assert!(matches!(error.kind, ParseErrorKind::BadCount(_)));
    }

    #[test]
    fn lossy_parsing_keeps_good_rows_and_reports_bad_ones() {
        let text = "Class name\tAllocations\tShallow size\n\
                    com.example.Foo\t10\t100\n\
                    com.example.Bad\tten\t100\n\
                    com.example.AlsoBad\t5\t-1\n\
                    com.example.Bar\t7\t70";
        let (snapshot, warnings) = Snapshot::parse_lossy(text);
        assert_eq!(snapshot.records().len(), 2);
        assert_eq!(snapshot.records()[0].class, "com.example.Foo");
        assert_eq!(snapshot.records()[1].class, "com.example.Bar");
        assert_eq!(warnings.len(), 2);
        assert_eq!(warnings[0].line, 3);
        assert_eq!(warnings[1].line, 4);
        assert!(warnings[0].to_string().starts_with("line 3:"));
    }

    #[test]
    fn empty_input_is_an_empty_snapshot() {
        let snapshot = Snapshot::parse("").expect("empty input parses");
        assert!(snapshot.is_empty());
        assert_eq!(snapshot.label(), None);
        assert_eq!(snapshot.total_count(), 0);
        assert_eq!(snapshot.total_bytes(), 0);
        assert!(snapshot.class_summaries().is_empty());
        assert!(snapshot.site_summaries().is_empty());
    }

    #[test]
    fn unicode_and_long_lines_parse() {
        let long_class = "x".repeat(4_096);
        let text = format!("{long_class}\t3\t30\ncom.exämple.Föö\t2\t20");
        let snapshot = Snapshot::parse(&text).expect("unicode and long class parse");
        assert_eq!(snapshot.records().len(), 2);
        assert_eq!(snapshot.records()[1].class, "com.exämple.Föö");
        let filtered = snapshot.class_containing("föö");
        assert_eq!(filtered.records().len(), 1);
    }

    #[test]
    fn arbitrary_input_never_panics() {
        let nasty = [
            "",
            "\n\n\n",
            "\t\t\t",
            "|",
            "|||",
            "#",
            "# label:",
            "com.example.Foo\t1\t2\t(((((",
            "a\tb\tc\td",
            "\r\n\r\n",
            "日本語\t1\t2",
            "Class name\tAllocations\tShallow size\tStack",
            "com.example.Foo\t18446744073709551615\t18446744073709551615",
            "com.example.Foo\t18446744073709551616\t1",
            "com.example.Foo\t1,2,3\t4,5",
            "\u{0}\u{1}\u{2}\t3\t4",
            ";;;com.example.A.b(F.kt:1);;;",
            "com.example.Foo\t1\t2\textra\textra",
        ];
        for text in nasty {
            let _ = Snapshot::parse(text);
            let _ = Snapshot::parse_lossy(text);
            let _ = StackFrame::parse(text);
        }
        let long = format!("{}\t1\t2", "a".repeat(100_000));
        let _ = Snapshot::parse(&long);
    }
}
