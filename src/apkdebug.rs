//! Debug a prebuilt APK (parity item RS-328): attach source and symbols to a
//! debuggable packaged app and stop at a mapped line.
//!
//! A prebuilt APK - a release or QA artifact with no project behind it - can
//! still be debugged when the app is debuggable and when the files that
//! describe its build are attached:
//!
//! - the **R8/ProGuard mapping**, which turns an obfuscated frame back into the
//!   original class, method and *line number*;
//! - the **source roots** that hold the original `.kt` / `.java` files;
//! - the **native symbol directories** for the ABIs packaged in the APK.
//!
//! This module is the pure model behind that workflow. It parses the pieces
//! ([`Frame`], [`MappingFile`], the manifest flag, APK entry paths) and builds
//! the ordered attach plan ([`plan_attachments`]). It never touches a device,
//! the file system or a UI.
//!
//! # Formats
//!
//! **Stack frames.** A Java/Kotlin trace line is
//! `at <class>.<method>(<location>)`. The location is `File.kt:42`,
//! `File.java:42`, `Native Method` or `Unknown Source`; the parentheses may be
//! missing. [`parse_frame`] keeps the class, method, file and 1-based line and
//! classifies the origin as [`FrameOrigin::Source`], [`FrameOrigin::Native`] or
//! [`FrameOrigin::Unknown`].
//!
//! **Mapping files.** R8 and ProGuard write a text file whose class line is
//! `<original class> -> <obfuscated class>:` and whose indented member lines
//! are either `<signature> -> <obfuscated name>` or, for methods that carry
//! line numbers,
//! `<obf start>:<obf end>:<signature>:<orig start>[:<orig end>] -> <obfuscated name>`.
//! One obfuscated method can have several ranges: an inlined method comes
//! first, its caller after it. [`MappingFile::resolve`] returns every matching
//! entry in file order, so the first result is the innermost frame.
//!
//! **Manifest.** `android:debuggable` (any namespace prefix, single or double
//! quotes) on the `<application>` element decides whether the packaged app can
//! be attached to. Comments are ignored.
//!
//! **APK entries.** Native code lives at `lib/<abi>/<name>.so`, which is how
//! the packaged ABIs and the libraries needing symbols are found.
//!
//! Everything is std only and self-contained, so the module verifies on its
//! own with `rustc --edition 2021 --test src/apkdebug.rs`.

use std::collections::HashMap;

// ---------------------------------------------------------------------------
// Stack frames
// ---------------------------------------------------------------------------

/// Where a parsed frame came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FrameOrigin {
    /// A managed frame with a source file and a line number.
    Source,
    /// `(Native Method)`: native code, no Java source.
    Native,
    /// `(Unknown Source)`, no location, or an unreadable location.
    Unknown,
}

/// One Java/Kotlin stack frame.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Frame {
    /// Fully qualified class, e.g. `com.example.Cart$Item`.
    pub class: String,
    /// Method or constructor name, e.g. `total` or `<init>`.
    pub method: String,
    /// Source file name when the trace carries one, e.g. `Cart.kt`.
    pub file: Option<String>,
    /// 1-based line number when the trace carries a readable one.
    pub line: Option<u32>,
    /// Where the location points.
    pub origin: FrameOrigin,
}

impl Frame {
    /// Parse one frame line; see [`parse_frame`].
    pub fn parse(line: &str) -> Option<Frame> {
        parse_frame(line)
    }

    /// Source files that could hold this frame's class; see
    /// [`source_candidates`].
    pub fn source_candidates(&self) -> Vec<String> {
        source_candidates(&self.class)
    }

    /// Render the frame back in trace form, e.g.
    /// `at com.example.Cart.total(Cart.kt:42)`.
    pub fn display(&self) -> String {
        let location = if self.origin == FrameOrigin::Native {
            "Native Method".to_string()
        } else {
            match (&self.file, self.line) {
                (Some(file), Some(line)) => format!("{file}:{line}"),
                (Some(file), None) => file.clone(),
                (None, Some(line)) => format!("line {line}"),
                (None, None) => "Unknown Source".to_string(),
            }
        };
        format!("at {}.{}({})", self.class, self.method, location)
    }
}

/// Parse one Java/Kotlin stack frame line.
///
/// Returns `None` when the line is not a frame: exception headers,
/// `Caused by:` lines, `... 3 more` elisions, comments and blanks. A frame
/// with a missing or malformed location is still a frame - it is returned with
/// [`FrameOrigin::Unknown`] and whatever file name could be read.
pub fn parse_frame(line: &str) -> Option<Frame> {
    let trimmed = line.trim();
    let rest = trimmed.strip_prefix("at ")?;
    let rest = rest.trim();
    if rest.is_empty() {
        return None;
    }
    let (qualified, location) = match rest.find('(') {
        Some(open) => {
            let after = &rest[open + 1..];
            let location = match after.find(')') {
                Some(close) => &after[..close],
                // Unterminated location: use the rest instead of dropping the frame.
                None => after,
            };
            (&rest[..open], Some(location.trim()))
        }
        None => (rest, None),
    };
    let qualified = qualified.trim();
    let (class, method) = qualified.rsplit_once('.')?;
    let class = class.trim();
    let method = method.trim();
    if class.is_empty() || method.is_empty() {
        return None;
    }

    let mut frame = Frame {
        class: class.to_string(),
        method: method.to_string(),
        file: None,
        line: None,
        origin: FrameOrigin::Unknown,
    };

    let Some(location) = location else {
        return Some(frame);
    };
    match location {
        "" => {}
        "Native Method" => frame.origin = FrameOrigin::Native,
        "Unknown Source" => {}
        other => {
            let (file, line) = match other.rsplit_once(':') {
                Some((file, digits)) => match digits.trim().parse::<u32>() {
                    Ok(line) => (file.trim(), Some(line)),
                    // `File.kt:` keeps the file name; anything else after the
                    // colon stays part of the name (a Windows path, say).
                    Err(_) if digits.trim().is_empty() => (file.trim(), None),
                    Err(_) => (other, None),
                },
                None => (other, None),
            };
            if !file.is_empty() {
                frame.file = Some(file.to_string());
            }
            frame.line = line;
            if line.is_some() {
                frame.origin = FrameOrigin::Source;
            }
        }
    }
    Some(frame)
}

/// Parse every frame in a stack trace, keeping source order.
pub fn parse_frames(text: &str) -> Vec<Frame> {
    text.lines().filter_map(parse_frame).collect()
}

/// Source files that could hold the class, most likely first.
///
/// The mapping file does not record the source file name, so it is inferred
/// from the class: inner classes (`Main$Item`) fold to their outer class, a
/// Kotlin file facade (`MainKt`) also suggests `Main.kt`, and both the Kotlin
/// and Java names are offered. The result is a list of candidates, not a
/// promise.
pub fn source_candidates(class: &str) -> Vec<String> {
    let simple = class.rsplit('.').next().unwrap_or(class);
    let outer = simple.split('$').next().unwrap_or(simple);
    if outer.is_empty() {
        return Vec::new();
    }
    let mut names: Vec<String> = Vec::new();
    if let Some(stripped) = outer.strip_suffix("Kt") {
        if !stripped.is_empty() {
            names.push(format!("{stripped}.kt"));
        }
    }
    names.push(format!("{outer}.kt"));
    names.push(format!("{outer}.java"));
    names.dedup();
    names
}

// ---------------------------------------------------------------------------
// Mapping files with line numbers
// ---------------------------------------------------------------------------

/// One obfuscated-to-original line range of a mapping entry.
///
/// Both ranges are inclusive. `new` orders the bounds so a hand-edited or
/// reversed range can never make the arithmetic underflow.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LineRange {
    /// First obfuscated line covered.
    pub obfuscated_start: u32,
    /// Last obfuscated line covered.
    pub obfuscated_end: u32,
    /// First original line the range maps to.
    pub original_start: u32,
    /// Last original line the range maps to.
    pub original_end: u32,
}

impl LineRange {
    /// Build a range, swapping reversed bounds.
    pub fn new(
        obfuscated_start: u32,
        obfuscated_end: u32,
        original_start: u32,
        original_end: u32,
    ) -> LineRange {
        LineRange {
            obfuscated_start: obfuscated_start.min(obfuscated_end),
            obfuscated_end: obfuscated_start.max(obfuscated_end),
            original_start: original_start.min(original_end),
            original_end: original_start.max(original_end),
        }
    }

    /// Whether `line` falls inside the obfuscated range.
    pub fn contains(&self, line: u32) -> bool {
        self.obfuscated_start <= line && line <= self.obfuscated_end
    }

    /// Map an obfuscated line to its original line.
    ///
    /// The offset inside the range is preserved and the result is clamped to
    /// the original range, which is what R8 retrace does when the two ranges
    /// have different lengths. Lines outside the range clamp to its nearest
    /// edge; callers normally check [`contains`](LineRange::contains) first.
    pub fn map_line(&self, line: u32) -> u32 {
        let offset = line.saturating_sub(self.obfuscated_start);
        self.original_start
            .saturating_add(offset)
            .min(self.original_end)
    }
}

/// One member (method or field) of a mapped class.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MemberMapping {
    /// Original signature, e.g. `void total()` or `int count`.
    pub original: String,
    /// Obfuscated member name, e.g. `a`.
    pub obfuscated: String,
    /// Line ranges in file order; empty for fields and name-only entries.
    pub ranges: Vec<LineRange>,
}

/// One class mapping: the original class and every renamed member.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClassMapping {
    /// Original, fully qualified class name.
    pub original: String,
    /// Obfuscated class name.
    pub obfuscated: String,
    /// Members in file order.
    pub members: Vec<MemberMapping>,
}

/// One obfuscated frame resolved through a mapping file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MappedFrame {
    /// Original, fully qualified class name.
    pub class: String,
    /// Original method signature (return type, name and arguments).
    pub method: String,
    /// Original 1-based line number.
    pub line: u32,
    /// The range that produced this result.
    pub range: LineRange,
}

/// A ProGuard/R8 mapping parsed for line-number resolution.
#[derive(Debug, Clone, Default)]
pub struct MappingFile {
    classes: Vec<ClassMapping>,
    /// Obfuscated class name -> indices into `classes` (R8 can merge classes).
    index: HashMap<String, Vec<usize>>,
}

impl MappingFile {
    /// Parse a ProGuard/R8 mapping file.
    ///
    /// Class lines start a class; indented member lines attach to the last
    /// one. Blank lines and `#` comments are ignored, as is any member line
    /// that appears before a class or cannot be read. Malformed input is
    /// skipped, never fatal.
    pub fn parse(text: &str) -> MappingFile {
        let mut classes: Vec<ClassMapping> = Vec::new();
        for raw in text.lines() {
            let line = strip_comment(raw).trim();
            if line.is_empty() {
                continue;
            }
            let Some((left, right)) = line.split_once("->") else {
                continue;
            };
            let left = left.trim();
            let right = right.trim();
            if left.is_empty() || right.is_empty() {
                continue;
            }
            if let Some(obfuscated) = right.strip_suffix(':') {
                let obfuscated = obfuscated.trim();
                if obfuscated.is_empty() {
                    continue;
                }
                classes.push(ClassMapping {
                    original: left.to_string(),
                    obfuscated: obfuscated.to_string(),
                    members: Vec::new(),
                });
            } else if let Some(current) = classes.last_mut() {
                if let Some(member) = parse_member(left, right) {
                    current.members.push(member);
                }
            }
        }
        let mut index: HashMap<String, Vec<usize>> = HashMap::new();
        for (position, class) in classes.iter().enumerate() {
            index
                .entry(class.obfuscated.clone())
                .or_default()
                .push(position);
        }
        MappingFile { classes, index }
    }

    /// Whether the mapping had no readable class entry.
    pub fn is_empty(&self) -> bool {
        self.classes.is_empty()
    }

    /// The parsed class mappings, in file order.
    pub fn classes(&self) -> &[ClassMapping] {
        &self.classes
    }

    /// Resolve an obfuscated `class`, `method` and line to every matching
    /// original frame.
    ///
    /// Results keep mapping-file order: R8 writes an inlined method before its
    /// caller, so the first result is the innermost frame. An empty result
    /// means the class, method or line was not mapped.
    pub fn resolve(&self, class: &str, method: &str, line: u32) -> Vec<MappedFrame> {
        let mut frames = Vec::new();
        let Some(indices) = self.index.get(class) else {
            return frames;
        };
        for &position in indices {
            let class_mapping = &self.classes[position];
            for member in &class_mapping.members {
                if member.obfuscated != method {
                    continue;
                }
                for range in &member.ranges {
                    if range.contains(line) {
                        frames.push(MappedFrame {
                            class: class_mapping.original.clone(),
                            method: member.original.clone(),
                            line: range.map_line(line),
                            range: range.clone(),
                        });
                    }
                }
            }
        }
        frames
    }

    /// Resolve a parsed [`Frame`]; frames without a line resolve to nothing.
    pub fn resolve_frame(&self, frame: &Frame) -> Vec<MappedFrame> {
        match frame.line {
            Some(line) => self.resolve(&frame.class, &frame.method, line),
            None => Vec::new(),
        }
    }
}

/// Parse one member line (`left` is before `->`, `right` after it).
fn parse_member(left: &str, obfuscated: &str) -> Option<MemberMapping> {
    let mut rest = left.trim();
    let mut obfuscated_range: Option<(u32, u32)> = None;
    if let Some((start, end, tail)) = leading_range(rest) {
        obfuscated_range = Some((start, end));
        rest = tail;
    }

    let Some(obfuscated_range) = obfuscated_range else {
        // A field or a method written without line information.
        return Some(MemberMapping {
            original: rest.to_string(),
            obfuscated: obfuscated.to_string(),
            ranges: Vec::new(),
        });
    };

    // Line-carrying entries always end their signature with `)`.
    let last_paren = rest.rfind(')')?;
    let original = rest[..=last_paren].trim().to_string();
    let tail = rest[last_paren + 1..].trim();
    let mut ranges = Vec::new();
    if let Some(tail) = tail.strip_prefix(':') {
        let mut parts = tail.splitn(2, ':');
        let start = parts.next()?.trim().parse::<u32>().ok()?;
        let end = parts
            .next()
            .and_then(|part| part.trim().parse::<u32>().ok())
            .unwrap_or(start);
        ranges.push(LineRange::new(
            obfuscated_range.0,
            obfuscated_range.1,
            start,
            end,
        ));
    }
    Some(MemberMapping {
        original,
        obfuscated: obfuscated.to_string(),
        ranges,
    })
}

/// Split a leading `start:end:` off a member line.
fn leading_range(text: &str) -> Option<(u32, u32, &str)> {
    let mut parts = text.splitn(3, ':');
    let start = parts.next()?.trim().parse::<u32>().ok()?;
    let end = parts.next()?.trim().parse::<u32>().ok()?;
    let tail = parts.next()?;
    if tail.trim().is_empty() {
        return None;
    }
    Some((start, end, tail))
}

/// Drop a `#` comment, including one trailing a hand-edited line.
fn strip_comment(line: &str) -> &str {
    match line.find('#') {
        Some(index) => &line[..index],
        None => line,
    }
}

// ---------------------------------------------------------------------------
// Manifest and APK entries
// ---------------------------------------------------------------------------

/// Read `android:debuggable` from a text manifest.
///
/// The attribute is matched by its local name on the `<application>` element,
/// so `android:`, `app:` or no prefix all work, with single or double quotes.
/// `None` means the attribute (or the element) is absent; XML comments are
/// ignored so a commented-out value cannot be read as real.
pub fn parse_manifest_debuggable(xml: &str) -> Option<bool> {
    let lowered = strip_xml_comments(&xml.to_ascii_lowercase());
    let mut from = 0;
    while let Some(offset) = lowered[from..].find("<application") {
        let start = from + offset;
        let after = start + "<application".len();
        let boundary = lowered[after..]
            .chars()
            .next()
            .map_or(false, |ch| ch.is_whitespace() || ch == '>' || ch == '/');
        if !boundary {
            from = after;
            continue;
        }
        let end = tag_end(&lowered, after)?;
        return attribute(&lowered[after..end], "debuggable")
            .map(|value| value.eq_ignore_ascii_case("true"));
    }
    None
}

/// ABI directories (`lib/<abi>/...`) found in APK entries, in APK order.
pub fn packaged_abis(entries: &[&str]) -> Vec<String> {
    let mut abis: Vec<String> = Vec::new();
    for entry in entries {
        if let Some(abi) = abi_of(entry) {
            if !abis.iter().any(|seen| seen == abi) {
                abis.push(abi.to_string());
            }
        }
    }
    abis
}

/// Native library entries (`lib/<abi>/<name>.so`) in APK order.
pub fn native_libraries(entries: &[&str]) -> Vec<String> {
    entries
        .iter()
        .filter(|entry| {
            entry
                .strip_prefix("lib/")
                .and_then(|rest| rest.split_once('/'))
                .map_or(false, |(abi, file)| {
                    !abi.is_empty() && !file.is_empty() && !file.contains('/') && file.ends_with(".so")
                })
        })
        .map(|entry| (*entry).to_string())
        .collect()
}

/// The ABI directory of a `lib/<abi>/...` entry.
fn abi_of(entry: &str) -> Option<&str> {
    let rest = entry.strip_prefix("lib/")?;
    let (abi, file) = rest.split_once('/')?;
    if abi.is_empty() || file.is_empty() {
        return None;
    }
    Some(abi)
}

// ---------------------------------------------------------------------------
// Attach planning
// ---------------------------------------------------------------------------

/// What the planner knows about a prebuilt APK.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApkFacts {
    /// Value of `android:debuggable` in the packaged manifest.
    pub debuggable: bool,
    /// Whether an R8/ProGuard mapping is available.
    pub has_mapping: bool,
    /// Native library entries, `lib/<abi>/<name>.so`.
    pub native_libraries: Vec<String>,
    /// Whether matching native debug symbols were provided.
    pub native_symbols: bool,
    /// Source roots that hold the original Kotlin/Java files.
    pub source_roots: Vec<String>,
}

/// Ordered actions and warnings for debugging a prebuilt APK.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AttachPlan {
    /// Actions to run, in order.
    pub steps: Vec<String>,
    /// Things that will limit the session if left as they are.
    pub warnings: Vec<String>,
    /// Whether the session can reach a mapped source line: the app is
    /// debuggable and at least one source root is attached.
    pub ready: bool,
}

/// Build the attach plan for a prebuilt APK.
///
/// The order is: connect the debugger, attach the mapping, add native symbol
/// directories, attach source roots. Anything missing becomes a warning
/// instead of a failure, so a partial setup still starts a usable session.
pub fn plan_attachments(facts: &ApkFacts) -> AttachPlan {
    let mut steps = Vec::new();
    let mut warnings = Vec::new();

    if facts.debuggable {
        steps.push("attach JDWP to the packaged process".to_string());
    } else {
        warnings.push(
            "the APK is not debuggable: rebuild with android:debuggable=\"true\"".to_string(),
        );
    }

    if facts.has_mapping {
        steps.push("attach the R8/ProGuard mapping".to_string());
    } else {
        warnings.push("no R8 mapping: obfuscated frames stay unresolved".to_string());
    }

    let abis: Vec<String> = {
        let mut abis = Vec::new();
        for library in &facts.native_libraries {
            if let Some(abi) = abi_of(library) {
                if !abis.iter().any(|seen| seen == abi) {
                    abis.push(abi.to_string());
                }
            }
        }
        abis
    };
    if !abis.is_empty() {
        if facts.native_symbols {
            steps.push(format!("add a symbol directory for {}", abis.join(", ")));
        } else {
            warnings.push(format!(
                "native libraries for {} have no symbol directory",
                abis.join(", ")
            ));
        }
    }

    let roots: Vec<&str> = facts
        .source_roots
        .iter()
        .map(|root| root.trim())
        .filter(|root| !root.is_empty())
        .collect();
    if roots.is_empty() {
        warnings.push("no source roots: mapped lines cannot be opened".to_string());
    } else {
        for root in &roots {
            steps.push(format!("attach source root {root}"));
        }
    }

    AttachPlan {
        steps,
        warnings,
        ready: facts.debuggable && !roots.is_empty(),
    }
}

// ---------------------------------------------------------------------------
// Small XML helpers
// ---------------------------------------------------------------------------

/// Blank out `<!-- ... -->` comments, keeping the text length and newlines.
fn strip_xml_comments(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(start) = rest.find("<!--") {
        out.push_str(&rest[..start]);
        let after = &rest[start + 4..];
        let end = match after.find("-->") {
            Some(end) => start + 4 + end + 3,
            None => rest.len(),
        };
        for ch in rest[start..end].chars() {
            out.push(if ch == '\n' { '\n' } else { ' ' });
        }
        rest = &rest[end..];
    }
    out.push_str(rest);
    out
}

/// Index of the `>` closing the tag, skipping `>` inside quoted values.
fn tag_end(text: &str, from: usize) -> Option<usize> {
    let mut quote: Option<char> = None;
    for (offset, ch) in text[from..].char_indices() {
        match quote {
            Some(open) => {
                if ch == open {
                    quote = None;
                }
            }
            None => match ch {
                '"' | '\'' => quote = Some(ch),
                '>' => return Some(from + offset),
                _ => {}
            },
        }
    }
    None
}

/// All `name[=value]` pairs of a tag body, values unquoted.
fn attributes(tag: &str) -> Vec<(&str, Option<&str>)> {
    let mut attributes = Vec::new();
    let mut rest = tag;
    loop {
        rest = rest.trim_start();
        if rest.is_empty() {
            break;
        }
        let name_end = rest
            .find(|ch: char| ch.is_whitespace() || ch == '=')
            .unwrap_or(rest.len());
        if name_end == 0 {
            // A stray `=` or quote: skip one character and keep scanning.
            let skip = rest.chars().next().map_or(1, char::len_utf8);
            rest = &rest[skip..];
            continue;
        }
        let name = &rest[..name_end];
        rest = rest[name_end..].trim_start();
        let mut value = None;
        if let Some(after_eq) = rest.strip_prefix('=') {
            let after_eq = after_eq.trim_start();
            match after_eq.chars().next() {
                Some(quote) if quote == '"' || quote == '\'' => {
                    let body = &after_eq[quote.len_utf8()..];
                    match body.find(quote) {
                        Some(end) => {
                            value = Some(&body[..end]);
                            rest = &body[end + quote.len_utf8()..];
                        }
                        None => {
                            value = Some(body);
                            rest = "";
                        }
                    }
                }
                _ => {
                    let end = after_eq
                        .find(char::is_whitespace)
                        .unwrap_or(after_eq.len());
                    value = Some(&after_eq[..end]);
                    rest = &after_eq[end..];
                }
            }
        }
        attributes.push((name, value));
    }
    attributes
}

/// The value of the attribute whose local name (after any prefix) is
/// `wanted`.
fn attribute<'a>(tag: &'a str, wanted: &str) -> Option<&'a str> {
    attributes(tag)
        .into_iter()
        .find(|(name, _)| name.rsplit(':').next() == Some(wanted))
        .and_then(|(_, value)| value)
}

#[cfg(test)]
mod tests {
    use super::*;

    const STACK: &str = "\
java.lang.NullPointerException: Attempt to invoke virtual method on a null object
	at com.example.checkout.Cart.total(Cart.kt:42)
	at com.example.checkout.Cart.price(Cart.kt:17)
	at a.b.c(a.kt:101)
	at android.app.Activity.performCreate(Activity.java:8051)
	at java.lang.reflect.Method.invoke(Native Method)
	at com.example.Main.main(Unknown Source)
	... 5 more
Caused by: java.lang.IllegalStateException: boom
	at com.example.checkout.Cart.price(Cart.kt:20)
";

    const MAPPING: &str = "\
# compiler: R8
com.example.checkout.Cart -> a.b.c:
    int count -> a
    42:44:void total():42:44 -> b
    45:45:void priceHelper():120 -> b
    45:45:void total():45:50 -> b
    46:60:void total():46:60 -> b
    void price() -> c
com.example.checkout.Item -> d:
    java.lang.String name -> a
";

    #[test]
    fn parses_a_source_frame() {
        let parsed = parse_frame("\tat com.example.Cart.total(Cart.kt:42)").unwrap();
        assert_eq!(parsed.class, "com.example.Cart");
        assert_eq!(parsed.method, "total");
        assert_eq!(parsed.file.as_deref(), Some("Cart.kt"));
        assert_eq!(parsed.line, Some(42));
        assert_eq!(parsed.origin, FrameOrigin::Source);
    }

    #[test]
    fn parses_a_java_frame_with_dollar_and_constructor() {
        let parsed = parse_frame("    at com.example.Main$Holder.<init>(Main.java:9)").unwrap();
        assert_eq!(parsed.class, "com.example.Main$Holder");
        assert_eq!(parsed.method, "<init>");
        assert_eq!(parsed.file.as_deref(), Some("Main.java"));
        assert_eq!(parsed.line, Some(9));
    }

    #[test]
    fn parses_a_native_frame() {
        let parsed = parse_frame("at java.lang.reflect.Method.invoke(Native Method)").unwrap();
        assert_eq!(parsed.origin, FrameOrigin::Native);
        assert_eq!(parsed.file, None);
        assert_eq!(parsed.line, None);
    }

    #[test]
    fn parses_an_unknown_source_frame() {
        let parsed = parse_frame("at com.example.Main.main(Unknown Source)").unwrap();
        assert_eq!(parsed.origin, FrameOrigin::Unknown);
        assert_eq!(parsed.file, None);
        assert_eq!(parsed.line, None);
    }

    #[test]
    fn parses_a_frame_without_a_location() {
        let parsed = parse_frame("at com.example.Main.lambda$run$0").unwrap();
        assert_eq!(parsed.origin, FrameOrigin::Unknown);
        assert_eq!(parsed.display(), "at com.example.Main.lambda$run$0(Unknown Source)");
    }

    #[test]
    fn parses_a_file_without_a_line_number() {
        let parsed = parse_frame("at com.example.Main.run(Main.kt:)").unwrap();
        assert_eq!(parsed.file.as_deref(), Some("Main.kt"));
        assert_eq!(parsed.line, None);
        assert_eq!(parsed.origin, FrameOrigin::Unknown);
    }

    #[test]
    fn rejects_lines_that_are_not_frames() {
        assert_eq!(parse_frame("java.lang.NullPointerException: boom"), None);
        assert_eq!(parse_frame("Caused by: java.io.IOException"), None);
        assert_eq!(parse_frame("\t... 5 more"), None);
        assert_eq!(parse_frame(""), None);
        assert_eq!(parse_frame("at "), None);
        assert_eq!(parse_frame("at nodots(Holder.kt:1)"), None);
        assert_eq!(parse_frame("at .broken(Holder.kt:1)"), None);
    }

    #[test]
    fn parses_a_full_stack_in_order() {
        let frames = parse_frames(STACK);
        assert_eq!(frames.len(), 7);
        assert_eq!(frames[0].method, "total");
        assert_eq!(frames[2].class, "a.b");
        assert_eq!(frames[3].file.as_deref(), Some("Activity.java"));
        assert_eq!(frames[4].origin, FrameOrigin::Native);
        assert_eq!(frames[6].line, Some(20));
    }

    #[test]
    fn display_round_trips_a_source_frame() {
        let line = "at com.example.Cart.total(Cart.kt:42)";
        assert_eq!(parse_frame(line).unwrap().display(), line);
    }

    #[test]
    fn display_marks_native_and_unknown_origins() {
        let native = parse_frame("at Method.invoke(Native Method)").unwrap();
        assert_eq!(native.display(), "at Method.invoke(Native Method)");
        let unknown = parse_frame("at Main.main(Unknown Source)").unwrap();
        assert_eq!(unknown.display(), "at Main.main(Unknown Source)");
    }

    #[test]
    fn source_candidates_unwrap_inner_classes() {
        assert_eq!(
            source_candidates("com.example.Main$Item"),
            vec!["Main.kt".to_string(), "Main.java".to_string()]
        );
    }

    #[test]
    fn source_candidates_expand_a_kotlin_facade() {
        assert_eq!(
            source_candidates("com.example.MainKt"),
            vec![
                "Main.kt".to_string(),
                "MainKt.kt".to_string(),
                "MainKt.java".to_string()
            ]
        );
    }

    #[test]
    fn parses_a_mapping_with_class_and_member_lines() {
        let mapping = MappingFile::parse(MAPPING);
        assert!(!mapping.is_empty());
        assert_eq!(mapping.classes().len(), 2);
        let cart = &mapping.classes()[0];
        assert_eq!(cart.original, "com.example.checkout.Cart");
        assert_eq!(cart.obfuscated, "a.b.c");
        assert_eq!(cart.members.len(), 6);
        // A field keeps its signature and has no ranges.
        assert_eq!(cart.members[0].original, "int count");
        assert_eq!(cart.members[0].obfuscated, "a");
        assert!(cart.members[0].ranges.is_empty());
        // The first line-carrying entry.
        assert_eq!(cart.members[1].ranges.len(), 1);
        assert_eq!(cart.members[1].ranges[0], LineRange::new(42, 44, 42, 44));
    }

    #[test]
    fn maps_a_line_inside_a_range() {
        let range = LineRange::new(10, 20, 100, 110);
        assert!(range.contains(15));
        assert_eq!(range.map_line(15), 105);
        assert_eq!(range.map_line(10), 100);
        assert_eq!(range.map_line(20), 110);
    }

    #[test]
    fn map_line_clamps_outside_the_range() {
        let range = LineRange::new(10, 20, 100, 110);
        assert_eq!(range.map_line(0), 100);
        assert_eq!(range.map_line(9), 100);
        assert_eq!(range.map_line(99), 110);
        assert!(!range.contains(99));
    }

    #[test]
    fn single_line_ranges_map_to_their_line() {
        let range = LineRange::new(7, 7, 55, 55);
        assert_eq!(range.map_line(7), 55);
        assert_eq!(range.map_line(8), 55);
    }

    #[test]
    fn reversed_bounds_are_normalized() {
        let range = LineRange::new(20, 10, 110, 100);
        assert_eq!((range.obfuscated_start, range.obfuscated_end), (10, 20));
        assert_eq!((range.original_start, range.original_end), (100, 110));
        assert_eq!(range.map_line(15), 105);
    }

    #[test]
    fn resolves_an_obfuscated_frame_to_its_original_line() {
        let mapping = MappingFile::parse(MAPPING);
        let mapped = mapping.resolve("a.b.c", "b", 43);
        assert_eq!(mapped.len(), 1);
        assert_eq!(mapped[0].class, "com.example.checkout.Cart");
        assert_eq!(mapped[0].method, "void total()");
        assert_eq!(mapped[0].line, 43);
    }

    #[test]
    fn inline_entries_are_returned_innermost_first() {
        let mapping = MappingFile::parse(MAPPING);
        let mapped = mapping.resolve("a.b.c", "b", 45);
        assert_eq!(mapped.len(), 2);
        assert_eq!(mapped[0].method, "void priceHelper()");
        assert_eq!(mapped[0].line, 120);
        assert_eq!(mapped[1].method, "void total()");
        assert_eq!(mapped[1].line, 45);
    }

    #[test]
    fn resolve_misses_unknown_class_method_or_line() {
        let mapping = MappingFile::parse(MAPPING);
        assert!(mapping.resolve("x.y", "b", 43).is_empty());
        assert!(mapping.resolve("a.b.c", "zz", 43).is_empty());
        assert!(mapping.resolve("a.b.c", "b", 1000).is_empty());
    }

    #[test]
    fn resolve_frame_uses_the_parsed_location() {
        let mapping = MappingFile::parse(MAPPING);
        let parsed = parse_frame("at a.b.c.b(a.kt:43)").unwrap();
        let mapped = mapping.resolve_frame(&parsed);
        assert_eq!(mapped.len(), 1);
        assert_eq!(mapped[0].method, "void total()");
        assert_eq!(mapped[0].line, 43);

        let no_line = parse_frame("at a.b.c(Native Method)").unwrap();
        assert!(mapping.resolve_frame(&no_line).is_empty());
    }

    #[test]
    fn mapping_ignores_malformed_lines_without_panicking() {
        let text = "\
    int orphan -> a
not a mapping line
com.example.Broken -> z:
    1:2 -> weird
    abc:def:void run():1:2 -> q
    5:6:void run():oops -> q
    7:8:void run() -> q
    9:10:void run():30:40 -> q
:::
-> :
com.example.Good -> g:
    11:12:void ok():50:51 -> r
";
        let mapping = MappingFile::parse(text);
        assert_eq!(mapping.classes().len(), 2);
        // Only the last, complete range resolves.
        let mapped = mapping.resolve("g", "r", 11);
        assert_eq!(mapped.len(), 1);
        assert_eq!(mapped[0].line, 50);
        assert!(mapping.resolve("z", "q", 1).is_empty());
        assert!(mapping.resolve("", "", 0).is_empty());
    }

    #[test]
    fn empty_mapping_resolves_nothing() {
        let mapping = MappingFile::parse("");
        assert!(mapping.is_empty());
        assert!(mapping.classes().is_empty());
        assert!(mapping.resolve("a.b", "c", 1).is_empty());
    }

    #[test]
    fn reads_a_debuggable_manifest() {
        let xml = r#"<manifest xmlns:android="http://schemas.android.com/apk/res/android" package="com.example">
    <application android:allowBackup="false" android:debuggable="true" android:label="Demo">
        <activity android:name=".MainActivity" />
    </application>
</manifest>
"#;
        assert_eq!(parse_manifest_debuggable(xml), Some(true));
    }

    #[test]
    fn reads_a_non_debuggable_manifest_with_a_prefix_and_single_quotes() {
        let xml = "<manifest><application app:debuggable='false' app:label='Demo'/></manifest>";
        assert_eq!(parse_manifest_debuggable(xml), Some(false));
    }

    #[test]
    fn missing_debuggable_attribute_is_none() {
        assert_eq!(
            parse_manifest_debuggable("<manifest><application android:label=\"x\"/></manifest>"),
            None
        );
        assert_eq!(parse_manifest_debuggable("<manifest/>"), None);
        assert_eq!(parse_manifest_debuggable(""), None);
    }

    #[test]
    fn commented_out_and_lookalike_attributes_are_ignored() {
        let commented = "\
<!-- <application android:debuggable=\"true\"> -->
<application android:debuggableTool=\"true\" android:label=\"Demo\"/>
";
        assert_eq!(parse_manifest_debuggable(commented), None);

        let lookalike = "<application android:debuggableTool=\"true\"/>";
        assert_eq!(parse_manifest_debuggable(lookalike), None);
    }

    #[test]
    fn unterminated_manifest_tags_do_not_panic() {
        assert_eq!(parse_manifest_debuggable("<application android:debuggable=\"true\""), None);
        assert_eq!(parse_manifest_debuggable("<application"), None);
        assert_eq!(parse_manifest_debuggable("<application android:debuggable=\"true"), None);
        assert_eq!(parse_manifest_debuggable("<application android:debuggable=true>"), Some(true));
    }

    #[test]
    fn packaged_abis_are_unique_in_apk_order() {
        let entries = [
            "AndroidManifest.xml",
            "lib/x86/libapp.so",
            "lib/arm64-v8a/libapp.so",
            "lib/x86/libcrypto.so",
            "assets/data.bin",
        ];
        assert_eq!(packaged_abis(&entries), vec!["x86", "arm64-v8a"]);
    }

    #[test]
    fn native_libraries_filter_depth_and_extension() {
        let entries = [
            "lib/arm64-v8a/libapp.so",
            "lib/arm64-v8a/notes.txt",
            "lib/arm64-v8a/deeper/libapp.so",
            "lib//libapp.so",
            "lib/arm64-v8a/libcrypto.so",
            "classes.dex",
        ];
        assert_eq!(
            native_libraries(&entries),
            vec!["lib/arm64-v8a/libapp.so", "lib/arm64-v8a/libcrypto.so"]
        );
    }

    #[test]
    fn plan_is_ready_with_mapping_sources_and_symbols() {
        let facts = ApkFacts {
            debuggable: true,
            has_mapping: true,
            native_libraries: vec![
                "lib/arm64-v8a/libapp.so".to_string(),
                "lib/arm64-v8a/libcrypto.so".to_string(),
                "lib/x86_64/libapp.so".to_string(),
            ],
            native_symbols: true,
            source_roots: vec!["/src".to_string()],
        };
        let plan = plan_attachments(&facts);
        assert!(plan.ready);
        assert!(plan.warnings.is_empty());
        assert_eq!(
            plan.steps,
            vec![
                "attach JDWP to the packaged process".to_string(),
                "attach the R8/ProGuard mapping".to_string(),
                "add a symbol directory for arm64-v8a, x86_64".to_string(),
                "attach source root /src".to_string(),
            ]
        );
    }

    #[test]
    fn plan_warns_about_every_missing_piece() {
        let facts = ApkFacts {
            debuggable: false,
            has_mapping: false,
            native_libraries: vec!["lib/armeabi-v7a/libx.so".to_string()],
            native_symbols: false,
            source_roots: vec!["   ".to_string()],
        };
        let plan = plan_attachments(&facts);
        assert!(!plan.ready);
        assert!(plan.steps.is_empty());
        assert_eq!(plan.warnings.len(), 4);
        assert!(plan.warnings[0].contains("not debuggable"));
        assert!(plan.warnings[1].contains("no R8 mapping"));
        assert!(plan.warnings[2].contains("armeabi-v7a"));
        assert!(plan.warnings[3].contains("no source roots"));
    }

    #[test]
    fn plan_without_native_libraries_has_no_symbol_step() {
        let facts = ApkFacts {
            debuggable: true,
            has_mapping: false,
            native_libraries: Vec::new(),
            native_symbols: false,
            source_roots: vec!["C:/app/src".to_string()],
        };
        let plan = plan_attachments(&facts);
        assert!(plan.ready);
        assert!(plan.steps.iter().all(|step| !step.contains("symbol")));
        assert_eq!(plan.steps.len(), 2);
    }
}
