//! Test impact analysis: choose which tests a change has to rerun (catalog
//! RS-627).
//!
//! A full test run is the safe answer to every edit, and on a large Android
//! project it is also the slow one. Impact analysis uses the coverage of the
//! previous run: if a changed class was only ever covered by two tests, only
//! those two need to run again.
//!
//! ## Coverage index format
//!
//! The index is a UTF-8 text file with one test per line and fields separated
//! by tabs:
//!
//! ```text
//! # written by the test runner after a coverage-enabled run
//! com.example.NoteTest#savesNote	com/example/NoteRepository	com/example/NoteStore
//! com.example.NoteTest#rejectsBlankTitle	com/example/NoteValidator
//! com.example.LonelyTest
//! ```
//!
//! - The first field is a test identity: `class#method`, `class.method` or a
//!   bare `class` (see [`TestId::parse`]).
//! - Every further field is one covered target: a class name in either
//!   `com/example/Main` (JaCoCo) or `com.example.Main` form, a compiled
//!   `...Main.class`, or a source file path such as
//!   `app/src/main/java/com/example/Main.kt`. Source paths are reduced to the
//!   class they declare.
//! - A test with no targets is kept: the index knows the test exists but has
//!   no coverage for it. [`analyze`] reports those as blind - they cannot be
//!   excluded safely.
//! - Blank lines, lines starting with `#` and lines whose first field is not a
//!   valid identity are skipped. Duplicate targets collapse.
//!
//! ## Changed paths
//!
//! [`parse_changes`] reads the output of `git diff --name-only` or
//! `git diff --name-status`: plain paths, `M<TAB>path`, `A path`,
//! `D<TAB>path`, `R100<TAB>old<TAB>new` and quoted paths with C-style escapes.
//!
//! [`analyze`] maps every changed path to a class (or keeps the path when it
//! is not a Java/Kotlin source file) and looks it up in the index. A change
//! that matches no test is reported as unmapped: the honest response is then a
//! full run, which [`ImpactReport::requires_full_run`] signals.
//!
//! This module is std-only and self-contained so it can be compiled and tested
//! on its own (`rustc --test src/testimpact.rs`).

use std::collections::{BTreeMap, BTreeSet};

/// One test identity: a class and an optional method.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct TestId {
    /// Fully qualified class, e.g. `com.example.NoteTest`.
    pub class: String,
    /// Method or display name, e.g. `savesNote` or `savesNote[0]`.
    pub method: Option<String>,
}

impl TestId {
    /// Build an identity, dropping a blank method.
    pub fn new(class: impl Into<String>, method: Option<&str>) -> Self {
        let method = method
            .map(str::trim)
            .filter(|method| !method.is_empty())
            .map(str::to_string);
        TestId {
            class: class.into(),
            method,
        }
    }

    /// Parse a test identity.
    ///
    /// Accepted forms:
    /// - `com.example.NoteTest#savesNote` - unambiguous, preferred.
    /// - `com.example.NoteTest.savesNote` - the last dot separates the method
    ///   only when the tail looks like one (starts lowercase, with `_`, `[`
    ///   or a backtick, or is a backticked Kotlin name). `NoteTest` alone is
    ///   therefore a class, not `NoteTest` in package `com.example`.
    /// - `com.example.NoteTest` - a whole class.
    ///
    /// Parameterized display names such as `savesNote[0]` or
    /// `` `saves a note` `` are kept verbatim (minus the backticks). Empty
    /// input, an empty class, a class containing whitespace and an empty
    /// method are rejected with `None`.
    pub fn parse(text: &str) -> Option<TestId> {
        let text = text.trim();
        if text.is_empty() {
            return None;
        }

        if let Some((class, method)) = text.split_once('#') {
            let class = class.trim();
            let method = method.trim().trim_matches('`').trim();
            if !valid_class(class) || method.is_empty() {
                return None;
            }
            return Some(TestId {
                class: class.to_string(),
                method: Some(method.to_string()),
            });
        }

        match text.rsplit_once('.') {
            Some((class, tail)) if method_like(tail) => {
                let class = class.trim();
                let method = tail.trim().trim_matches('`').trim();
                if !valid_class(class) || method.is_empty() {
                    return None;
                }
                Some(TestId {
                    class: class.to_string(),
                    method: Some(method.to_string()),
                })
            }
            _ if valid_class(text) => Some(TestId {
                class: text.to_string(),
                method: None,
            }),
            _ => None,
        }
    }

    /// Canonical identity used by the index: `class#method` or `class`.
    pub fn key(&self) -> String {
        match &self.method {
            Some(method) => format!("{}#{}", self.class, method),
            None => self.class.clone(),
        }
    }

    /// Short label for a tree row: last class segment plus the method.
    pub fn label(&self) -> String {
        let class = self.class.rsplit('.').next().unwrap_or(&self.class);
        match &self.method {
            Some(method) => format!("{class}.{method}"),
            None => class.to_string(),
        }
    }

    /// The identity without a parameterization suffix: `saves[1]` -> `saves`.
    pub fn base(&self) -> TestId {
        let method = self.method.as_ref().map(|method| {
            let end = method.find('[').unwrap_or(method.len());
            method[..end].trim_end().to_string()
        });
        TestId {
            class: self.class.clone(),
            method: method.filter(|method| !method.is_empty()),
        }
    }
}

/// A class name has no whitespace; Kotlin allows spaces only in method names.
fn valid_class(class: &str) -> bool {
    !class.is_empty() && !class.chars().any(char::is_whitespace)
}

/// Heuristic for the `class.method` form: method names are usually lowercase.
fn method_like(tail: &str) -> bool {
    let tail = tail.trim();
    match tail.chars().next() {
        Some(first) => {
            first.is_ascii_lowercase()
                || first == '_'
                || first == '['
                || first == '`'
                || first.is_ascii_digit()
        }
        None => false,
    }
}

/// Per-test coverage remembered from the previous run.
///
/// Entries are sorted, so [`tests`](CoverageIndex::tests) and every report
/// built from the index come out in a stable order.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct CoverageIndex {
    entries: BTreeMap<TestId, BTreeSet<String>>,
}

impl CoverageIndex {
    /// An empty index.
    pub fn new() -> Self {
        CoverageIndex::default()
    }

    /// Parse the tab-separated index described in the module docs.
    ///
    /// Damaged lines are skipped, never rejected wholesale: a partial index
    /// still narrows a run, and a missing entry only makes the result more
    /// conservative.
    pub fn parse(text: &str) -> Self {
        let mut index = CoverageIndex::default();
        for line in text.lines() {
            let line = line.trim_end_matches('\r').trim_end();
            if line.is_empty() || line.trim_start().starts_with('#') {
                continue;
            }
            let mut fields = line.split('\t');
            let Some(identity) = fields.next() else {
                continue;
            };
            let Some(test) = TestId::parse(identity) else {
                continue;
            };
            let targets = index.entries.entry(test).or_default();
            for target in fields {
                if let Some(target) = normalize_target(target) {
                    targets.insert(target);
                }
            }
        }
        index
    }

    /// Render the index back to the documented format (sorted, one per line).
    pub fn render(&self) -> String {
        let mut out = String::new();
        for (test, targets) in &self.entries {
            out.push_str(&test.key());
            for target in targets {
                out.push('\t');
                out.push_str(target);
            }
            out.push('\n');
        }
        out
    }

    /// Record that `test` covered `target`; invalid targets are ignored.
    pub fn add(&mut self, test: TestId, target: &str) {
        if let Some(target) = normalize_target(target) {
            self.entries.entry(test).or_default().insert(target);
        }
    }

    /// Merge another index into this one (union of targets per test).
    pub fn merge(&mut self, other: &CoverageIndex) {
        for (test, targets) in &other.entries {
            self.entries
                .entry(test.clone())
                .or_default()
                .extend(targets.iter().cloned());
        }
    }

    /// True when no test has been recorded.
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Number of tests in the index.
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Number of (test, target) pairs in the index.
    pub fn pairs(&self) -> usize {
        self.entries.values().map(BTreeSet::len).sum()
    }

    /// Every test, sorted.
    pub fn tests(&self) -> Vec<&TestId> {
        self.entries.keys().collect()
    }

    /// Targets recorded for `test`, sorted; empty when the test is unknown or
    /// carried no coverage.
    pub fn targets(&self, test: &TestId) -> Vec<&str> {
        self.entries
            .get(test)
            .map(|targets| targets.iter().map(String::as_str).collect())
            .unwrap_or_default()
    }

    /// Tests that covered `target`, using the same matching as
    /// [`targets_match`].
    pub fn tests_covering(&self, target: &str) -> Vec<&TestId> {
        self.entries
            .iter()
            .filter(|(_, targets)| targets.iter().any(|covered| targets_match(covered, target)))
            .map(|(test, _)| test)
            .collect()
    }
}

/// What happened to one path in a diff.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ChangeStatus {
    /// New file (`A`, or `?` for an untracked file).
    Added,
    /// Content changed (`M`).
    Modified,
    /// Removed (`D`).
    Deleted,
    /// Moved (`R` with an optional similarity score).
    Renamed,
    /// Copied (`C` with an optional similarity score).
    Copied,
    /// File type changed, e.g. a symlink became a regular file (`T`).
    TypeChanged,
    /// Any other status letter.
    Unknown,
}

impl ChangeStatus {
    /// Map a status token such as `M`, `R100` or `?` to a status.
    pub fn parse(token: &str) -> ChangeStatus {
        match token.trim().chars().next() {
            Some('A') | Some('?') => ChangeStatus::Added,
            Some('M') => ChangeStatus::Modified,
            Some('D') => ChangeStatus::Deleted,
            Some('R') => ChangeStatus::Renamed,
            Some('C') => ChangeStatus::Copied,
            Some('T') => ChangeStatus::TypeChanged,
            _ => ChangeStatus::Unknown,
        }
    }

    /// The single-letter form used by a diff.
    pub fn letter(self) -> char {
        match self {
            ChangeStatus::Added => 'A',
            ChangeStatus::Modified => 'M',
            ChangeStatus::Deleted => 'D',
            ChangeStatus::Renamed => 'R',
            ChangeStatus::Copied => 'C',
            ChangeStatus::TypeChanged => 'T',
            ChangeStatus::Unknown => 'U',
        }
    }

    /// True for a rename or a copy, the statuses that carry two paths.
    pub fn is_rename(self) -> bool {
        matches!(self, ChangeStatus::Renamed | ChangeStatus::Copied)
    }
}

/// One changed path from a diff.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Change {
    /// What happened to the path.
    pub status: ChangeStatus,
    /// The path after the change (the only path for non-renames).
    pub path: String,
    /// The path before a rename or copy.
    pub old_path: Option<String>,
}

impl Change {
    /// A plain in-place modification, the shape of `git diff --name-only`.
    pub fn modified(path: impl Into<String>) -> Self {
        Change {
            status: ChangeStatus::Modified,
            path: path.into(),
            old_path: None,
        }
    }

    /// Every path the change touches: the old path first for renames.
    pub fn paths(&self) -> Vec<&str> {
        match &self.old_path {
            Some(old) => vec![old.as_str(), self.path.as_str()],
            None => vec![self.path.as_str()],
        }
    }
}

/// Parse `git diff --name-only` or `git diff --name-status` output.
///
/// One change is returned per non-empty, non-comment line. Status prefixes
/// (`M`, `A`, `D`, `R100`, `C75`, `T`, ...) are recognised when followed by
/// whitespace; a line without one is recorded as [`ChangeStatus::Modified`].
/// Paths may be quoted the way git quotes unusual names, with `\\`, `\"`,
/// `\t`, `\n`, `\r` and octal UTF-8 byte escapes; spaces in a plain path are
/// preserved. A rename written as `old -> new` or `old => new` on one line is
/// split as well.
pub fn parse_changes(text: &str) -> Vec<Change> {
    text.lines().filter_map(parse_change_line).collect()
}

fn parse_change_line(line: &str) -> Option<Change> {
    let line = line.trim_end_matches('\r').trim_start();
    if line.is_empty() || line.starts_with('#') {
        return None;
    }

    let mut parts = line
        .split('\t')
        .map(str::trim)
        .filter(|part| !part.is_empty());
    let first = parts.next()?;
    let (status, first_path) = match split_status(first) {
        Some((status, rest)) => (status, rest),
        None => (ChangeStatus::Modified, first),
    };

    let mut paths: Vec<String> = Vec::new();
    if !first_path.is_empty() {
        paths.push(unquote(first_path));
    }
    for part in parts {
        paths.push(unquote(part));
    }
    if paths.is_empty() {
        return None;
    }

    if status.is_rename() {
        if paths.len() >= 2 {
            return Some(Change {
                status,
                path: paths[1].clone(),
                old_path: Some(paths[0].clone()),
            });
        }
        if let Some((old, new)) = split_rename(&paths[0]) {
            return Some(Change {
                status,
                path: new,
                old_path: Some(old),
            });
        }
    }

    Some(Change {
        status,
        path: paths.remove(0),
        old_path: None,
    })
}

/// Split a leading status token (`M`, `R100`, `?`) from the rest of a field.
fn split_status(field: &str) -> Option<(ChangeStatus, &str)> {
    let field = field.trim_start();
    if field.starts_with('"') {
        return None;
    }
    let bytes = field.as_bytes();
    let letter = *bytes.first()?;
    if !matches!(
        letter,
        b'M' | b'A' | b'D' | b'R' | b'C' | b'T' | b'U' | b'X' | b'B' | b'?'
    ) {
        return None;
    }
    let mut end = 1;
    while end < bytes.len() && bytes[end].is_ascii_digit() {
        end += 1;
    }
    if end < bytes.len() && !bytes[end].is_ascii_whitespace() {
        return None;
    }
    Some((ChangeStatus::parse(&field[..end]), field[end..].trim_start()))
}

/// `old -> new` or `old => new`, the one-line rename forms.
fn split_rename(path: &str) -> Option<(String, String)> {
    for arrow in [" -> ", " => "] {
        if let Some((old, new)) = path.split_once(arrow) {
            let old = old.trim();
            let new = new.trim();
            if !old.is_empty() && !new.is_empty() {
                return Some((old.to_string(), new.to_string()));
            }
        }
    }
    None
}

/// Undo git's C-style quoting of a path field.
fn unquote(field: &str) -> String {
    let field = field.trim();
    if !(field.len() >= 2 && field.starts_with('"') && field.ends_with('"')) {
        return field.to_string();
    }

    let inner = &field[1..field.len() - 1];
    let mut bytes: Vec<u8> = Vec::new();
    let mut chars = inner.chars();
    while let Some(ch) = chars.next() {
        if ch != '\\' {
            let mut buffer = [0u8; 4];
            bytes.extend_from_slice(ch.encode_utf8(&mut buffer).as_bytes());
            continue;
        }
        match chars.next() {
            Some('n') => bytes.push(b'\n'),
            Some('t') => bytes.push(b'\t'),
            Some('r') => bytes.push(b'\r'),
            Some('"') => bytes.push(b'"'),
            Some('\\') => bytes.push(b'\\'),
            Some(digit @ '0'..='7') => {
                let mut value = digit as u32 - '0' as u32;
                for _ in 0..2 {
                    match chars.clone().next() {
                        Some(next @ '0'..='7') => {
                            value = value * 8 + (next as u32 - '0' as u32);
                            chars.next();
                        }
                        _ => break,
                    }
                }
                bytes.push(value as u8);
            }
            Some(other) => {
                bytes.push(b'\\');
                let mut buffer = [0u8; 4];
                bytes.extend_from_slice(other.encode_utf8(&mut buffer).as_bytes());
            }
            None => bytes.push(b'\\'),
        }
    }
    String::from_utf8_lossy(&bytes).into_owned()
}

/// Reduce a covered target to the name used for matching.
///
/// `com/example/Main.class`, `com\example\Main` and `com.example.Main` all
/// become `com.example.Main`. A Java/Kotlin source path becomes the class it
/// declares (via [`source_target`]); any other path keeps its normalised form
/// so it can still be compared with a changed path. Empty input returns
/// `None`.
pub fn normalize_target(target: &str) -> Option<String> {
    let target = target.trim();
    if target.is_empty() {
        return None;
    }

    let mut text = target.replace('\\', "/");
    if let Some(stripped) = text.strip_suffix(".class") {
        text = stripped.to_string();
    }

    if text.ends_with(".java") || text.ends_with(".kt") {
        if let Some(class) = source_target(&text) {
            return Some(class);
        }
        return Some(text);
    }

    if looks_like_path(&text) {
        return Some(text);
    }

    let class = text.trim_matches('.').replace('/', ".");
    if class.is_empty() {
        None
    } else {
        Some(class)
    }
}

/// True for something that names a file rather than a class.
fn looks_like_path(text: &str) -> bool {
    if text.starts_with("src/")
        || text.contains("/src/")
        || text.starts_with("./")
        || text.contains(":/")
    {
        return true;
    }
    if !text.contains('/') {
        return false;
    }
    text.rsplit('/').next().map_or(false, |last| {
        last.rsplit_once('.')
            .map_or(false, |(stem, ext)| !stem.is_empty() && ext.chars().all(|c| c.is_ascii_alphanumeric()))
    })
}

/// Class declared by a Java or Kotlin source path.
///
/// The part after the last `java` or `kotlin` directory becomes the package;
/// a path without one (`com/example/Foo.kt`, `Foo.java`) is used whole. Both
/// separators are accepted. Returns `None` for anything that is not a `.java`
/// or `.kt` file, and for empty or whitespace-containing class names.
pub fn source_target(path: &str) -> Option<String> {
    let path = path.trim().replace('\\', "/");
    let extension = if path.ends_with(".java") {
        ".java"
    } else if path.ends_with(".kt") {
        ".kt"
    } else {
        return None;
    };

    let stem = &path[..path.len() - extension.len()];
    let class_path = last_dir(stem, &["java", "kotlin"]).unwrap_or(stem);
    let class = class_path.trim_matches('/').replace('/', ".");
    if class.is_empty() || class.chars().any(char::is_whitespace) {
        return None;
    }
    Some(class)
}

/// Everything after the last directory segment named in `names`.
fn last_dir<'a>(path: &'a str, names: &[&str]) -> Option<&'a str> {
    let mut result = None;
    let mut offset = 0;
    for segment in path.split('/') {
        if names.contains(&segment) {
            let start = offset + segment.len() + 1;
            if start <= path.len() {
                result = Some(&path[start..]);
            }
        }
        offset += segment.len() + 1;
    }
    result
}

/// True when a covered target and a changed target refer to the same code.
///
/// Beyond exact equality after normalisation, two conservative relations are
/// accepted:
/// - nested classes (`Outer$Inner` against `Outer`) compile separately but
///   live in one source file, so a change to either selects both;
/// - Kotlin file facades (`FooKt` for top-level declarations in `Foo.kt`)
///   belong to the file's class.
///
/// Package prefixes never match: `com.example` is not `com.example.Main`.
pub fn targets_match(covered: &str, changed: &str) -> bool {
    let (Some(covered), Some(changed)) = (normalize_target(covered), normalize_target(changed))
    else {
        return false;
    };
    if covered == changed {
        return true;
    }
    if is_inner_of(&covered, &changed) || is_inner_of(&changed, &covered) {
        return true;
    }
    covered.strip_suffix("Kt") == Some(changed.as_str())
        || changed.strip_suffix("Kt") == Some(covered.as_str())
}

/// True when `inner` is a nested class of `outer` (`Outer` + `$Inner`).
fn is_inner_of(inner: &str, outer: &str) -> bool {
    inner
        .strip_prefix(outer)
        .map_or(false, |rest| rest.starts_with('$'))
}

/// One test selected by a change, with the changed targets that selected it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImpactedTest {
    /// The test to rerun.
    pub test: TestId,
    /// Changed classes (or paths) that covered code this test exercised.
    pub targets: Vec<String>,
}

impl ImpactedTest {
    /// Human-readable explanation for a results row.
    pub fn reason(&self) -> String {
        if self.targets.is_empty() {
            "no recorded coverage".to_string()
        } else {
            format!("covers {}", self.targets.join(", "))
        }
    }
}

/// Result of one analysis.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ImpactReport {
    /// Number of changes that were analysed.
    pub changes: usize,
    /// Tests selected by at least one changed target, sorted by identity.
    pub impacted: Vec<ImpactedTest>,
    /// Tests with coverage that no change touched.
    pub unaffected: Vec<TestId>,
    /// Tests that recorded no coverage at all. They cannot be excluded
    /// safely, so [`selection`](ImpactReport::selection) keeps them.
    pub blind: Vec<TestId>,
    /// Changed paths that matched no test; a full run is the safe answer.
    pub unmapped: Vec<String>,
}

impl ImpactReport {
    /// True when no test was selected.
    pub fn is_empty(&self) -> bool {
        self.impacted.is_empty()
    }

    /// Tests to run: impacted plus blind, sorted. Empty when nothing changed.
    pub fn selection(&self) -> Vec<&TestId> {
        if self.changes == 0 {
            return Vec::new();
        }
        let mut tests: Vec<&TestId> = self
            .impacted
            .iter()
            .map(|impacted| &impacted.test)
            .chain(self.blind.iter())
            .collect();
        tests.sort();
        tests
    }

    /// Canonical keys of [`selection`](ImpactReport::selection).
    pub fn selection_keys(&self) -> Vec<String> {
        self.selection().into_iter().map(TestId::key).collect()
    }

    /// True when the result cannot be trusted to be complete: at least one
    /// change was not mapped to any test, so everything should run.
    pub fn requires_full_run(&self) -> bool {
        self.changes > 0 && !self.unmapped.is_empty()
    }

    /// One-line counters for a status bar.
    pub fn summary(&self) -> String {
        format!(
            "{} changes: {} impacted, {} unaffected, {} blind, {} unmapped",
            self.changes,
            self.impacted.len(),
            self.unaffected.len(),
            self.blind.len(),
            self.unmapped.len()
        )
    }
}

/// Analyse changed paths against remembered coverage.
///
/// Every changed path is reduced to candidate targets (its class when it is a
/// source file, its normalised path otherwise, plus both forms of a rename's
/// old path). A test is impacted when one of its covered targets matches a
/// candidate, or when the change is in the test's own source class.
///
/// Tests that recorded no coverage are listed as blind instead of being
/// silently dropped, and changes that matched nothing are listed as unmapped.
/// With no changes nothing is selected and every test is unaffected.
pub fn analyze(index: &CoverageIndex, changes: &[Change]) -> ImpactReport {
    let mut report = ImpactReport {
        changes: changes.len(),
        ..ImpactReport::default()
    };
    if changes.is_empty() {
        report.unaffected = index.tests().into_iter().cloned().collect();
        return report;
    }

    let mut selected: BTreeMap<TestId, BTreeSet<String>> = BTreeMap::new();
    for change in changes {
        let mut candidates: BTreeSet<String> = BTreeSet::new();
        for path in change.paths() {
            if let Some(target) = source_target(path) {
                candidates.insert(target);
            }
            if let Some(target) = normalize_target(path) {
                candidates.insert(target);
            }
        }

        let mut matched = false;
        for candidate in &candidates {
            for (test, targets) in &index.entries {
                let hit = targets
                    .iter()
                    .any(|covered| targets_match(covered, candidate))
                    || targets_match(&test.class, candidate);
                if hit {
                    selected
                        .entry(test.clone())
                        .or_default()
                        .insert(candidate.clone());
                    matched = true;
                }
            }
        }
        if !matched {
            report.unmapped.push(change.path.clone());
        }
    }

    for test in index.tests() {
        match selected.remove(test) {
            Some(targets) => report.impacted.push(ImpactedTest {
                test: test.clone(),
                targets: targets.into_iter().collect(),
            }),
            None if index.targets(test).is_empty() => report.blind.push(test.clone()),
            None => report.unaffected.push(test.clone()),
        }
    }
    report
}

#[cfg(test)]
mod tests {
    use super::*;

    fn id(text: &str) -> TestId {
        TestId::parse(text).expect("test identity")
    }

    #[test]
    fn parses_test_identities() {
        let hash = id("com.example.NoteTest#savesNote");
        assert_eq!(hash.class, "com.example.NoteTest");
        assert_eq!(hash.method.as_deref(), Some("savesNote"));

        let dotted = id("com.example.NoteTest.savesNote");
        assert_eq!(dotted, hash);
        assert_eq!(dotted.key(), "com.example.NoteTest#savesNote");
        assert_eq!(dotted.label(), "NoteTest.savesNote");

        let class_only = id("com.example.NoteTest");
        assert_eq!(class_only.method, None);
        assert_eq!(class_only.label(), "NoteTest");

        let parameterized = id("NoteTest.savesNote[case=1]");
        assert_eq!(parameterized.method.as_deref(), Some("savesNote[case=1]"));
        assert_eq!(parameterized.base().method.as_deref(), Some("savesNote"));

        let backticked = id("com.example.NoteTest.`rejects a blank title`");
        assert_eq!(backticked.method.as_deref(), Some("rejects a blank title"));

        assert_eq!(
            TestId::new("com.example.NoteTest", Some("savesNote")),
            hash
        );
        assert_eq!(TestId::new("com.example.NoteTest", Some("  ")).method, None);

        assert!(TestId::parse("").is_none());
        assert!(TestId::parse("#savesNote").is_none());
        assert!(TestId::parse("com.example.NoteTest#").is_none());
        assert!(TestId::parse("bad identity").is_none());
    }

    #[test]
    fn parses_name_only_changes() {
        let changes =
            parse_changes("app/src/main/java/com/example/NoteRepository.kt\r\nREADME.md\n\n");
        assert_eq!(changes.len(), 2);
        assert_eq!(changes[0].status, ChangeStatus::Modified);
        assert_eq!(
            changes[0].path,
            "app/src/main/java/com/example/NoteRepository.kt"
        );
        assert_eq!(changes[0].old_path, None);
        assert_eq!(changes[1], Change::modified("README.md"));
    }

    #[test]
    fn parses_name_status_changes() {
        let text = "M\tapp/src/main/java/com/example/A.kt\n\
                    A\tdocs/new.md\n\
                    D\tapp/src/main/java/com/example/Old.kt\n\
                    R100\tapp/src/main/java/com/example/Before.kt\tapp/src/main/java/com/example/After.kt\n\
                    C75\tsrc/Base.kt\tsrc/Copy.kt";
        let changes = parse_changes(text);
        assert_eq!(changes.len(), 5);

        assert_eq!(changes[0].status, ChangeStatus::Modified);
        assert_eq!(changes[1].status, ChangeStatus::Added);
        assert_eq!(changes[2].status, ChangeStatus::Deleted);

        assert_eq!(changes[3].status, ChangeStatus::Renamed);
        assert_eq!(
            changes[3].old_path.as_deref(),
            Some("app/src/main/java/com/example/Before.kt")
        );
        assert_eq!(changes[3].path, "app/src/main/java/com/example/After.kt");
        assert_eq!(changes[3].paths().len(), 2);

        assert_eq!(changes[4].status, ChangeStatus::Copied);
        assert_eq!(changes[4].old_path.as_deref(), Some("src/Base.kt"));
    }

    #[test]
    fn parses_paths_with_spaces_and_quotes() {
        let changes = parse_changes(
            "\"app/src/main/java/com/example/My File.kt\"\n\
             app/src/main/java/com/example/Plain Space.kt",
        );
        assert_eq!(changes.len(), 2);
        assert_eq!(changes[0].path, "app/src/main/java/com/example/My File.kt");
        assert_eq!(
            changes[1].path,
            "app/src/main/java/com/example/Plain Space.kt"
        );
    }

    #[test]
    fn parses_git_octal_escapes() {
        // Git quotes non-ASCII paths and writes them as octal UTF-8 bytes.
        let changes = parse_changes("\"app/src/main/java/com/example/Caf\\303\\251.kt\"");
        assert_eq!(changes.len(), 1);
        assert_eq!(changes[0].path, "app/src/main/java/com/example/Café.kt");
        assert_eq!(changes[0].status, ChangeStatus::Modified);
        assert_eq!(
            source_target(&changes[0].path).as_deref(),
            Some("com.example.Café")
        );
    }

    #[test]
    fn parses_one_line_renames() {
        let changes = parse_changes("R100 app/src/main/java/com/example/Old.kt -> app/src/main/java/com/example/New.kt");
        assert_eq!(changes.len(), 1);
        assert_eq!(changes[0].status, ChangeStatus::Renamed);
        assert_eq!(
            changes[0].old_path.as_deref(),
            Some("app/src/main/java/com/example/Old.kt")
        );
        assert_eq!(changes[0].path, "app/src/main/java/com/example/New.kt");
    }

    #[test]
    fn maps_source_paths_to_classes() {
        assert_eq!(
            source_target("app/src/main/java/com/example/Foo.kt").as_deref(),
            Some("com.example.Foo")
        );
        assert_eq!(
            source_target("app\\src\\test\\kotlin\\com\\example\\FooTest.kt").as_deref(),
            Some("com.example.FooTest")
        );
        assert_eq!(source_target("Foo.java").as_deref(), Some("Foo"));
        assert_eq!(source_target("app/src/main/res/layout/main.xml"), None);
        assert_eq!(source_target("build.gradle.kts"), None);
        assert_eq!(source_target(".java"), None);
        assert_eq!(source_target("bad path/Foo.kt"), None);
    }

    #[test]
    fn normalizes_covered_targets() {
        assert_eq!(
            normalize_target("com/example/Main.class").as_deref(),
            Some("com.example.Main")
        );
        assert_eq!(
            normalize_target("com.example.Main").as_deref(),
            Some("com.example.Main")
        );
        assert_eq!(
            normalize_target("com\\example\\Main").as_deref(),
            Some("com.example.Main")
        );
        assert_eq!(
            normalize_target("app/src/main/java/com/example/Foo.kt").as_deref(),
            Some("com.example.Foo")
        );
        assert_eq!(
            normalize_target("res/layout/main.xml").as_deref(),
            Some("res/layout/main.xml")
        );
        assert_eq!(normalize_target("   "), None);
    }

    #[test]
    fn matches_related_class_names() {
        assert!(targets_match("com/example/Main", "com.example.Main"));
        assert!(targets_match("com.example.Outer$Inner", "com.example.Outer"));
        assert!(targets_match("com.example.Outer", "com.example.Outer$Inner"));
        assert!(targets_match(
            "com.example.NoteRepositoryKt",
            "com.example.NoteRepository"
        ));
        assert!(targets_match(
            "com.example.NoteRepository",
            "com.example.NoteRepositoryKt"
        ));

        assert!(!targets_match("com.example.Main", "com.example.MainTest"));
        assert!(!targets_match("com.example", "com.example.Main"));
        assert!(!targets_match("com.example.Main", "com.example.Other"));
        assert!(!targets_match("", "com.example.Main"));
    }

    #[test]
    fn coverage_index_round_trips() {
        let text = "# previous run\n\
                    com.example.NoteTest#savesNote\tcom/example/NoteRepository\tcom/example/NoteStore\n\
                    com.example.NoteTest#savesNote\tcom/example/NoteStore\n\
                    com.example.LonelyTest\n";
        let index = CoverageIndex::parse(text);
        assert_eq!(index.len(), 2);
        assert_eq!(index.pairs(), 2);
        assert_eq!(
            index.targets(&id("com.example.NoteTest#savesNote")),
            vec!["com.example.NoteRepository", "com.example.NoteStore"]
        );
        assert_eq!(
            index.targets(&id("com.example.LonelyTest")),
            Vec::<&str>::new()
        );

        let again = CoverageIndex::parse(&index.render());
        assert_eq!(index, again);
    }

    #[test]
    fn coverage_index_skips_malformed_lines() {
        let text = "\n\
                    # comment\n\
                    \tcom/example/Orphan\n\
                    com.example.Broken#\tcom/example/X\n\
                    com.example.Good#works\t\n\
                    com.example.Good#works\tcom/example/A\tcom/example/A\t\n";
        let index = CoverageIndex::parse(text);
        assert_eq!(index.len(), 1);
        assert_eq!(index.pairs(), 1);
        assert_eq!(index.tests()[0].key(), "com.example.Good#works");
    }

    #[test]
    fn coverage_index_merges_and_looks_up() {
        let mut index = CoverageIndex::new();
        index.add(id("com.example.NoteTest#savesNote"), "com/example/NoteRepository");
        index.add(id("com.example.NoteTest#savesNote"), "  ");

        let mut other = CoverageIndex::new();
        other.add(id("com.example.NoteTest#savesNote"), "com.example.NoteStore");
        other.add(id("com.example.OtherTest#reads"), "com.example.NoteStore");
        index.merge(&other);

        assert_eq!(index.pairs(), 3);
        assert_eq!(
            index.tests_covering("com/example/NoteStore"),
            vec![
                &id("com.example.NoteTest#savesNote"),
                &id("com.example.OtherTest#reads")
            ]
        );
        assert!(index.tests_covering("com/example/Missing").is_empty());
        assert!(!index.is_empty());
    }

    #[test]
    fn analyze_selects_only_tests_covering_a_change() {
        let index = CoverageIndex::parse(
            "com.example.NoteTest#savesNote\tcom/example/NoteRepository\tcom/example/NoteStore\n\
             com.example.NoteTest#rejectsBlankTitle\tcom/example/NoteValidator\n\
             com.example.UiTest#opensEditor\tcom/example/NoteEditor$Toolbar\n",
        );
        let changes = parse_changes("M\tapp/src/main/java/com/example/NoteRepository.kt");
        let report = analyze(&index, &changes);

        assert_eq!(report.changes, 1);
        assert_eq!(report.impacted.len(), 1);
        assert_eq!(report.impacted[0].test.key(), "com.example.NoteTest#savesNote");
        assert_eq!(
            report.impacted[0].targets,
            vec!["com.example.NoteRepository".to_string()]
        );
        assert_eq!(report.impacted[0].reason(), "covers com.example.NoteRepository");
        assert_eq!(report.unaffected.len(), 2);
        assert!(report.unmapped.is_empty());
        assert!(!report.requires_full_run());
        assert_eq!(
            report.selection_keys(),
            vec!["com.example.NoteTest#savesNote".to_string()]
        );
    }

    #[test]
    fn analyze_matches_inner_class_and_kotlin_facade() {
        let index = CoverageIndex::parse(
            "com.example.UiTest#opensEditor\tcom/example/NoteEditor$Toolbar\n\
             com.example.UiTest#opensEditor\tcom/example/EditorActivityKt\n",
        );
        let changes = parse_changes(
            "M\tapp/src/main/java/com/example/NoteEditor.kt\n\
             M\tapp/src/main/java/com/example/EditorActivity.kt",
        );
        let report = analyze(&index, &changes);

        assert_eq!(report.impacted.len(), 1);
        assert_eq!(report.impacted[0].test.key(), "com.example.UiTest#opensEditor");
        assert_eq!(
            report.impacted[0].targets,
            vec![
                "com.example.EditorActivity".to_string(),
                "com.example.NoteEditor".to_string()
            ]
        );
    }

    #[test]
    fn analyze_reports_unmapped_change() {
        let index =
            CoverageIndex::parse("com.example.NoteTest#savesNote\tcom/example/NoteRepository\n");
        let report = analyze(&index, &parse_changes("M\tREADME.md"));

        assert_eq!(report.unmapped, vec!["README.md".to_string()]);
        assert!(report.requires_full_run());
        assert!(report.impacted.is_empty());
    }

    #[test]
    fn analyze_reports_blind_tests() {
        let index = CoverageIndex::parse(
            "com.example.NoteTest#savesNote\tcom/example/NoteRepository\n\
             com.example.LonelyTest\n",
        );
        let report = analyze(
            &index,
            &parse_changes("M\tapp/src/main/java/com/example/NoteRepository.kt"),
        );

        assert_eq!(report.blind.len(), 1);
        assert_eq!(
            report.selection_keys(),
            vec![
                "com.example.LonelyTest".to_string(),
                "com.example.NoteTest#savesNote".to_string()
            ]
        );
    }

    #[test]
    fn analyze_without_changes_selects_nothing() {
        let index = CoverageIndex::parse(
            "com.example.NoteTest#savesNote\tcom/example/NoteRepository\n\
             com.example.LonelyTest\n",
        );
        let report = analyze(&index, &[]);

        assert_eq!(report.changes, 0);
        assert!(report.impacted.is_empty());
        assert_eq!(report.unaffected.len(), 2);
        assert!(report.selection().is_empty());
        assert!(!report.requires_full_run());
    }

    #[test]
    fn analyze_deleted_and_renamed_paths() {
        let index = CoverageIndex::parse(
            "com.example.NoteTest#savesNote\tcom/example/NoteStore\n\
             com.example.NoteTest#rejectsBlankTitle\tcom/example/NoteValidator\n",
        );
        let changes = parse_changes(
            "D\tapp/src/main/java/com/example/NoteValidator.kt\n\
             R100\tapp/src/main/java/com/example/NoteStore.kt\tapp/src/main/java/com/example/data/NoteStore.kt",
        );
        let report = analyze(&index, &changes);

        let keys: Vec<String> = report
            .impacted
            .iter()
            .map(|impacted| impacted.test.key())
            .collect();
        assert_eq!(
            keys,
            vec![
                "com.example.NoteTest#rejectsBlankTitle".to_string(),
                "com.example.NoteTest#savesNote".to_string()
            ]
        );
        assert!(report.unmapped.is_empty());
    }

    #[test]
    fn analyze_keeps_parameterized_cases_apart() {
        let index = CoverageIndex::parse(
            "com.example.NoteTest#saves[0]\tcom/example/NoteRepository\n\
             com.example.NoteTest#saves[1]\tcom/example/NoteRepository\n\
             com.example.OtherTest#reads\tcom/example/NoteStore\n",
        );
        let report = analyze(
            &index,
            &parse_changes("M\tapp/src/main/java/com/example/NoteRepository.kt"),
        );

        let keys: Vec<String> = report
            .impacted
            .iter()
            .map(|impacted| impacted.test.key())
            .collect();
        assert_eq!(
            keys,
            vec![
                "com.example.NoteTest#saves[0]".to_string(),
                "com.example.NoteTest#saves[1]".to_string()
            ]
        );
    }

    #[test]
    fn analyze_selects_a_changed_test_source() {
        let index = CoverageIndex::parse(
            "com.example.NoteTest#savesNote\tcom/example/NoteRepository\n\
             com.example.OtherTest#reads\tcom/example/NoteStore\n",
        );
        let report = analyze(
            &index,
            &parse_changes("M\tapp/src/test/java/com/example/NoteTest.kt"),
        );

        assert_eq!(report.impacted.len(), 1);
        assert_eq!(report.impacted[0].test.key(), "com.example.NoteTest#savesNote");
        assert!(report.unmapped.is_empty());
    }

    #[test]
    fn summary_counts_every_bucket() {
        let index = CoverageIndex::parse(
            "com.example.NoteTest#saves\tcom/example/Repo\n\
             com.example.Lonely\n",
        );
        let report = analyze(
            &index,
            &parse_changes("M\tapp/src/main/java/com/example/Repo.kt\nM\tREADME.md"),
        );

        assert_eq!(report.impacted[0].reason(), "covers com.example.Repo");
        assert_eq!(report.blind[0].key(), "com.example.Lonely");
        assert_eq!(
            report.summary(),
            "2 changes: 1 impacted, 0 unaffected, 1 blind, 1 unmapped"
        );
    }

    #[test]
    fn change_status_letters() {
        assert_eq!(ChangeStatus::parse("A"), ChangeStatus::Added);
        assert_eq!(ChangeStatus::parse("M"), ChangeStatus::Modified);
        assert_eq!(ChangeStatus::parse("D"), ChangeStatus::Deleted);
        assert_eq!(ChangeStatus::parse("R100"), ChangeStatus::Renamed);
        assert_eq!(ChangeStatus::parse("C75"), ChangeStatus::Copied);
        assert_eq!(ChangeStatus::parse("T"), ChangeStatus::TypeChanged);
        assert_eq!(ChangeStatus::parse("?"), ChangeStatus::Added);
        assert_eq!(ChangeStatus::parse("Z"), ChangeStatus::Unknown);
        assert_eq!(ChangeStatus::Renamed.letter(), 'R');
        assert!(ChangeStatus::Copied.is_rename());
        assert!(!ChangeStatus::Modified.is_rename());
    }

    #[test]
    fn malformed_input_never_panics() {
        let samples = [
            "",
            "\t\t\t",
            "R100",
            "R100\t",
            "\"unterminated",
            "\"\"",
            "com.example..",
            "\u{0}\u{1}",
            "\\",
            "M",
            "M\t",
            "#",
            "com.example.NoteTest#m\t\u{0}",
            "app/src/java",
            "src////java//",
            "Café\ttarget",
            "? untracked.txt",
            "=>",
            "old -> ",
        ];

        for sample in samples {
            let _ = TestId::parse(sample);
            let _ = normalize_target(sample);
            let _ = source_target(sample);
            let _ = targets_match(sample, sample);
            let _ = CoverageIndex::parse(sample);
            let _ = parse_changes(sample);

            let index = CoverageIndex::parse(sample);
            let changes = parse_changes(sample);
            let report = analyze(&index, &changes);
            let _ = report.summary();
            let _ = report.selection_keys();
            let _ = report.requires_full_run();
        }
    }
}
