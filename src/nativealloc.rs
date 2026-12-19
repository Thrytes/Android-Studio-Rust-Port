//! Native allocation profiling for the Memory Profiler (catalog RS-246).
//!
//! The native memory profiler samples allocations made outside the Java heap
//! (`malloc`/`new` in the app's own `.so` files, the graphics driver, the
//! runtime) and shows where the bytes went. This module is the headless half
//! of that view: it parses a native allocation dump, symbolizes every raw
//! address against a module symbol table, aggregates the samples into stacks
//! and per-frame totals, and compares two recordings so a workload can be
//! judged by what grew.
//!
//! # Input format
//!
//! A dump is UTF-8 text with LF or CRLF line endings. Blank lines are ignored.
//!
//! ```text
//! # label: checkout, after scrolling
//! # symbol: libfoo.so 0x1000 0x1fff Java_com_example_Parser_parse
//! # symbol: libfoo.so 0x2000 0x2fff operator new(unsigned long)
//! # symbol: libbar.so 0x800 0x8ff draw_frame
//! 4096 2 libfoo.so+0x1200 libfoo.so+0x2340 libbar.so+0x880
//! 512 8 libfoo.so+0x1210 libbar.so+0x884
//! ```
//!
//! ## Directives
//!
//! A line starting with `#` is a comment unless it starts with one of these
//! directives (keyword lowercase, value trimmed):
//!
//! * `# label: <text>` names the recording; the last one wins.
//! * `# symbol: <module> <start> <end> <name...>` adds one symbol range to the
//!   symbol table. `start` and `end` are hexadecimal (optional `0x` prefix)
//!   and the range is half-open, `[start, end)`, so two adjacent ranges share
//!   a boundary without overlapping. The name is the rest of the line, with
//!   runs of whitespace collapsed to one space, so C++ names such as
//!   `operator new(unsigned long)` survive.
//!
//! ## Samples
//!
//! Every other line is one sampled allocation:
//!
//! ```text
//! <bytes> <count> <frame> [<frame> ...]
//! ```
//!
//! * `bytes` is the sampled size in bytes and `count` the number of
//!   allocations it stands for - both unsigned decimal integers.
//! * Fields are separated by whitespace (spaces or tabs).
//! * A frame is `<module>+<offset>`: the module (a library or executable file
//!   name, no whitespace) and the offset into it as hexadecimal, `0x` prefix
//!   optional. The last `+` separates the two, so a module name may itself
//!   contain `+`.
//! * Frames are leaf first: the first frame is the allocation site, each
//!   following frame is its caller. At least one frame is required.
//!
//! A malformed line is reported as a [`ParseIssue`] with its 1-based line
//! number and skipped; the rest of the dump still parses. No input, however
//! malformed, can panic.
//!
//! # Aggregation
//!
//! [`Profile::build`] resolves every frame with the [`SymbolTable`] and keys a
//! stack by the *symbols*, not by the raw offsets: two sampled addresses inside
//! one function are the same allocation site. A resolved frame is identified
//! by `(module, symbol)`; an unresolved one by `(module, offset)`, so unknown
//! addresses stay distinct instead of collapsing together. The stack keeps the
//! offsets of the first sample that produced it.
//!
//! [`Profile::stacks`] is sorted by bytes descending. [`Profile::frames`]
//! reports inclusive totals (bytes of every stack the frame appears in, once
//! per stack even for recursion) and exclusive totals (bytes allocated in that
//! frame itself, i.e. where it is the leaf). Sums saturate instead of
//! overflowing.
//!
//! [`compare`] joins two profiles on the symbolized stack and reports signed
//! deltas: a stack absent from one side is compared against zero, so a new
//! leak shows up as growth.

use std::collections::BTreeMap;
use std::fmt;

/// One raw frame of a native backtrace: a module and an offset into it.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Frame {
    /// Module file name (`libfoo.so`), never empty.
    pub module: String,
    /// Offset into the module's address space.
    pub offset: u64,
}

impl Frame {
    /// Parse `libfoo.so+0x1200`.
    ///
    /// The offset is hexadecimal with an optional `0x` prefix. The last `+`
    /// separates module and offset, so `libc++_shared.so+1a2c` keeps its
    /// module intact. Returns `None` for empty text, a missing `+`, an empty
    /// module or an offset that is not hexadecimal.
    pub fn parse(text: &str) -> Option<Self> {
        let (module, offset) = text.trim().rsplit_once('+')?;
        if module.is_empty() {
            return None;
        }
        Some(Self { module: module.to_string(), offset: parse_hex(offset).ok()? })
    }

    /// The text form `module+0xoffset`, which parses back to the same frame.
    pub fn text(&self) -> String {
        format!("{}+0x{:x}", self.module, self.offset)
    }
}

impl fmt::Display for Frame {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}+0x{:x}", self.module, self.offset)
    }
}

/// One sampled allocation: its size, how many allocations it stands for, and
/// the stack that produced it, leaf first.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Sample {
    /// Sampled size in bytes.
    pub bytes: u64,
    /// Number of allocations the sample stands for.
    pub count: u64,
    /// Allocation site first, then its callers. Never empty.
    pub stack: Vec<Frame>,
}

impl Sample {
    /// Build a sample. The stack is kept as given; an empty stack is accepted
    /// here but a parsed dump never produces one.
    pub fn new(bytes: u64, count: u64, stack: Vec<Frame>) -> Self {
        Self { bytes, count, stack }
    }
}

/// A parsed recording: an optional label and the sampled allocations.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Recording {
    /// `# label:` text, when the dump had one.
    pub label: Option<String>,
    /// Samples in file order.
    pub samples: Vec<Sample>,
}

impl Recording {
    /// An empty recording with an optional label.
    pub fn new(label: Option<String>) -> Self {
        Self { label, samples: Vec::new() }
    }

    /// Append one sample.
    pub fn push(&mut self, sample: Sample) {
        self.samples.push(sample);
    }
}

/// One symbol range inside a module: the half-open address range
/// `[start, end)` maps to `name`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Symbol {
    /// Module the range belongs to.
    pub module: String,
    /// First address covered (inclusive).
    pub start: u64,
    /// First address after the range (exclusive).
    pub end: u64,
    /// Function name, e.g. `operator new(unsigned long)`.
    pub name: String,
}

impl Symbol {
    /// Build a symbol range. The range is kept as given; [`SymbolTable::add`]
    /// rejects empty or inverted ranges.
    pub fn new(module: impl Into<String>, start: u64, end: u64, name: impl Into<String>) -> Self {
        Self { module: module.into(), start, end, name: name.into() }
    }

    /// Does the half-open range contain `offset`?
    pub fn contains(&self, offset: u64) -> bool {
        self.start <= offset && offset < self.end
    }
}

/// Symbol ranges per module, kept sorted by start address.
#[derive(Debug, Clone, Default)]
pub struct SymbolTable {
    modules: BTreeMap<String, Vec<Symbol>>,
}

impl SymbolTable {
    /// An empty table.
    pub fn new() -> Self {
        Self::default()
    }

    /// Add one range. Returns `false` (and stores nothing) when the module is
    /// empty or the range is empty/inverted (`end <= start`).
    ///
    /// Ranges may be added in any order. Overlapping ranges are allowed and
    /// the range with the greatest start resolves first.
    pub fn add(&mut self, symbol: Symbol) -> bool {
        if symbol.module.is_empty() || symbol.end <= symbol.start {
            return false;
        }
        let ranges = self.modules.entry(symbol.module.clone()).or_default();
        let position = ranges.partition_point(|existing| existing.start <= symbol.start);
        ranges.insert(position, symbol);
        true
    }

    /// The symbol covering `offset` in `module`, if any.
    ///
    /// The lookup is a binary search over the sorted starts, so a module with
    /// thousands of symbols costs `O(log n)`.
    pub fn resolve(&self, module: &str, offset: u64) -> Option<&str> {
        let ranges = self.modules.get(module)?;
        let index = ranges.partition_point(|symbol| symbol.start <= offset);
        if index == 0 {
            return None;
        }
        let symbol = &ranges[index - 1];
        if offset < symbol.end { Some(symbol.name.as_str()) } else { None }
    }

    /// The ranges of one module, sorted by start address.
    pub fn module_symbols(&self, module: &str) -> &[Symbol] {
        self.modules.get(module).map(Vec::as_slice).unwrap_or(&[])
    }

    /// Number of stored ranges.
    pub fn len(&self) -> usize {
        self.modules.values().map(Vec::len).sum()
    }

    /// Is the table empty?
    pub fn is_empty(&self) -> bool {
        self.modules.values().all(Vec::is_empty)
    }
}

/// One diagnostic from parsing: a skipped line and why.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParseIssue {
    /// 1-based line number in the dump.
    pub line: usize,
    /// Human-readable reason.
    pub message: String,
}

impl fmt::Display for ParseIssue {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "line {}: {}", self.line, self.message)
    }
}

/// Everything a dump contains: the recording, the symbol table and every
/// skipped line.
#[derive(Debug, Clone, Default)]
pub struct Dump {
    /// Parsed samples and label.
    pub recording: Recording,
    /// Parsed symbol ranges.
    pub symbols: SymbolTable,
    /// Malformed lines, in file order.
    pub issues: Vec<ParseIssue>,
}

impl Dump {
    /// Build the symbolized profile for this dump.
    pub fn profile(&self) -> Profile {
        Profile::build(&self.recording, &self.symbols)
    }
}

/// Parse a native allocation dump. See the module documentation for the
/// format. Malformed lines become [`ParseIssue`]s; this function never fails
/// as a whole and never panics.
pub fn parse_dump(text: &str) -> Dump {
    let mut dump = Dump::default();
    for (index, raw) in text.lines().enumerate() {
        let line_number = index + 1;
        let line = raw.trim();
        if line.is_empty() {
            continue;
        }
        if let Some(comment) = line.strip_prefix('#') {
            parse_directive(comment.trim(), &mut dump, line_number);
            continue;
        }
        match parse_sample(line) {
            Ok(sample) => dump.recording.push(sample),
            Err(message) => dump.issues.push(ParseIssue { line: line_number, message }),
        }
    }
    dump
}

/// Handle one `#` line: a directive or a plain comment.
fn parse_directive(comment: &str, dump: &mut Dump, line_number: usize) {
    if let Some(value) = comment.strip_prefix("label:") {
        let value = value.trim();
        if value.is_empty() {
            dump.issues.push(ParseIssue { line: line_number, message: "empty label".to_string() });
        } else {
            dump.recording.label = Some(value.to_string());
        }
    } else if let Some(value) = comment.strip_prefix("symbol:") {
        match parse_symbol(value.trim()) {
            Ok(symbol) => {
                if !dump.symbols.add(symbol) {
                    dump.issues.push(ParseIssue {
                        line: line_number,
                        message: "symbol range is empty or inverted".to_string(),
                    });
                }
            }
            Err(message) => dump.issues.push(ParseIssue { line: line_number, message }),
        }
    }
    // Any other `#` line is a plain comment.
}

/// Parse the payload of a `# symbol:` directive.
fn parse_symbol(text: &str) -> Result<Symbol, String> {
    let parts: Vec<&str> = text.split_whitespace().collect();
    if parts.len() < 4 {
        return Err("expected `# symbol: <module> <start> <end> <name>`".to_string());
    }
    let start = parse_hex(parts[1])?;
    let end = parse_hex(parts[2])?;
    let name = parts[3..].join(" ");
    Ok(Symbol::new(parts[0], start, end, name))
}

/// Parse one sample line.
fn parse_sample(line: &str) -> Result<Sample, String> {
    let mut fields = line.split_whitespace();
    let bytes_text = fields.next().ok_or_else(|| "empty sample".to_string())?;
    let count_text = fields.next().ok_or_else(|| format!("sample `{bytes_text}` has no count"))?;
    let bytes = parse_decimal(bytes_text).map_err(|message| format!("bytes: {message}"))?;
    let count = parse_decimal(count_text).map_err(|message| format!("count: {message}"))?;
    let stack: Vec<Frame> = fields
        .enumerate()
        .map(|(index, text)| {
            Frame::parse(text).ok_or_else(|| format!("frame {} `{text}` is not `<module>+<offset>`", index + 1))
        })
        .collect::<Result<_, _>>()?;
    if stack.is_empty() {
        return Err("sample has no stack frames".to_string());
    }
    Ok(Sample::new(bytes, count, stack))
}

/// Unsigned decimal integer.
fn parse_decimal(text: &str) -> Result<u64, String> {
    text.parse::<u64>().map_err(|_| format!("`{text}` is not an unsigned integer"))
}

/// Hexadecimal integer with an optional `0x`/`0X` prefix.
fn parse_hex(text: &str) -> Result<u64, String> {
    let digits = text.strip_prefix("0x").or_else(|| text.strip_prefix("0X")).unwrap_or(text);
    if digits.is_empty() {
        return Err(format!("`{text}` is not a hexadecimal number"));
    }
    u64::from_str_radix(digits, 16).map_err(|_| format!("`{text}` is not a hexadecimal number"))
}

/// One frame after symbolization.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ResolvedFrame {
    /// Module the address belongs to.
    pub module: String,
    /// Offset that was sampled.
    pub offset: u64,
    /// Function name from the symbol table, `None` when the address is unknown.
    pub symbol: Option<String>,
}

impl ResolvedFrame {
    /// Best available name: the symbol, or `module!0xoffset` when unresolved.
    pub fn name(&self) -> String {
        match &self.symbol {
            Some(symbol) => symbol.clone(),
            None => format!("{}!0x{:x}", self.module, self.offset),
        }
    }

    /// Identity used for aggregation: `(module, symbol)` when resolved,
    /// `(module, offset)` otherwise.
    fn key(&self) -> (String, String) {
        (self.module.clone(), self.symbol.clone().unwrap_or_else(|| format!("0x{:x}", self.offset)))
    }
}

impl fmt::Display for ResolvedFrame {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.symbol {
            Some(symbol) => write!(f, "{}!{symbol}", self.module),
            None => write!(f, "{}!0x{:x}", self.module, self.offset),
        }
    }
}

/// Aggregated samples that share one symbolized stack.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StackTotal {
    /// Frames, leaf first, as first observed.
    pub stack: Vec<ResolvedFrame>,
    /// Total sampled bytes.
    pub bytes: u64,
    /// Total allocations represented.
    pub allocations: u64,
}

impl StackTotal {
    /// Frames joined with `; ` for display and as a stable sort key.
    pub fn text(&self) -> String {
        let frames: Vec<String> = self.stack.iter().map(ResolvedFrame::name).collect();
        frames.join("; ")
    }
}

/// Per-frame totals across a profile.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FrameTotal {
    /// The frame, as first observed.
    pub frame: ResolvedFrame,
    /// Bytes of every stack the frame appears in, counted once per stack.
    pub inclusive_bytes: u64,
    /// Bytes allocated directly in this frame (it is the leaf).
    pub exclusive_bytes: u64,
    /// Allocations of every stack the frame appears in.
    pub inclusive_allocations: u64,
    /// Allocations whose leaf is this frame.
    pub exclusive_allocations: u64,
}

/// A symbolized recording with aggregated stacks and frame totals.
#[derive(Debug, Clone, Default)]
pub struct Profile {
    label: Option<String>,
    total_bytes: u64,
    total_allocations: u64,
    unresolved_bytes: u64,
    stacks: Vec<StackTotal>,
    frames: Vec<FrameTotal>,
}

impl Profile {
    /// Symbolize `recording` with `symbols` and aggregate it.
    ///
    /// Stacks are grouped by symbolized identity (see the module docs) and
    /// sorted by bytes descending, then by text for a stable order. Frame
    /// totals are sorted by inclusive bytes descending, then by text.
    pub fn build(recording: &Recording, symbols: &SymbolTable) -> Self {
        let mut stacks: BTreeMap<Vec<(String, String)>, StackTotal> = BTreeMap::new();
        let mut frames: BTreeMap<(String, String), FrameTotal> = BTreeMap::new();
        let mut total_bytes = 0u64;
        let mut total_allocations = 0u64;
        let mut unresolved_bytes = 0u64;

        for sample in &recording.samples {
            let resolved: Vec<ResolvedFrame> = sample
                .stack
                .iter()
                .map(|frame| ResolvedFrame {
                    module: frame.module.clone(),
                    offset: frame.offset,
                    symbol: symbols.resolve(&frame.module, frame.offset).map(str::to_string),
                })
                .collect();
            if resolved.iter().any(|frame| frame.symbol.is_none()) {
                unresolved_bytes = unresolved_bytes.saturating_add(sample.bytes);
            }

            total_bytes = total_bytes.saturating_add(sample.bytes);
            total_allocations = total_allocations.saturating_add(sample.count);

            let key: Vec<(String, String)> = resolved.iter().map(ResolvedFrame::key).collect();
            let entry = stacks.entry(key.clone()).or_insert_with(|| StackTotal {
                stack: resolved.clone(),
                bytes: 0,
                allocations: 0,
            });
            entry.bytes = entry.bytes.saturating_add(sample.bytes);
            entry.allocations = entry.allocations.saturating_add(sample.count);

            // Inclusive: every distinct frame of the stack, once - a recursive
            // frame must not count its bytes twice.
            let mut seen: Vec<(String, String)> = Vec::new();
            for frame in &resolved {
                let key = frame.key();
                if seen.contains(&key) {
                    continue;
                }
                seen.push(key.clone());
                let total = frames.entry(key).or_insert_with(|| FrameTotal {
                    frame: frame.clone(),
                    inclusive_bytes: 0,
                    exclusive_bytes: 0,
                    inclusive_allocations: 0,
                    exclusive_allocations: 0,
                });
                total.inclusive_bytes = total.inclusive_bytes.saturating_add(sample.bytes);
                total.inclusive_allocations = total.inclusive_allocations.saturating_add(sample.count);
            }
            // Exclusive: only the leaf, i.e. the allocation site itself.
            if let (Some(leaf), Some(total)) = (resolved.first(), frames.get_mut(&key[0])) {
                let _ = leaf;
                total.exclusive_bytes = total.exclusive_bytes.saturating_add(sample.bytes);
                total.exclusive_allocations =
                    total.exclusive_allocations.saturating_add(sample.count);
            }
        }

        let mut stacks: Vec<StackTotal> = stacks.into_values().collect();
        stacks.sort_by(|a, b| b.bytes.cmp(&a.bytes).then_with(|| a.text().cmp(&b.text())));

        let mut frames: Vec<FrameTotal> = frames.into_values().collect();
        frames.sort_by(|a, b| {
            b.inclusive_bytes
                .cmp(&a.inclusive_bytes)
                .then_with(|| a.frame.cmp(&b.frame))
        });

        Self {
            label: recording.label.clone(),
            total_bytes,
            total_allocations,
            unresolved_bytes,
            stacks,
            frames,
        }
    }

    /// Recording label, when there was one.
    pub fn label(&self) -> Option<&str> {
        self.label.as_deref()
    }

    /// Total sampled bytes.
    pub fn total_bytes(&self) -> u64 {
        self.total_bytes
    }

    /// Total allocations represented by the samples.
    pub fn total_allocations(&self) -> u64 {
        self.total_allocations
    }

    /// Bytes of samples with at least one unresolved frame.
    pub fn unresolved_bytes(&self) -> u64 {
        self.unresolved_bytes
    }

    /// Aggregated stacks, biggest first.
    pub fn stacks(&self) -> &[StackTotal] {
        &self.stacks
    }

    /// Per-frame totals, biggest inclusive first.
    pub fn frames(&self) -> &[FrameTotal] {
        &self.frames
    }

    /// The first `limit` stacks, biggest first.
    pub fn top_stacks(&self, limit: usize) -> &[StackTotal] {
        &self.stacks[..limit.min(self.stacks.len())]
    }

    /// Sampled bytes per module, attributing each stack to its leaf (the
    /// module that actually allocated), sorted by bytes descending then name.
    pub fn module_bytes(&self) -> Vec<(String, u64)> {
        let mut totals: BTreeMap<String, u64> = BTreeMap::new();
        for stack in &self.stacks {
            if let Some(leaf) = stack.stack.first() {
                let entry = totals.entry(leaf.module.clone()).or_insert(0);
                *entry = entry.saturating_add(stack.bytes);
            }
        }
        let mut rows: Vec<(String, u64)> = totals.into_iter().collect();
        rows.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
        rows
    }
}

/// One stack's change between two profiles.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StackDelta {
    /// Frames of the stack, from the later profile when it exists, otherwise
    /// from the earlier one.
    pub stack: Vec<ResolvedFrame>,
    /// Bytes before.
    pub before_bytes: u64,
    /// Bytes after.
    pub after_bytes: u64,
    /// Allocations before.
    pub before_allocations: u64,
    /// Allocations after.
    pub after_allocations: u64,
}

impl StackDelta {
    /// Signed byte change, clamped to `i64`.
    pub fn delta_bytes(&self) -> i64 {
        signed_delta(self.before_bytes, self.after_bytes)
    }

    /// Signed allocation change, clamped to `i64`.
    pub fn delta_allocations(&self) -> i64 {
        signed_delta(self.before_allocations, self.after_allocations)
    }

    /// Did the stack grow?
    pub fn is_growth(&self) -> bool {
        self.after_bytes > self.before_bytes
    }
}

/// Compare two profiles stack by stack.
///
/// Stacks present in only one profile are compared against zero. The result
/// is sorted by byte delta descending (growth first, biggest first), then by
/// stack text, so a leak is the first row and a freed stack has a negative
/// delta.
pub fn compare(before: &Profile, after: &Profile) -> Vec<StackDelta> {
    let index = |profile: &Profile| -> BTreeMap<Vec<(String, String)>, StackTotal> {
        profile
            .stacks()
            .iter()
            .map(|stack| {
                let key: Vec<(String, String)> = stack.stack.iter().map(ResolvedFrame::key).collect();
                (key, stack.clone())
            })
            .collect()
    };
    let before_stacks = index(before);
    let after_stacks = index(after);

    let mut keys: Vec<Vec<(String, String)>> = before_stacks.keys().cloned().collect();
    for key in after_stacks.keys() {
        if !before_stacks.contains_key(key) {
            keys.push(key.clone());
        }
    }

    let mut deltas: Vec<StackDelta> = keys
        .into_iter()
        .map(|key| {
            let old = before_stacks.get(&key);
            let new = after_stacks.get(&key);
            StackDelta {
                stack: new.or(old).map(|stack| stack.stack.clone()).unwrap_or_default(),
                before_bytes: old.map(|stack| stack.bytes).unwrap_or(0),
                after_bytes: new.map(|stack| stack.bytes).unwrap_or(0),
                before_allocations: old.map(|stack| stack.allocations).unwrap_or(0),
                after_allocations: new.map(|stack| stack.allocations).unwrap_or(0),
            }
        })
        .collect();

    deltas.sort_by(|a, b| {
        b.delta_bytes()
            .cmp(&a.delta_bytes())
            .then_with(|| stack_text(&a.stack).cmp(&stack_text(&b.stack)))
    });
    deltas
}

/// Text of a resolved stack, used as a stable tie-break.
fn stack_text(stack: &[ResolvedFrame]) -> String {
    let frames: Vec<String> = stack.iter().map(ResolvedFrame::name).collect();
    frames.join("; ")
}

/// `after - before` as `i64`, clamped instead of wrapping.
fn signed_delta(before: u64, after: u64) -> i64 {
    let delta = i128::from(after) - i128::from(before);
    delta.clamp(i128::from(i64::MIN), i128::from(i64::MAX)) as i64
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(module: &str, offset: u64) -> Frame {
        Frame { module: module.to_string(), offset }
    }

    fn sample(bytes: u64, count: u64, stack: Vec<Frame>) -> Sample {
        Sample::new(bytes, count, stack)
    }

    fn recording(samples: Vec<Sample>) -> Recording {
        Recording { label: None, samples }
    }

    fn symbols(ranges: &[(&str, u64, u64, &str)]) -> SymbolTable {
        let mut table = SymbolTable::new();
        for (module, start, end, name) in ranges {
            assert!(table.add(Symbol::new(*module, *start, *end, *name)));
        }
        table
    }

    // ---- frames -----------------------------------------------------------

    #[test]
    fn frame_parses_module_and_hex_offset() {
        assert_eq!(Frame::parse("libfoo.so+0x1200"), Some(frame("libfoo.so", 0x1200)));
    }

    #[test]
    fn frame_accepts_offset_without_prefix() {
        assert_eq!(Frame::parse("libfoo.so+1a2c"), Some(frame("libfoo.so", 0x1a2c)));
    }

    #[test]
    fn frame_splits_on_the_last_plus() {
        assert_eq!(Frame::parse("libc++_shared.so+10"), Some(frame("libc++_shared.so", 0x10)));
    }

    #[test]
    fn frame_rejects_malformed_text() {
        for text in ["", "libfoo.so", "+0x10", "libfoo.so+", "libfoo.so+zz", "libfoo.so+0x"] {
            assert_eq!(Frame::parse(text), None, "{text}");
        }
    }

    #[test]
    fn frame_text_round_trips() {
        let parsed = Frame::parse("libfoo.so+0x1F").unwrap();
        assert_eq!(parsed.text(), "libfoo.so+0x1f");
        assert_eq!(Frame::parse(&parsed.text()), Some(parsed));
    }

    // ---- parsing ----------------------------------------------------------

    #[test]
    fn parse_dump_reads_label_and_samples() {
        let dump = parse_dump(
            "# label: checkout\n4096 2 libfoo.so+0x1200 libbar.so+0x880\n512 8 libfoo.so+0x1210\n",
        );
        assert!(dump.issues.is_empty(), "{:?}", dump.issues);
        assert_eq!(dump.recording.label.as_deref(), Some("checkout"));
        assert_eq!(dump.recording.samples.len(), 2);
        assert_eq!(dump.recording.samples[0].bytes, 4096);
        assert_eq!(dump.recording.samples[0].count, 2);
        assert_eq!(dump.recording.samples[0].stack, vec![frame("libfoo.so", 0x1200), frame("libbar.so", 0x880)]);
        assert_eq!(dump.recording.samples[1].stack.len(), 1);
    }

    #[test]
    fn parse_dump_keeps_leaf_first_order() {
        let dump = parse_dump("16 1 a.so+1 b.so+2 c.so+3");
        let stack = &dump.recording.samples[0].stack;
        assert_eq!(stack.iter().map(|f| f.module.as_str()).collect::<Vec<_>>(), ["a.so", "b.so", "c.so"]);
    }

    #[test]
    fn parse_dump_accepts_tabs_and_crlf() {
        let dump = parse_dump("8\t3\tlibfoo.so+0x10\tlibbar.so+0x20\r\n");
        assert!(dump.issues.is_empty(), "{:?}", dump.issues);
        assert_eq!(dump.recording.samples[0].count, 3);
        assert_eq!(dump.recording.samples[0].stack.len(), 2);
    }

    #[test]
    fn parse_dump_reports_bad_sample_lines_and_keeps_good_ones() {
        let dump = parse_dump(
            "100 1 libfoo.so+0x10\n\
             nope 1 libfoo.so+0x10\n\
             100 nope libfoo.so+0x10\n\
             100 1 not-a-frame\n\
             100 1\n\
             50 2 libfoo.so+0x20\n",
        );
        assert_eq!(dump.recording.samples.len(), 2);
        assert_eq!(dump.issues.len(), 4);
        assert_eq!(dump.issues[0].line, 2);
        assert_eq!(dump.issues[1].line, 3);
        assert_eq!(dump.issues[2].line, 4);
        assert_eq!(dump.issues[3].line, 5);
        assert!(dump.issues[3].message.contains("no stack frames"));
    }

    #[test]
    fn parse_dump_ignores_plain_comments_and_blank_lines() {
        let dump = parse_dump("# a comment\n\n   \n# another\n");
        assert!(dump.issues.is_empty());
        assert!(dump.recording.samples.is_empty());
        assert_eq!(dump.recording.label, None);
    }

    #[test]
    fn parse_dump_reports_empty_label() {
        let dump = parse_dump("# label:   \n");
        assert_eq!(dump.issues.len(), 1);
        assert_eq!(dump.recording.label, None);
    }

    #[test]
    fn last_label_wins() {
        let dump = parse_dump("# label: first\n# label: second\n");
        assert_eq!(dump.recording.label.as_deref(), Some("second"));
    }

    #[test]
    fn symbol_directive_keeps_spaces_in_name() {
        let dump = parse_dump("# symbol: libfoo.so 0x1000 0x1fff operator new(unsigned long)\n");
        assert!(dump.issues.is_empty(), "{:?}", dump.issues);
        assert_eq!(dump.symbols.resolve("libfoo.so", 0x1000), Some("operator new(unsigned long)"));
    }

    #[test]
    fn symbol_directive_reports_bad_input() {
        let dump = parse_dump(
            "# symbol: libfoo.so 0x10 0x20\n\
             # symbol: libfoo.so zz 0x20 name\n\
             # symbol: libfoo.so 0x20 0x20 name\n",
        );
        assert_eq!(dump.issues.len(), 3);
        assert_eq!(dump.symbols.len(), 0);
    }

    // ---- symbol table -----------------------------------------------------

    #[test]
    fn symbol_table_resolves_half_open_ranges() {
        let table = symbols(&[("libfoo.so", 0x1000, 0x2000, "parse")]);
        assert_eq!(table.resolve("libfoo.so", 0x0fff), None);
        assert_eq!(table.resolve("libfoo.so", 0x1000), Some("parse"));
        assert_eq!(table.resolve("libfoo.so", 0x1fff), Some("parse"));
        assert_eq!(table.resolve("libfoo.so", 0x2000), None);
    }

    #[test]
    fn symbol_table_resolves_regardless_of_insertion_order() {
        let table = symbols(&[
            ("lib.so", 0x3000, 0x3fff, "third"),
            ("lib.so", 0x1000, 0x1fff, "first"),
            ("lib.so", 0x2000, 0x2fff, "second"),
        ]);
        assert_eq!(table.resolve("lib.so", 0x1500), Some("first"));
        assert_eq!(table.resolve("lib.so", 0x2500), Some("second"));
        assert_eq!(table.resolve("lib.so", 0x3500), Some("third"));
        assert_eq!(table.module_symbols("lib.so").iter().map(|s| s.start).collect::<Vec<_>>(), [0x1000, 0x2000, 0x3000]);
    }

    #[test]
    fn symbol_table_rejects_empty_and_inverted_ranges() {
        let mut table = SymbolTable::new();
        assert!(!table.add(Symbol::new("lib.so", 0x10, 0x10, "empty")));
        assert!(!table.add(Symbol::new("lib.so", 0x20, 0x10, "inverted")));
        assert!(!table.add(Symbol::new("", 0x10, 0x20, "no module")));
        assert!(table.is_empty());
        assert_eq!(table.len(), 0);
    }

    #[test]
    fn symbol_table_unknown_module_and_offset() {
        let table = symbols(&[("libfoo.so", 0x1000, 0x2000, "parse")]);
        assert_eq!(table.resolve("other.so", 0x1000), None);
        assert_eq!(table.resolve("libfoo.so", 0x5000), None);
        assert_eq!(table.len(), 1);
        assert!(!table.is_empty());
    }

    // ---- aggregation ------------------------------------------------------

    #[test]
    fn profile_merges_offsets_of_the_same_symbol() {
        let table = symbols(&[("libfoo.so", 0x1000, 0x1fff, "parse"), ("libbar.so", 0x800, 0x8ff, "draw")]);
        let profile = Profile::build(
            &recording(vec![
                sample(100, 1, vec![frame("libfoo.so", 0x1200), frame("libbar.so", 0x880)]),
                sample(50, 2, vec![frame("libfoo.so", 0x1234), frame("libbar.so", 0x884)]),
            ]),
            &table,
        );
        assert_eq!(profile.stacks().len(), 1);
        assert_eq!(profile.stacks()[0].bytes, 150);
        assert_eq!(profile.stacks()[0].allocations, 3);
        // Offsets are those of the first sample that produced the stack.
        assert_eq!(profile.stacks()[0].stack[0].offset, 0x1200);
        assert_eq!(profile.stacks()[0].text(), "parse; draw");
    }

    #[test]
    fn profile_keeps_unresolved_offsets_apart() {
        let profile = Profile::build(
            &recording(vec![
                sample(10, 1, vec![frame("lib.so", 0x10)]),
                sample(20, 1, vec![frame("lib.so", 0x20)]),
            ]),
            &SymbolTable::new(),
        );
        assert_eq!(profile.stacks().len(), 2);
        assert_eq!(profile.unresolved_bytes(), 30);
        assert_eq!(profile.stacks()[0].bytes, 20);
    }

    #[test]
    fn profile_frame_totals_split_inclusive_and_exclusive() {
        let table = symbols(&[("a.so", 0x10, 0x1f, "main"), ("b.so", 0x20, 0x2f, "work"), ("c.so", 0x30, 0x3f, "malloc")]);
        let profile = Profile::build(
            &recording(vec![sample(100, 4, vec![frame("c.so", 0x31), frame("b.so", 0x21), frame("a.so", 0x11)])]),
            &table,
        );
        let by_name = |name: &str| profile.frames().iter().find(|total| total.frame.name() == name).unwrap().clone();
        let malloc = by_name("malloc");
        assert_eq!((malloc.inclusive_bytes, malloc.exclusive_bytes), (100, 100));
        let work = by_name("work");
        assert_eq!((work.inclusive_bytes, work.exclusive_bytes), (100, 0));
        let main = by_name("main");
        assert_eq!((main.inclusive_bytes, main.exclusive_bytes), (100, 0));
        assert_eq!(main.inclusive_allocations, 4);
        assert_eq!(main.exclusive_allocations, 0);
    }

    #[test]
    fn profile_counts_a_recursive_frame_once_per_stack() {
        let table = symbols(&[("a.so", 0x10, 0x1f, "recurse"), ("b.so", 0x20, 0x2f, "leaf")]);
        let profile = Profile::build(
            &recording(vec![sample(100, 1, vec![frame("b.so", 0x21), frame("a.so", 0x11), frame("a.so", 0x12)])]),
            &table,
        );
        let recurse = profile.frames().iter().find(|total| total.frame.name() == "recurse").unwrap();
        assert_eq!(recurse.inclusive_bytes, 100);
        assert_eq!(recurse.exclusive_bytes, 0);
    }

    #[test]
    fn profile_totals_and_module_bytes() {
        let table = symbols(&[("a.so", 0x10, 0x1f, "a"), ("b.so", 0x20, 0x2f, "b")]);
        let profile = Profile::build(
            &recording(vec![
                sample(100, 1, vec![frame("a.so", 0x11), frame("b.so", 0x21)]),
                sample(40, 2, vec![frame("b.so", 0x22)]),
                sample(10, 1, vec![frame("a.so", 0x99)]),
            ]),
            &table,
        );
        assert_eq!(profile.total_bytes(), 150);
        assert_eq!(profile.total_allocations(), 4);
        assert_eq!(profile.unresolved_bytes(), 10);
        // Leaf attribution: a.so got 100 + 10, b.so got 40.
        assert_eq!(profile.module_bytes(), vec![("a.so".to_string(), 110), ("b.so".to_string(), 40)]);
    }

    #[test]
    fn profile_top_stacks_sorted_and_limited() {
        let table = symbols(&[("a.so", 0x10, 0x1f, "a")]);
        let profile = Profile::build(
            &recording(vec![
                sample(10, 1, vec![frame("a.so", 0x11)]),
                sample(30, 1, vec![frame("a.so", 0x12)]),
                sample(20, 1, vec![frame("a.so", 0x13)]),
            ]),
            &table,
        );
        // All three resolve to the same symbol, so they merge into one stack.
        assert_eq!(profile.stacks().len(), 1);
        assert_eq!(profile.stacks()[0].bytes, 60);
        assert_eq!(profile.top_stacks(5).len(), 1);
        assert_eq!(profile.top_stacks(0).len(), 0);
    }

    #[test]
    fn profile_top_stacks_orders_distinct_symbols() {
        let table = symbols(&[("a.so", 0x10, 0x1f, "small"), ("a.so", 0x20, 0x2f, "big")]);
        let profile = Profile::build(
            &recording(vec![sample(10, 1, vec![frame("a.so", 0x11)]), sample(90, 1, vec![frame("a.so", 0x21)])]),
            &table,
        );
        let names: Vec<String> = profile.top_stacks(2).iter().map(|stack| stack.text()).collect();
        assert_eq!(names, ["big", "small"]);
    }

    #[test]
    fn profile_sums_saturate() {
        let profile = Profile::build(
            &recording(vec![
                sample(u64::MAX, u64::MAX, vec![frame("a.so", 0x1)]),
                sample(10, 10, vec![frame("a.so", 0x1)]),
            ]),
            &SymbolTable::new(),
        );
        assert_eq!(profile.total_bytes(), u64::MAX);
        assert_eq!(profile.total_allocations(), u64::MAX);
        assert_eq!(profile.stacks()[0].bytes, u64::MAX);
    }

    #[test]
    fn empty_dump_makes_an_empty_profile() {
        let dump = parse_dump("");
        let profile = dump.profile();
        assert_eq!(profile.label(), None);
        assert_eq!(profile.total_bytes(), 0);
        assert_eq!(profile.total_allocations(), 0);
        assert_eq!(profile.unresolved_bytes(), 0);
        assert!(profile.stacks().is_empty());
        assert!(profile.frames().is_empty());
        assert!(profile.module_bytes().is_empty());
        assert!(profile.top_stacks(10).is_empty());
    }

    // ---- comparison -------------------------------------------------------

    #[test]
    fn compare_reports_growth_shrink_new_and_gone() {
        let table = symbols(&[
            ("a.so", 0x10, 0x1f, "kept"),
            ("a.so", 0x20, 0x2f, "freed"),
            ("a.so", 0x30, 0x3f, "new"),
        ]);
        let before = Profile::build(
            &recording(vec![sample(100, 1, vec![frame("a.so", 0x11)]), sample(50, 1, vec![frame("a.so", 0x21)])]),
            &table,
        );
        let after = Profile::build(
            &recording(vec![sample(150, 2, vec![frame("a.so", 0x12)]), sample(70, 1, vec![frame("a.so", 0x31)])]),
            &table,
        );
        let deltas = compare(&before, &after);
        assert_eq!(deltas.len(), 3);
        assert_eq!(deltas[0].stack[0].name(), "new");
        assert_eq!(deltas[0].delta_bytes(), 70);
        assert!(deltas[0].is_growth());
        assert_eq!(deltas[1].stack[0].name(), "kept");
        assert_eq!(deltas[1].delta_bytes(), 50);
        assert_eq!(deltas[1].delta_allocations(), 1);
        assert_eq!(deltas[2].stack[0].name(), "freed");
        assert_eq!(deltas[2].delta_bytes(), -50);
        assert!(!deltas[2].is_growth());
        assert_eq!(deltas[2].after_bytes, 0);
    }

    #[test]
    fn compare_clamps_huge_deltas() {
        let before = Profile::default();
        let after = Profile::build(&recording(vec![sample(u64::MAX, u64::MAX, vec![frame("a.so", 1)])]), &SymbolTable::new());
        let deltas = compare(&before, &after);
        assert_eq!(deltas[0].delta_bytes(), i64::MAX);
        assert_eq!(deltas[0].delta_allocations(), i64::MAX);
    }

    #[test]
    fn compare_of_equal_profiles_is_zero() {
        let table = symbols(&[("a.so", 0x10, 0x1f, "a")]);
        let profile = Profile::build(&recording(vec![sample(10, 1, vec![frame("a.so", 0x11)])]), &table);
        let deltas = compare(&profile, &profile);
        assert_eq!(deltas.len(), 1);
        assert_eq!(deltas[0].delta_bytes(), 0);
        assert!(!deltas[0].is_growth());
    }

    // ---- resilience -------------------------------------------------------

    #[test]
    fn malformed_input_never_panics() {
        let inputs = [
            "garbage",
            "1 2",
            "1 2 +",
            "1 2 a.so+zz",
            "# symbol:",
            "# symbol: a",
            "# symbol: a b c",
            "# symbol: a 0x10 0x20",
            "\u{0}\u{1}\u{2}",
            "999999999999999999999999 1 a.so+1",
            "1 2 a.so+ffffffffffffffffffff",
            "# label:",
            "1\t2\ta.so+1\t",
        ];
        for input in inputs {
            let dump = parse_dump(input);
            let _ = dump.profile();
        }
    }

    #[test]
    fn end_to_end_dump() {
        let text = "\
# label: checkout
# symbol: libfoo.so 0x1000 0x1fff parse_order
# symbol: libfoo.so 0x2000 0x2fff operator new(unsigned long)
# symbol: libbar.so 0x0800 0x08ff draw_frame
4096 2 libfoo.so+0x1200 libfoo.so+0x2340 libbar.so+0x880
512 8 libfoo.so+0x1210 libbar.so+0x884
# a plain comment
oops
";
        let dump = parse_dump(text);
        assert_eq!(dump.issues.len(), 1);
        let profile = dump.profile();
        assert_eq!(profile.label(), Some("checkout"));
        assert_eq!(profile.total_bytes(), 4608);
        assert_eq!(profile.total_allocations(), 10);
        assert_eq!(profile.unresolved_bytes(), 0);
        assert_eq!(profile.stacks().len(), 2);
        assert_eq!(
            profile.stacks()[0].text(),
            "parse_order; operator new(unsigned long); draw_frame"
        );
        assert_eq!(profile.module_bytes()[0], ("libfoo.so".to_string(), 4608));
        let parse_order = profile.frames().iter().find(|total| total.frame.name() == "parse_order").unwrap();
        assert_eq!(parse_order.inclusive_bytes, 4608);
        assert_eq!(parse_order.exclusive_bytes, 4608);
        let draw_frame = profile.frames().iter().find(|total| total.frame.name() == "draw_frame").unwrap();
        assert_eq!(draw_frame.inclusive_bytes, 4608);
        assert_eq!(draw_frame.exclusive_bytes, 0);
    }
}
