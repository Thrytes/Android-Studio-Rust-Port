//! Instrumented test artifact collection (catalog RS-628).
//!
//! An instrumented run leaves more than a JUnit XML report: screenshots,
//! screen recordings, per-test logcat dumps, heap dumps and traces are written
//! into the test output directory, and the report usually references them from
//! `<system-out>`. This module builds one index of those files and associates
//! each with the test that produced it, so the Test Results window can show an
//! attachment next to its failure instead of asking the developer to find the
//! file by hand.
//!
//! # Recognised inputs
//!
//! Two textual sources are parsed, both line oriented:
//!
//! - A **directory listing**: one path per line, optionally prefixed with a
//!   byte size and a tab (the output of `find . -printf '%s\t%p\n'`). Blank
//!   lines and directory rows (a trailing `/`) are skipped. Paths may use `/`
//!   or `\`.
//! - **Attachment markers**: `[[ATTACHMENT|<path>]]`, the convention used by
//!   IntelliJ-style JUnit runners and Android instrumentation reports. An
//!   optional label may follow the path: `[[ATTACHMENT|<path>|<label>]]`.
//!   `file://` URIs and percent escapes (`%20`) are accepted.
//!
//! # Association rules
//!
//! An artifact belongs to a test when its path says so:
//!
//! 1. The file stem contains `#`: `<class>#<method>[-<n>]`, for example
//!    `com.example.NoteValidatorTest#rejectsBlankTitle-1.png`. A trailing
//!    `-<digits>` is the artifact sequence number, not part of the method.
//! 2. The path contains a `tests` directory followed by at least
//!    `<class>/<method>/<file>`, for example
//!    `.../tests/com.example.NoteValidatorTest/rejectsBlankTitle/shot.png`.
//!
//! Anything else - device logcat, run-level traces - is kept as an
//! unattributed artifact. Callers that already know the test (the report
//! parsers) can associate an artifact explicitly with
//! [`ArtifactIndex::attach`].
//!
//! Every parser is total: malformed input is skipped, never panicked on.

use std::collections::BTreeMap;

/// Opening token of an attachment marker, as written into JUnit output.
pub const ATTACHMENT_MARKER: &str = "[[ATTACHMENT|";

/// Kind of a test artifact, decided from its file extension.
///
/// The order of the variants is also the order used by
/// [`ArtifactIndex::counts`], so a summary has a stable shape.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ArtifactKind {
    /// Image capture of the device screen (`png`, `jpg`, `webp`, `gif`, `bmp`).
    Screenshot,
    /// Screen recording (`mp4`, `webm`, `mkv`, `mov`, `avi`).
    Video,
    /// Captured logcat or runner output (`log`, `logcat`).
    Log,
    /// Plain text written by the test (`txt`, `md`, `csv`, `tsv`).
    Text,
    /// XML dumped by the runner or the app under test (`xml`).
    Xml,
    /// Structured JSON (`json`).
    Json,
    /// Perfetto or systrace capture (`trace`, `perfetto-trace`, `pftrace`, `etr`, `systrace`).
    Trace,
    /// JVM heap dump (`hprof`).
    HeapDump,
    /// Opaque artifact (`apk`, `aab`, `dex`, `zip`, `jar`, `bin`, `so`, ...).
    Binary,
    /// Unknown or extension-less file.
    Other,
}

impl ArtifactKind {
    /// Classify a path by its extension.
    ///
    /// Matching is case-insensitive (`Shot.PNG` is still a screenshot) and an
    /// unknown or missing extension is [`ArtifactKind::Other`], never an
    /// error: a run may attach any file it likes.
    pub fn of_path(path: &str) -> Self {
        let Some(ext) = extension(path) else {
            return Self::Other;
        };
        if ext_is(ext, &["png", "jpg", "jpeg", "webp", "gif", "bmp"]) {
            Self::Screenshot
        } else if ext_is(ext, &["mp4", "webm", "mkv", "mov", "avi"]) {
            Self::Video
        } else if ext_is(ext, &["log", "logcat"]) {
            Self::Log
        } else if ext_is(ext, &["txt", "md", "csv", "tsv"]) {
            Self::Text
        } else if ext_is(ext, &["xml"]) {
            Self::Xml
        } else if ext_is(ext, &["json"]) {
            Self::Json
        } else if ext_is(ext, &["trace", "perfetto-trace", "pftrace", "etr", "systrace"]) {
            Self::Trace
        } else if ext_is(ext, &["hprof"]) {
            Self::HeapDump
        } else if ext_is(
            ext,
            &["apk", "aab", "dex", "zip", "jar", "bin", "so", "dat", "dmp"],
        ) {
            Self::Binary
        } else {
            Self::Other
        }
    }

    /// Short human-readable name for the kind, used in summaries.
    pub fn label(self) -> &'static str {
        match self {
            Self::Screenshot => "screenshot",
            Self::Video => "video",
            Self::Log => "log",
            Self::Text => "text",
            Self::Xml => "xml",
            Self::Json => "json",
            Self::Trace => "trace",
            Self::HeapDump => "heap dump",
            Self::Binary => "binary",
            Self::Other => "file",
        }
    }

    /// Whether this kind can be shown inline in a result entry.
    ///
    /// Images, videos and text-like artifacts can; heap dumps, traces and
    /// opaque binaries need a dedicated viewer, so the result window only
    /// offers to open them externally.
    pub fn is_inline_previewable(self) -> bool {
        matches!(
            self,
            Self::Screenshot | Self::Video | Self::Log | Self::Text | Self::Xml | Self::Json
        )
    }
}

/// A test identity: the declaring class and the method.
///
/// `class` keeps whatever qualification the runner wrote (`FooTest` or
/// `com.example.FooTest`) because reports are not consistent about it, while
/// [`TestKey::label`] always shows the short form.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct TestKey {
    pub class: String,
    pub method: String,
}

impl TestKey {
    /// Build an identity from a class and a method name.
    pub fn new(class: impl Into<String>, method: impl Into<String>) -> Self {
        Self {
            class: class.into(),
            method: method.into(),
        }
    }

    /// Parse `Class#method` or `Class.method` (the method after the last dot).
    ///
    /// The plain dot form cannot express a class without a method, so pass the
    /// `#` form when the method may contain dots; `#` is tried first.
    pub fn parse(text: &str) -> Option<Self> {
        let text = text.trim();
        if text.is_empty() {
            return None;
        }
        let (class, method) = match text.split_once('#') {
            Some((class, method)) => (class, method),
            None => text.rsplit_once('.')?,
        };
        let class = class.trim();
        let method = method.trim();
        if class.is_empty() || method.is_empty() {
            None
        } else {
            Some(Self::new(class, method))
        }
    }

    /// Short display label: last class segment plus the method, e.g.
    /// `NoteValidatorTest.rejectsBlankTitle`. Inner classes (`Foo$Bar`) keep
    /// their `$` segment.
    pub fn label(&self) -> String {
        let class = self.class.rsplit('.').next().unwrap_or(&self.class);
        if self.method.is_empty() {
            class.to_string()
        } else {
            format!("{class}.{}", self.method)
        }
    }
}

/// One collected artifact and everything known about it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Artifact {
    /// Normalized path, always with `/` separators (see [`normalize_path`]).
    pub path: String,
    /// Kind derived from the path's extension.
    pub kind: ArtifactKind,
    /// Tests the artifact was associated with, in first-seen order. A shared
    /// artifact (one logcat file for a whole run) may belong to several.
    pub tests: Vec<TestKey>,
    /// Display label from an attachment marker, when the runner supplied one.
    pub label: Option<String>,
    /// Size in bytes, when a listing reported one.
    pub size: Option<u64>,
}

impl Artifact {
    /// Create an unattributed artifact for `path`.
    ///
    /// The path is normalized and the kind is derived from its extension;
    /// no test association is inferred (use an [`ArtifactIndex`] for that).
    pub fn new(path: &str) -> Self {
        let path = normalize_path(path);
        Self {
            kind: ArtifactKind::of_path(&path),
            path,
            tests: Vec::new(),
            label: None,
            size: None,
        }
    }

    /// Whether at least one test is associated with the artifact.
    pub fn is_attributed(&self) -> bool {
        !self.tests.is_empty()
    }

    /// MIME type guessed from the path's extension.
    pub fn mime(&self) -> &'static str {
        mime_of(&self.path)
    }

    /// Label of the first associated test, for compact display.
    pub fn test_label(&self) -> Option<String> {
        self.tests.first().map(TestKey::label)
    }
}

/// One file row of a parsed listing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ListedFile {
    /// Normalized path.
    pub path: String,
    /// Byte size when the row carried one (`<size>\t<path>` format).
    pub size: Option<u64>,
}

/// One parsed `[[ATTACHMENT|...]]` marker.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Marker {
    /// Normalized path (URI prefix and percent escapes resolved).
    pub path: String,
    /// Optional text after a second `|`.
    pub label: Option<String>,
}

/// Totals over an [`ArtifactIndex`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Summary {
    /// Number of distinct artifacts.
    pub total: usize,
    /// Artifacts associated with at least one test.
    pub attributed: usize,
    /// Artifacts associated with no test (run-level files).
    pub unattributed: usize,
    /// Artifacts whose kind can be previewed inline.
    pub previewable: usize,
}

/// Deduplicated collection of artifacts, keyed by normalized path.
///
/// Every insertion path ([`ArtifactIndex::from_listing`],
/// [`ArtifactIndex::from_markers`], [`ArtifactIndex::add`],
/// [`ArtifactIndex::attach`], [`ArtifactIndex::merge`]) fills missing fields
/// instead of overwriting them: a size from a listing survives a later marker
/// that only knows a label, and the first identity attached to a shared file
/// is kept alongside later ones.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ArtifactIndex {
    entries: Vec<Artifact>,
}

impl ArtifactIndex {
    /// Empty index.
    pub fn new() -> Self {
        Self::default()
    }

    /// Index a directory listing (see the module docs for the accepted rows).
    pub fn from_listing(text: &str) -> Self {
        let mut index = Self::new();
        for file in parse_listing(text) {
            index.add(&file.path, None, file.size);
        }
        index
    }

    /// Index every attachment marker found in `text`.
    ///
    /// `text` is usually a JUnit `<system-out>` block, but any text works:
    /// markers are located by their `[[ATTACHMENT|` token, not by XML
    /// structure. Malformed markers (unterminated, empty path) are ignored.
    pub fn from_markers(text: &str) -> Self {
        let mut index = Self::new();
        for marker in parse_markers(text) {
            index.add(&marker.path, marker.label.as_deref(), None);
        }
        index
    }

    /// Insert one artifact, filling only fields that are still missing.
    ///
    /// The test identity encoded in the path is associated automatically when
    /// one is recognised. An empty path is ignored.
    pub fn add(&mut self, path: &str, label: Option<&str>, size: Option<u64>) {
        let path = normalize_path(path);
        if path.is_empty() {
            return;
        }
        let inferred = identity_from_path(&path);
        let entry = self.entry(&path);
        if entry.label.is_none() {
            if let Some(label) = label.map(str::trim).filter(|label| !label.is_empty()) {
                entry.label = Some(label.to_string());
            }
        }
        if entry.size.is_none() {
            entry.size = size;
        }
        if let Some(test) = inferred {
            if !entry.tests.contains(&test) {
                entry.tests.push(test);
            }
        }
    }

    /// Associate `test` with the artifact at `path`, adding it if needed.
    ///
    /// Used by report parsers that know the owning `<testcase>` and only have
    /// an attachment path. The label is kept from the first caller that
    /// supplies one.
    pub fn attach(&mut self, test: &TestKey, path: &str, label: Option<&str>) {
        self.add(path, label, None);
        let path = normalize_path(path);
        if path.is_empty() {
            return;
        }
        let entry = self.entry(&path);
        if !entry.tests.contains(test) {
            entry.tests.push(test.clone());
        }
    }

    /// Merge another index into this one without duplicating paths.
    pub fn merge(&mut self, other: ArtifactIndex) {
        for artifact in other.entries {
            let entry = self.entry(&artifact.path);
            for test in artifact.tests {
                if !entry.tests.contains(&test) {
                    entry.tests.push(test);
                }
            }
            if entry.label.is_none() {
                entry.label = artifact.label;
            }
            if entry.size.is_none() {
                entry.size = artifact.size;
            }
        }
    }

    /// Number of distinct artifacts.
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Whether the index is empty.
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// All artifacts in first-seen order.
    pub fn artifacts(&self) -> &[Artifact] {
        &self.entries
    }

    /// Look one artifact up by path (normalized before the comparison).
    pub fn get(&self, path: &str) -> Option<&Artifact> {
        let path = normalize_path(path);
        self.entries.iter().find(|artifact| artifact.path == path)
    }

    /// Every artifact associated with `test`.
    pub fn for_test(&self, test: &TestKey) -> Vec<&Artifact> {
        self.entries
            .iter()
            .filter(|artifact| artifact.tests.contains(test))
            .collect()
    }

    /// Every artifact associated with the test named `class` + `method`.
    pub fn for_test_named(&self, class: &str, method: &str) -> Vec<&Artifact> {
        self.for_test(&TestKey::new(class, method))
    }

    /// Every artifact of one kind.
    pub fn by_kind(&self, kind: ArtifactKind) -> Vec<&Artifact> {
        self.entries
            .iter()
            .filter(|artifact| artifact.kind == kind)
            .collect()
    }

    /// Artifacts with no associated test (device logs, run-level traces).
    pub fn unattributed(&self) -> Vec<&Artifact> {
        self.entries
            .iter()
            .filter(|artifact| !artifact.is_attributed())
            .collect()
    }

    /// Count of artifacts per kind.
    pub fn counts(&self) -> BTreeMap<ArtifactKind, usize> {
        let mut counts = BTreeMap::new();
        for artifact in &self.entries {
            *counts.entry(artifact.kind).or_insert(0) += 1;
        }
        counts
    }

    /// Totals over the whole index.
    pub fn summary(&self) -> Summary {
        let mut summary = Summary::default();
        for artifact in &self.entries {
            summary.total += 1;
            if artifact.is_attributed() {
                summary.attributed += 1;
            } else {
                summary.unattributed += 1;
            }
            if artifact.kind.is_inline_previewable() {
                summary.previewable += 1;
            }
        }
        summary
    }

    /// Mutable entry for `path`, inserting a fresh artifact when absent.
    fn entry(&mut self, path: &str) -> &mut Artifact {
        let index = match self
            .entries
            .iter()
            .position(|artifact| artifact.path == path)
        {
            Some(index) => index,
            None => {
                self.entries.push(Artifact::new(path));
                self.entries.len() - 1
            }
        };
        &mut self.entries[index]
    }
}

/// Normalize a path from a listing or a marker.
///
/// - `file://` prefixes are removed (local URIs only; a host part is kept as
///   an ordinary segment).
/// - Percent escapes are decoded (`%20` becomes a space); invalid escapes are
///   left verbatim.
/// - `\` becomes `/`, repeated separators collapse (a leading `//` for UNC
///   paths is preserved) and leading `./` segments are removed.
///
/// Nothing else is canonicalized: `..` is kept as written and case is not
/// folded, because two artifacts are the same file only when the runner wrote
/// the same path.
pub fn normalize_path(raw: &str) -> String {
    let mut text = raw.trim();
    if let Some(prefix) = text.get(..7) {
        if prefix.eq_ignore_ascii_case("file://") {
            text = &text[7..];
        }
    }
    let decoded = percent_decode(text);
    let decoded = strip_windows_drive(&decoded);
    let separators = decoded.replace('\\', "/");

    let mut out = String::with_capacity(separators.len());
    let mut chars = separators.chars();
    let mut prev_slash = false;
    // Keep a leading `//` so UNC paths survive the collapse below.
    if separators.starts_with("//") {
        out.push_str("//");
        chars.next();
        chars.next();
        prev_slash = true;
    }
    for ch in chars {
        if ch == '/' {
            if prev_slash {
                continue;
            }
            prev_slash = true;
        } else {
            prev_slash = false;
        }
        out.push(ch);
    }

    let mut result = out.as_str();
    while let Some(rest) = result.strip_prefix("./") {
        result = rest;
    }
    result.to_string()
}

/// Parse a directory listing into files.
///
/// Accepted rows (see the module docs): a plain path, or `<size>\t<path>`.
/// Blank lines and rows ending in a separator are skipped; anything that is
/// not a number before the tab is ignored as a size but the path is kept.
pub fn parse_listing(text: &str) -> Vec<ListedFile> {
    let mut files = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.ends_with('/') || line.ends_with('\\') {
            continue;
        }
        let (size, path) = match line.split_once('\t') {
            Some((head, tail)) => {
                let head = head.trim();
                let size = if !head.is_empty() && head.bytes().all(|b| b.is_ascii_digit()) {
                    head.parse::<u64>().ok()
                } else {
                    None
                };
                (size, tail.trim())
            }
            None => (None, line),
        };
        let path = normalize_path(path);
        if path.is_empty() {
            continue;
        }
        files.push(ListedFile { path, size });
    }
    files
}

/// Parse every `[[ATTACHMENT|path]]` or `[[ATTACHMENT|path|label]]` marker.
///
/// Scanning is left to right and stops at an unterminated marker: everything
/// after it is part of an incomplete write and is dropped.
pub fn parse_markers(text: &str) -> Vec<Marker> {
    let mut markers = Vec::new();
    let mut rest = text;
    while let Some(start) = rest.find(ATTACHMENT_MARKER) {
        let after = &rest[start + ATTACHMENT_MARKER.len()..];
        let Some(end) = after.find("]]") else {
            break;
        };
        let body = &after[..end];
        let (path, label) = match body.split_once('|') {
            Some((path, label)) => (path, Some(label.trim())),
            None => (body, None),
        };
        let path = normalize_path(path);
        if !path.is_empty() {
            markers.push(Marker {
                path,
                label: label
                    .filter(|label| !label.is_empty())
                    .map(str::to_string),
            });
        }
        rest = &after[end + 2..];
    }
    markers
}

/// Infer the test identity encoded in an artifact path.
///
/// Implements the two rules from the module docs (`Class#method[-n]` in the
/// file stem, or `tests/<class>/<method>/<file>`); `None` when neither
/// matches. The path is normalized first, so raw Windows paths are accepted.
pub fn identity_from_path(path: &str) -> Option<TestKey> {
    let path = normalize_path(path);
    let mut segments: Vec<&str> = path.split('/').filter(|segment| !segment.is_empty()).collect();
    let file = segments.pop()?;
    let stem = match file.rsplit_once('.') {
        Some((stem, ext)) if !stem.is_empty() && !ext.is_empty() => stem,
        _ => file,
    };

    if let Some((class, rest)) = stem.split_once('#') {
        let method = strip_sequence(rest);
        if !class.is_empty() && !method.is_empty() {
            return Some(TestKey::new(class, method));
        }
    }

    let tests = segments.iter().rposition(|segment| *segment == "tests")?;
    if segments.len() >= tests + 3 {
        let class = segments[tests + 1];
        let method = segments[tests + 2];
        if !class.is_empty() && !method.is_empty() {
            return Some(TestKey::new(class, method));
        }
    }
    None
}

/// MIME type guessed from a path's extension.
///
/// Unknown extensions map to `application/octet-stream`, the same fallback a
/// generic attachment viewer uses.
pub fn mime_of(path: &str) -> &'static str {
    let Some(ext) = extension(path) else {
        return "application/octet-stream";
    };
    if ext_is(ext, &["png"]) {
        "image/png"
    } else if ext_is(ext, &["jpg", "jpeg"]) {
        "image/jpeg"
    } else if ext_is(ext, &["webp"]) {
        "image/webp"
    } else if ext_is(ext, &["gif"]) {
        "image/gif"
    } else if ext_is(ext, &["bmp"]) {
        "image/bmp"
    } else if ext_is(ext, &["mp4"]) {
        "video/mp4"
    } else if ext_is(ext, &["webm"]) {
        "video/webm"
    } else if ext_is(ext, &["mkv"]) {
        "video/x-matroska"
    } else if ext_is(ext, &["mov"]) {
        "video/quicktime"
    } else if ext_is(ext, &["xml"]) {
        "application/xml"
    } else if ext_is(ext, &["json"]) {
        "application/json"
    } else if ext_is(ext, &["md"]) {
        "text/markdown"
    } else if ext_is(ext, &["csv"]) {
        "text/csv"
    } else if ext_is(ext, &["txt", "log", "logcat", "tsv"]) {
        "text/plain"
    } else if ext_is(ext, &["apk"]) {
        "application/vnd.android.package-archive"
    } else if ext_is(ext, &["zip"]) {
        "application/zip"
    } else if ext_is(ext, &["pdf"]) {
        "application/pdf"
    } else {
        "application/octet-stream"
    }
}

/// Extension of the last path segment, lower-cased for comparison by callers.
///
/// A leading-dot name (`.gitignore`) has no extension: the stem would be
/// empty.
fn extension(path: &str) -> Option<&str> {
    let file = path.rsplit(|ch| ch == '/' || ch == '\\').next().unwrap_or(path);
    match file.rsplit_once('.') {
        Some((stem, ext)) if !stem.is_empty() && !ext.is_empty() => Some(ext),
        _ => None,
    }
}

/// Case-insensitive membership test for an extension.
fn ext_is(ext: &str, names: &[&str]) -> bool {
    names.iter().any(|name| ext.eq_ignore_ascii_case(name))
}

/// Drop a trailing `-<digits>` sequence number from a method name.
fn strip_sequence(method: &str) -> &str {
    match method.rsplit_once('-') {
        Some((base, suffix)) if !suffix.is_empty() && suffix.bytes().all(|b| b.is_ascii_digit()) => {
            base
        }
        _ => method,
    }
}

/// Remove a leading `/` before a Windows drive letter (`/C:/x` -> `C:/x`).
fn strip_windows_drive(path: &str) -> &str {
    let bytes = path.as_bytes();
    if bytes.len() >= 3 && bytes[0] == b'/' && bytes[1].is_ascii_alphabetic() && bytes[2] == b':' {
        &path[1..]
    } else {
        path
    }
}

/// Decode `%XX` escapes, leaving invalid sequences untouched.
///
/// Works on bytes so multi-byte UTF-8 survives; invalid UTF-8 produced by a
/// bad escape is replaced instead of panicking.
fn percent_decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let (Some(high), Some(low)) = (hex_value(bytes[i + 1]), hex_value(bytes[i + 2])) {
                out.push(high * 16 + low);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Value of one hexadecimal digit.
fn hex_value(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LISTING: &str = "\
build/outputs/androidTest-results/connected/debug/Pixel_7/tests/com.example.NoteValidatorTest/rejectsBlankTitle/screenshot-1.png
build/outputs/androidTest-results/connected/debug/Pixel_7/tests/com.example.NoteValidatorTest/rejectsBlankTitle/logcat.txt
build/outputs/androidTest-results/connected/debug/Pixel_7/com.example.NoteValidatorTest#acceptsTitle-2.webp
build/outputs/androidTest-results/connected/debug/Pixel_7/logcat-device.txt
12345\tbuild/outputs/androidTest-results/connected/debug/Pixel_7/traces/startup.perfetto-trace
";

    const MARKERS: &str = r#"<system-out><![CDATA[[[ATTACHMENT|C:\Work\app\build\outputs\androidTest-results\Pixel_7\tests\com.example.FooTest\testBar\shot.png]]]]></system-out>
<system-out>[[ATTACHMENT|file:///C:/Work/My%20App/build/tests/com.example.FooTest/testBar/video.mp4|screen recording]]</system-out>
<system-out>[[ATTACHMENT|build/outputs/androidTest-results/Pixel_7/logcat.txt]]</system-out>"#;

    fn key(class: &str, method: &str) -> TestKey {
        TestKey::new(class, method)
    }

    #[test]
    fn markers_parse_paths_labels_and_uris() {
        let markers = parse_markers(MARKERS);
        assert_eq!(markers.len(), 3);
        assert_eq!(
            markers[0].path,
            "C:/Work/app/build/outputs/androidTest-results/Pixel_7/tests/com.example.FooTest/testBar/shot.png"
        );
        assert_eq!(markers[0].label, None);
        assert_eq!(
            markers[1].path,
            "C:/Work/My App/build/tests/com.example.FooTest/testBar/video.mp4"
        );
        assert_eq!(markers[1].label.as_deref(), Some("screen recording"));
        assert_eq!(markers[2].path, "build/outputs/androidTest-results/Pixel_7/logcat.txt");
    }

    #[test]
    fn markers_infer_identity_from_directory_layout() {
        let index = ArtifactIndex::from_markers(MARKERS);
        let shots = index.for_test_named("com.example.FooTest", "testBar");
        assert_eq!(shots.len(), 2);
        assert!(shots.iter().any(|a| a.kind == ArtifactKind::Screenshot));
        assert!(shots.iter().any(|a| a.kind == ArtifactKind::Video));
        // The run-level logcat has no identity and stays unattributed.
        assert_eq!(index.unattributed().len(), 1);
    }

    #[test]
    fn listing_parses_plain_and_sized_rows() {
        let files = parse_listing(
            "a/b.png\n  42\tc/d.txt\r\n\ntrailing/dir/\nother\\dir\\\nnotanumber\te.log\n",
        );
        assert_eq!(
            files,
            vec![
                ListedFile {
                    path: "a/b.png".to_string(),
                    size: None
                },
                ListedFile {
                    path: "c/d.txt".to_string(),
                    size: Some(42)
                },
                ListedFile {
                    path: "e.log".to_string(),
                    size: None
                },
            ]
        );
    }

    #[test]
    fn listing_associates_by_flat_name_and_directory() {
        let index = ArtifactIndex::from_listing(LISTING);
        assert_eq!(index.len(), 5);

        let rejects = index.for_test_named("com.example.NoteValidatorTest", "rejectsBlankTitle");
        assert_eq!(rejects.len(), 2);
        assert!(rejects
            .iter()
            .all(|a| a.test_label().as_deref() == Some("NoteValidatorTest.rejectsBlankTitle")));

        let accepts = index.for_test_named("com.example.NoteValidatorTest", "acceptsTitle");
        assert_eq!(accepts.len(), 1);
        assert_eq!(accepts[0].kind, ArtifactKind::Screenshot);
        assert_eq!(accepts[0].label, None);

        // Device logcat and the run-level trace have no test in their path.
        let unattributed = index.unattributed();
        assert_eq!(unattributed.len(), 2);
        assert!(unattributed
            .iter()
            .any(|a| a.path == "build/outputs/androidTest-results/connected/debug/Pixel_7/logcat-device.txt"));
        assert!(unattributed
            .iter()
            .any(|a| a.path.ends_with("traces/startup.perfetto-trace")));

        let trace = index
            .get("build/outputs/androidTest-results/connected/debug/Pixel_7/traces/startup.perfetto-trace")
            .expect("trace must be indexed");
        assert_eq!(trace.kind, ArtifactKind::Trace);
        assert_eq!(trace.size, Some(12345));
    }

    #[test]
    fn flat_identities_strip_sequence_but_keep_parameters() {
        assert_eq!(
            identity_from_path("com.example.NoteValidatorTest#rejectsBlankTitle-1.png"),
            Some(key("com.example.NoteValidatorTest", "rejectsBlankTitle"))
        );
        assert_eq!(
            identity_from_path("FooTest#testFoo[0]-12.png"),
            Some(key("FooTest", "testFoo[0]"))
        );
        assert_eq!(identity_from_path("FooTest#testBar.webp"), Some(key("FooTest", "testBar")));
        assert_eq!(identity_from_path("#no-class.png"), None);
        assert_eq!(identity_from_path("FooTest#-1.png"), None);
        assert_eq!(identity_from_path("FooTest#testBar-notanumber.png"), Some(key("FooTest", "testBar-notanumber")));
    }

    #[test]
    fn directory_identities_need_a_tests_segment_and_method() {
        assert_eq!(
            identity_from_path("build/tests/com.example.FooTest/testBar/shot.png"),
            Some(key("com.example.FooTest", "testBar"))
        );
        assert_eq!(identity_from_path("build/tests/com.example.FooTest/shot.png"), None);
        assert_eq!(identity_from_path("build/mytests/FooTest/testBar/shot.png"), None);
        assert_eq!(identity_from_path(""), None);
    }

    #[test]
    fn merge_deduplicates_and_fills_metadata() {
        let mut index = ArtifactIndex::from_listing(
            "1234\tbuild/outputs/androidTest-results/Pixel_7/logcat.txt\n",
        );
        index.merge(ArtifactIndex::from_markers(
            "[[ATTACHMENT|build/outputs/androidTest-results/Pixel_7/logcat.txt|device log]]",
        ));
        assert_eq!(index.len(), 1);
        let artifact = index.get("build/outputs/androidTest-results/Pixel_7/logcat.txt").unwrap();
        assert_eq!(artifact.size, Some(1234));
        assert_eq!(artifact.label.as_deref(), Some("device log"));
    }

    #[test]
    fn attach_adds_explicit_identity_and_keeps_first_label() {
        let mut index = ArtifactIndex::new();
        let bar = key("com.example.FooTest", "testBar");
        let baz = key("com.example.FooTest", "testBaz");
        index.attach(&bar, "build/shots/failure.png", Some("before"));
        index.attach(&baz, "build/shots/failure.png", Some("after"));
        assert_eq!(index.len(), 1);
        let artifact = index.get("build/shots/failure.png").unwrap();
        assert_eq!(artifact.tests, vec![bar.clone(), baz.clone()]);
        assert_eq!(artifact.label.as_deref(), Some("before"));
        assert_eq!(index.for_test(&bar).len(), 1);
        assert_eq!(index.for_test(&baz).len(), 1);
    }

    #[test]
    fn kinds_and_mime_follow_the_extension() {
        let cases = [
            ("shot.PNG", ArtifactKind::Screenshot, "image/png", true),
            ("photo.jpg", ArtifactKind::Screenshot, "image/jpeg", true),
            ("clip.mp4", ArtifactKind::Video, "video/mp4", true),
            ("logcat.log", ArtifactKind::Log, "text/plain", true),
            ("dump.xml", ArtifactKind::Xml, "application/xml", true),
            ("data.json", ArtifactKind::Json, "application/json", true),
            ("heap.hprof", ArtifactKind::HeapDump, "application/octet-stream", false),
            ("run.perfetto-trace", ArtifactKind::Trace, "application/octet-stream", false),
            ("app.apk", ArtifactKind::Binary, "application/vnd.android.package-archive", false),
            ("noext", ArtifactKind::Other, "application/octet-stream", false),
            (".hidden", ArtifactKind::Other, "application/octet-stream", false),
        ];
        for (path, kind, mime, previewable) in cases {
            assert_eq!(ArtifactKind::of_path(path), kind, "{path}");
            assert_eq!(mime_of(path), mime, "{path}");
            assert_eq!(kind.is_inline_previewable(), previewable, "{path}");
        }
    }

    #[test]
    fn paths_are_normalized() {
        assert_eq!(normalize_path("  ./a//b\\c.png  "), "a/b/c.png");
        assert_eq!(normalize_path("file:///C:/Users/My%20App/x.png"), "C:/Users/My App/x.png");
        assert_eq!(normalize_path("\\\\server\\share\\x.png"), "//server/share/x.png");
        assert_eq!(normalize_path("a/%zz/%1.png"), "a/%zz/%1.png");
        assert_eq!(normalize_path(""), "");
    }

    #[test]
    fn counts_and_summary_are_stable() {
        let index = ArtifactIndex::from_listing(LISTING);
        let counts = index.counts();
        assert_eq!(counts.get(&ArtifactKind::Screenshot), Some(&2));
        assert_eq!(counts.get(&ArtifactKind::Text), Some(&2));
        assert_eq!(counts.get(&ArtifactKind::Trace), Some(&1));
        let summary = index.summary();
        assert_eq!(summary.total, 5);
        assert_eq!(summary.attributed, 3);
        assert_eq!(summary.unattributed, 2);
        assert_eq!(summary.previewable, 4);
    }

    #[test]
    fn malformed_input_never_panics() {
        let long = "a".repeat(10_000);
        let inputs = [
            "",
            "\0",
            "[[ATTACHMENT|",
            "[[ATTACHMENT|]]",
            "[[ATTACHMENT|a.png]] [[ATTACHMENT|b.png",
            "[[ATTACHMENT|%zz%1\0é😀]]",
            &long,
        ];
        for input in inputs {
            let _ = parse_markers(input);
            let _ = parse_listing(input);
            let _ = identity_from_path(input);
            let _ = normalize_path(input);
            let mut index = ArtifactIndex::new();
            index.add(input, Some("label"), Some(1));
            index.attach(&key("FooTest", "testBar"), input, None);
            let _ = index.summary();
        }
        assert_eq!(parse_markers("[[ATTACHMENT|]]").len(), 0);
        assert_eq!(parse_markers("[[ATTACHMENT|a.png").len(), 0);
        assert_eq!(TestKey::parse(""), None);
        assert_eq!(TestKey::parse("no-dot"), None);
        assert_eq!(TestKey::parse("#method"), None);
    }

    #[test]
    fn test_key_parses_and_labels() {
        assert_eq!(
            TestKey::parse("com.example.FooTest#testBar"),
            Some(key("com.example.FooTest", "testBar"))
        );
        assert_eq!(
            TestKey::parse("com.example.FooTest.testBar"),
            Some(key("com.example.FooTest", "testBar"))
        );
        assert_eq!(key("com.example.FooTest", "testBar").label(), "FooTest.testBar");
        assert_eq!(key("FooTest$Inner", "x").label(), "FooTest$Inner.x");
    }
}
