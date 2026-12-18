//! JUnit XML test reports for the Test Runner.
//!
//! Gradle writes one `<testsuite>` per test class and a `<testcase>` per test,
//! with `<failure>`, `<skipped>` and `<system-out>` children. A real XML parser
//! would reject a report that is still being written; this scanner only follows
//! tags and keeps whatever it has seen, so a truncated file still yields the
//! tests that completed. Attribute order and quote style do not matter.

use std::path::{Path, PathBuf};

/// Outcome of one test case.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TestStatus {
    Passed,
    Failed,
    Skipped,
}

/// One `<testcase>` from a JUnit report.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TestCase {
    pub class: String,
    pub name: String,
    pub status: TestStatus,
    pub duration_ms: u64,
    pub failure: Option<String>,
    pub output: String,
}

/// One `<testsuite>` from a JUnit report.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TestSuite {
    pub name: String,
    pub cases: Vec<TestCase>,
    pub timestamp: Option<u64>,
}

/// Parse Gradle/JUnit XML into test suites.
///
/// The scan is deliberately tolerant: malformed or truncated tags end the
/// current fragment instead of rejecting the whole report. Suite-level
/// `system-out` is not attached to a case; a `system-out` inside a case becomes
/// that case's `output`.
pub fn parse_junit(xml: &str) -> Vec<TestSuite> {
    let mut parser = Parser {
        xml,
        suites: Vec::new(),
        stack: Vec::new(),
    };
    parser.scan();
    parser.suites
}

/// Stable display identity: `Class.method`, using the class's last segment.
pub fn identity(case: &TestCase) -> String {
    let class = case
        .class
        .rsplit(|character| character == '.' || character == '/')
        .next()
        .unwrap_or("");
    if class.is_empty() {
        case.name.clone()
    } else {
        format!("{class}.{}", case.name)
    }
}

/// Identities of every failed case, in report order.
pub fn failed(suites: &[TestSuite]) -> Vec<String> {
    suites
        .iter()
        .flat_map(|suite| suite.cases.iter())
        .filter(|case| case.status == TestStatus::Failed)
        .map(identity)
        .collect()
}

/// `(passed, failed, skipped)` over all suites.
pub fn totals(suites: &[TestSuite]) -> (usize, usize, usize) {
    let mut passed = 0;
    let mut failed = 0;
    let mut skipped = 0;
    for case in suites.iter().flat_map(|suite| suite.cases.iter()) {
        match case.status {
            TestStatus::Passed => passed += 1,
            TestStatus::Failed => failed += 1,
            TestStatus::Skipped => skipped += 1,
        }
    }
    (passed, failed, skipped)
}

/// True when `path` was modified at or after `build_started` (Unix seconds).
///
/// A stale report from an earlier run must never turn a failed build green, so
/// a missing file, an unreadable mtime or a pre-epoch timestamp is not fresh.
pub fn is_fresh(path: &std::path::Path, build_started: u64) -> bool {
    let Ok(metadata) = std::fs::metadata(path) else {
        return false;
    };
    let Ok(modified) = metadata.modified() else {
        return false;
    };
    let Ok(age) = modified.duration_since(std::time::UNIX_EPOCH) else {
        return false;
    };
    age.as_secs() >= build_started
}

/// One exported JUnit run reopened from disk.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReopenedRun {
    pub suites: Vec<TestSuite>,
    pub passed: usize,
    pub failed: usize,
    pub skipped: usize,
    /// `Class.method` identities of failed cases, in report order.
    pub failures: Vec<String>,
}

/// Read and parse one JUnit report file.
///
/// An exported run is a file the user chose, not necessarily under the build
/// directory, so nothing here requires a build: the failure text of every case
/// is available from the parsed suites.
pub fn load(path: &Path) -> Result<Vec<TestSuite>, String> {
    let text = std::fs::read_to_string(path)
        .map_err(|error| format!("could not read {}: {error}", path.display()))?;
    Ok(parse_junit(&text))
}

/// JUnit XML files directly under `directory`, sorted, for a report chooser.
///
/// Only `.xml` files are candidates; a missing or unreadable directory is
/// empty, matching the rest of the module's tolerance.
pub fn reports_in(directory: &Path) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(directory) else {
        return Vec::new();
    };
    let mut paths: Vec<PathBuf> = entries
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| {
            path.is_file()
                && path
                    .extension()
                    .map_or(false, |extension| extension.eq_ignore_ascii_case("xml"))
        })
        .collect();
    paths.sort();
    paths
}

/// Load an exported run and summarize it without executing any test.
pub fn reopen(path: &Path) -> Result<ReopenedRun, String> {
    let suites = load(path)?;
    let (passed, failed_cases, skipped) = totals(&suites);
    Ok(ReopenedRun {
        failures: failed(&suites),
        suites,
        passed,
        failed: failed_cases,
        skipped,
    })
}

/// One source declaration a result node can navigate to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Declaration {
    pub path: String,
    /// 1-based line of the declaration.
    pub line: usize,
}

/// Find the source declaration of a test case in `files`.
///
/// The JUnit identity gives `Class.method`, so a file whose name or declared
/// class matches is preferred; Kotlin `fun name(` and Java method
/// declarations are recognised. Works for passed, failed and skipped cases
/// alike - the failure text is not needed for navigation. A parameterized
/// name such as `adds[0]` is reduced to `adds`.
pub fn declaration(case: &TestCase, files: &[(String, String)]) -> Option<Declaration> {
    let class = case.class.rsplit(['.', '/']).next().unwrap_or("");
    let method = case.name.split(['[', '(']).next().unwrap_or("").trim();
    if method.is_empty() {
        return None;
    }

    for (path, text) in files {
        let class_hint = class.is_empty()
            || path.ends_with(&format!("{class}.kt"))
            || path.ends_with(&format!("{class}.java"))
            || text.contains(&format!("class {class}"));
        if !class_hint {
            continue;
        }
        for (index, line) in text.lines().enumerate() {
            if declares_method(line, method) {
                return Some(Declaration {
                    path: path.clone(),
                    line: index + 1,
                });
            }
        }
    }
    None
}

/// Whether `line` declares a method named `method`.
///
/// A declaration has the name followed by `(`, bounded on the left, and either
/// a Kotlin `fun` or a Java-style return type/modifier before it. Calls such as
/// `calc.adds()` or `assert(adds())` are rejected by the prefix shape.
fn declares_method(line: &str, method: &str) -> bool {
    let mut from = 0;
    while let Some(at) = line[from..].find(method) {
        let pos = from + at;
        let bounded = line[..pos]
            .chars()
            .next_back()
            .map_or(true, |ch| !(ch.is_alphanumeric() || ch == '_'));
        let after = line[pos + method.len()..].trim_start();
        if bounded && after.starts_with('(') {
            let prefix = line[..pos].trim_end();
            if prefix.split_whitespace().any(|token| token == "fun") {
                return true;
            }
            let java_like = !prefix.ends_with('.')
                && prefix.split_whitespace().last().map_or(false, |token| {
                    !matches!(
                        token,
                        "return" | "if" | "else" | "while" | "for" | "when" | "assert"
                    ) && token.chars().all(|ch| {
                        ch.is_alphanumeric() || matches!(ch, '_' | '<' | '>' | '[' | ']' | '.')
                    })
                });
            if java_like {
                return true;
            }
        }
        from = pos + method.len();
    }
    false
}

/// Location of a case inside `Parser::suites`.
#[derive(Clone, Copy)]
struct CaseRef {
    suite: usize,
    case: usize,
}

/// What an open XML element means to the report.
enum FrameKind {
    Suite(usize),
    Case(CaseRef),
    Failure {
        target: CaseRef,
        message: String,
        text: String,
    },
    SystemOut {
        target: CaseRef,
        text: String,
    },
    Other,
}

struct Frame<'a> {
    name: &'a str,
    kind: FrameKind,
}

struct Parser<'a> {
    xml: &'a str,
    suites: Vec<TestSuite>,
    stack: Vec<Frame<'a>>,
}

impl<'a> Parser<'a> {
    /// Walk the document, handling text, tags and XML noise.
    fn scan(&mut self) {
        let xml = self.xml;
        let mut pos = 0;

        while pos < xml.len() {
            let Some(offset) = xml[pos..].find('<') else {
                self.push_text(&xml[pos..]);
                break;
            };
            if offset > 0 {
                self.push_text(&xml[pos..pos + offset]);
                pos += offset;
            }

            let rest = &xml[pos..];
            if rest.starts_with("<!--") {
                let Some(end) = rest.find("-->") else { break };
                pos += end + 3;
                continue;
            }
            if rest.starts_with("<![CDATA[") {
                let Some(end) = rest.find("]]>") else { break };
                let start = "<![CDATA[".len();
                self.push_raw_text(&rest[start..end]);
                pos += end + 3;
                continue;
            }
            if rest.starts_with("<?") {
                let Some(end) = rest.find("?>") else { break };
                pos += end + 2;
                continue;
            }
            if rest.starts_with("<!") {
                let Some(end) = find_doctype_end(rest) else {
                    break;
                };
                pos += end;
                continue;
            }

            let Some(end) = find_tag_end(rest) else { break };
            let raw = &rest[..end];
            pos += end;
            self.tag(raw);
        }

        // EOF is just the last closing tag we did not see: flush outer frames
        // inside-out so a truncated failure still reaches its case.
        while let Some(frame) = self.stack.pop() {
            self.finish(frame);
        }
    }

    /// Interpret one complete `<...>` token.
    fn tag(&mut self, raw: &'a str) {
        let Some(body) = raw
            .strip_prefix('<')
            .and_then(|body| body.strip_suffix('>'))
        else {
            return;
        };

        if let Some(closing) = body.strip_prefix('/') {
            let name = tag_name(closing);
            if !name.is_empty() {
                self.close(name);
            }
            return;
        }

        let body = body.trim_end();
        let self_closing = body.ends_with('/');
        let content = if self_closing {
            body[..body.len() - 1].trim_end()
        } else {
            body
        };
        let name = tag_name(content);
        if name.is_empty() {
            return;
        }

        match name {
            "testsuite" => self.start_suite(name, content, self_closing),
            "testcase" => self.start_case(name, content, self_closing),
            "failure" | "error" => self.start_failure(name, content, self_closing),
            "skipped" => self.start_skipped(name, self_closing),
            "system-out" => self.start_system_out(name, self_closing),
            _ => {
                if !self_closing {
                    self.stack.push(Frame {
                        name,
                        kind: FrameKind::Other,
                    });
                }
            }
        }
    }

    fn start_suite(&mut self, name: &'a str, tag: &str, self_closing: bool) {
        let suite_name = attr_value(tag, "name")
            .map(decode_entities)
            .unwrap_or_default();
        let timestamp = attr_value(tag, "timestamp").and_then(parse_timestamp);
        let index = self.suites.len();
        self.suites.push(TestSuite {
            name: suite_name,
            cases: Vec::new(),
            timestamp,
        });
        if !self_closing {
            self.stack.push(Frame {
                name,
                kind: FrameKind::Suite(index),
            });
        }
    }

    fn start_case(&mut self, name: &'a str, tag: &str, self_closing: bool) {
        let Some(suite) = self.current_suite() else {
            if !self_closing {
                self.stack.push(Frame {
                    name,
                    kind: FrameKind::Other,
                });
            }
            return;
        };

        let class = attr_value(tag, "classname")
            .or_else(|| attr_value(tag, "class"))
            .map(decode_entities)
            .unwrap_or_default();
        let case_name = attr_value(tag, "name")
            .map(decode_entities)
            .unwrap_or_default();
        let duration_ms = attr_value(tag, "time")
            .map(parse_duration_ms)
            .unwrap_or(0);

        let Some(suite_data) = self.suites.get_mut(suite) else {
            return;
        };
        let case = suite_data.cases.len();
        suite_data.cases.push(TestCase {
            class,
            name: case_name,
            status: TestStatus::Passed,
            duration_ms,
            failure: None,
            output: String::new(),
        });

        if !self_closing {
            self.stack.push(Frame {
                name,
                kind: FrameKind::Case(CaseRef { suite, case }),
            });
        }
    }

    fn start_failure(&mut self, name: &'a str, tag: &str, self_closing: bool) {
        let message = attr_value(tag, "message")
            .map(decode_entities)
            .unwrap_or_default();
        let Some(target) = self.current_case() else {
            if !self_closing {
                self.stack.push(Frame {
                    name,
                    kind: FrameKind::Other,
                });
            }
            return;
        };

        self.set_status(target, TestStatus::Failed);
        if self_closing {
            let text = failure_text(&message, "");
            self.set_failure(target, &text);
        } else {
            self.stack.push(Frame {
                name,
                kind: FrameKind::Failure {
                    target,
                    message,
                    text: String::new(),
                },
            });
        }
    }

    fn start_skipped(&mut self, name: &'a str, self_closing: bool) {
        if let Some(target) = self.current_case() {
            self.set_status(target, TestStatus::Skipped);
        }
        if !self_closing {
            self.stack.push(Frame {
                name,
                kind: FrameKind::Other,
            });
        }
    }

    fn start_system_out(&mut self, name: &'a str, self_closing: bool) {
        if self_closing {
            return;
        }
        let kind = match self.current_case() {
            Some(target) => FrameKind::SystemOut {
                target,
                text: String::new(),
            },
            None => FrameKind::Other,
        };
        self.stack.push(Frame { name, kind });
    }

    /// Close the nearest matching element and anything left open inside it.
    fn close(&mut self, name: &str) {
        let Some(index) = self.stack.iter().rposition(|frame| frame.name == name) else {
            return;
        };
        while self.stack.len() > index {
            if let Some(frame) = self.stack.pop() {
                self.finish(frame);
            }
        }
    }

    /// Attach a finished capture frame to its case.
    fn finish(&mut self, frame: Frame<'a>) {
        match frame.kind {
            FrameKind::Failure {
                target,
                message,
                text,
            } => {
                let text = failure_text(&message, &text);
                self.set_failure(target, &text);
            }
            FrameKind::SystemOut { target, text } => {
                if let Some(case) = self.case_mut(target) {
                    case.output.push_str(&text);
                }
            }
            FrameKind::Suite(_) | FrameKind::Case(_) | FrameKind::Other => {}
        }
    }

    fn push_text(&mut self, text: &str) {
        if text.is_empty() {
            return;
        }
        let decoded = decode_entities(text);
        self.push_capture(&decoded);
    }

    fn push_raw_text(&mut self, text: &str) {
        if !text.is_empty() {
            self.push_capture(text);
        }
    }

    /// Append text to the innermost failure/system-out capture, if any.
    fn push_capture(&mut self, text: &str) {
        for frame in self.stack.iter_mut().rev() {
            match &mut frame.kind {
                FrameKind::Failure { text: buffer, .. } => {
                    buffer.push_str(text);
                    return;
                }
                FrameKind::SystemOut { text: buffer, .. } => {
                    buffer.push_str(text);
                    return;
                }
                _ => {}
            }
        }
    }

    fn current_suite(&self) -> Option<usize> {
        self.stack.iter().rev().find_map(|frame| match &frame.kind {
            FrameKind::Suite(index) => Some(*index),
            _ => None,
        })
    }

    fn current_case(&self) -> Option<CaseRef> {
        self.stack.iter().rev().find_map(|frame| match &frame.kind {
            FrameKind::Case(target) => Some(*target),
            _ => None,
        })
    }

    fn case_mut(&mut self, target: CaseRef) -> Option<&mut TestCase> {
        self.suites
            .get_mut(target.suite)?
            .cases
            .get_mut(target.case)
    }

    fn set_status(&mut self, target: CaseRef, status: TestStatus) {
        let Some(case) = self.case_mut(target) else {
            return;
        };
        match status {
            // A failure is more specific than a skip, regardless of tag order.
            TestStatus::Failed => case.status = TestStatus::Failed,
            TestStatus::Skipped => {
                if case.status != TestStatus::Failed {
                    case.status = TestStatus::Skipped;
                }
            }
            TestStatus::Passed => {}
        }
    }

    fn set_failure(&mut self, target: CaseRef, text: &str) {
        let Some(case) = self.case_mut(target) else {
            return;
        };
        let replace = match case.failure.as_deref() {
            None => true,
            Some(existing) => existing.is_empty() && !text.is_empty(),
        };
        if replace {
            case.failure = Some(text.to_string());
        }
    }
}

/// Element name at the start of a tag body.
fn tag_name(body: &str) -> &str {
    let body = body.trim_start();
    let end = body
        .find(|character: char| character.is_whitespace() || character == '/')
        .unwrap_or(body.len());
    &body[..end]
}

/// Value of `wanted`, ignoring attribute order and quote style.
fn attr_value<'a>(tag: &'a str, wanted: &str) -> Option<&'a str> {
    let mut rest = tag.trim_start();
    // Skip the element name; it is not an attribute.
    let name_end = rest
        .find(|character: char| character.is_whitespace() || character == '/')
        .unwrap_or(rest.len());
    rest = &rest[name_end..];

    loop {
        rest = rest.trim_start();
        if rest.is_empty() || rest.starts_with('/') {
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
                let end = rest
                    .find(|character: char| character.is_whitespace())
                    .unwrap_or(rest.len());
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

/// Decode the five XML entities plus numeric character references.
fn decode_entities(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;

    while let Some(amp) = rest.find('&') {
        out.push_str(&rest[..amp]);
        let after = &rest[amp + 1..];
        if let Some(semi) = after.find(';') {
            if let Some(character) = entity_char(&after[..semi]) {
                out.push(character);
                rest = &after[semi + 1..];
                continue;
            }
        }
        // Unknown or unterminated entity: keep the ampersand and move on.
        out.push('&');
        rest = after;
    }
    out.push_str(rest);
    out
}

fn entity_char(entity: &str) -> Option<char> {
    match entity {
        "amp" => Some('&'),
        "lt" => Some('<'),
        "gt" => Some('>'),
        "quot" => Some('"'),
        "apos" => Some('\''),
        _ => {
            if let Some(hex) = entity
                .strip_prefix("#x")
                .or_else(|| entity.strip_prefix("#X"))
            {
                return u32::from_str_radix(hex, 16)
                    .ok()
                    .and_then(char::from_u32);
            }
            entity
                .strip_prefix('#')
                .and_then(|decimal| decimal.parse::<u32>().ok())
                .and_then(char::from_u32)
        }
    }
}

/// JUnit `time` is seconds; the UI works in whole milliseconds.
fn parse_duration_ms(value: &str) -> u64 {
    let Ok(seconds) = value.trim().parse::<f64>() else {
        return 0;
    };
    if !seconds.is_finite() || seconds <= 0.0 {
        return 0;
    }
    let millis = seconds * 1000.0;
    if millis >= u64::MAX as f64 {
        u64::MAX
    } else {
        millis.round() as u64
    }
}

/// Keep the element body; a self-closing failure only has its message.
fn failure_text(message: &str, body: &str) -> String {
    let body = body.trim();
    if body.is_empty() {
        message.trim().to_string()
    } else {
        body.to_string()
    }
}

/// Unix seconds from a numeric attribute, or from JUnit's ISO-8601 timestamp.
fn parse_timestamp(value: &str) -> Option<u64> {
    let value = value.trim();
    if value.is_empty() {
        return None;
    }
    if value.bytes().all(|byte| byte.is_ascii_digit()) {
        return value.parse().ok();
    }
    parse_iso_timestamp(value)
}

fn parse_iso_timestamp(value: &str) -> Option<u64> {
    let (date, rest) = value
        .split_once('T')
        .or_else(|| value.split_once(' '))?;

    let mut date_parts = date.split('-');
    let year = date_parts.next()?.parse::<i64>().ok()?;
    let month = date_parts.next()?.parse::<u32>().ok()?;
    let day = date_parts.next()?.parse::<u32>().ok()?;
    if date_parts.next().is_some() {
        return None;
    }
    // The API stores Unix seconds, so dates before 1970 cannot be represented.
    if !(1970..=9999).contains(&year)
        || !(1..=12).contains(&month)
        || !(1..=31).contains(&day)
    {
        return None;
    }

    let (clock, offset) = split_timezone(rest)?;
    let clock = clock.split('.').next().unwrap_or(clock);
    let mut time_parts = clock.split(':');
    let hour = time_parts.next()?.parse::<i64>().ok()?;
    let minute = time_parts.next()?.parse::<i64>().ok()?;
    let second = time_parts.next().unwrap_or("0").parse::<i64>().ok()?;
    if time_parts.next().is_some() || hour > 23 || minute > 59 || second > 59 {
        return None;
    }

    let days = days_from_civil(year, month, day);
    let local = days
        .checked_mul(86_400)?
        .checked_add(hour * 3600 + minute * 60 + second)?;
    let utc = local.checked_sub(offset)?;
    if utc < 0 {
        return None;
    }
    u64::try_from(utc).ok()
}

/// Split `HH:MM:SS[.frac]` from a trailing `Z`, `+HH:MM` or `-HHMM`.
fn split_timezone(time: &str) -> Option<(&str, i64)> {
    if let Some(time) = time.strip_suffix('Z') {
        return Some((time, 0));
    }

    let split = time
        .char_indices()
        .find(|(index, character)| *index > 0 && (*character == '+' || *character == '-'))
        .map(|(index, _)| index);
    let Some(index) = split else {
        return Some((time, 0));
    };

    let (clock, zone) = time.split_at(index);
    let sign = if zone.starts_with('-') { -1 } else { 1 };
    let zone = &zone[1..];
    let (hours, minutes) = if let Some((hours, minutes)) = zone.split_once(':') {
        (
            hours.parse::<i64>().ok()?,
            minutes.parse::<i64>().ok()?,
        )
    } else if zone.len() == 4 && zone.bytes().all(|byte| byte.is_ascii_digit()) {
        (
            zone[..2].parse::<i64>().ok()?,
            zone[2..].parse::<i64>().ok()?,
        )
    } else if zone.len() == 2 && zone.bytes().all(|byte| byte.is_ascii_digit()) {
        (zone.parse::<i64>().ok()?, 0)
    } else {
        return None;
    };

    if hours > 23 || minutes > 59 {
        return None;
    }
    Some((clock, sign * (hours * 3600 + minutes * 60)))
}

/// Days since 1970-01-01 for a civil date (Howard Hinnant's algorithm).
fn days_from_civil(year: i64, month: u32, day: u32) -> i64 {
    let year = if month <= 2 { year - 1 } else { year };
    let era = if year >= 0 { year } else { year - 399 } / 400;
    let year_of_era = year - era * 400;
    let march_month = (i64::from(month) + 9) % 12;
    let day_of_year = (153 * march_month + 2) / 5 + i64::from(day) - 1;
    let day_of_era =
        year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    era * 146_097 + day_of_era - 719_468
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
    use std::path::PathBuf;
    use std::time::{SystemTime, UNIX_EPOCH};

    const SAMPLE: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<testsuite name="CalcTest" timestamp="1700000000">
  <testcase classname="com.example.CalcTest" name="adds" time="0.123"/>
  <testcase name='fails' classname='PlainTest' time='1.5'>
    <failure message="expected 2">java.lang.AssertionError: expected 2
  at PlainTest.fails(PlainTest.kt:12)</failure>
    <system-out>case output</system-out>
  </testcase>
  <testcase classname="com.example.CalcTest" name="skips" time="0.001">
    <skipped/>
  </testcase>
  <system-out>suite level</system-out>
</testsuite>"#;

    #[test]
    fn parses_statuses_failure_output_and_timestamp() {
        let suites = parse_junit(SAMPLE);
        assert_eq!(suites.len(), 1);
        let suite = &suites[0];
        assert_eq!(suite.name, "CalcTest");
        assert_eq!(suite.timestamp, Some(1_700_000_000));
        assert_eq!(suite.cases.len(), 3);

        assert_eq!(suite.cases[0].status, TestStatus::Passed);
        assert_eq!(suite.cases[0].duration_ms, 123);
        assert_eq!(suite.cases[0].class, "com.example.CalcTest");

        assert_eq!(suite.cases[1].status, TestStatus::Failed);
        assert_eq!(suite.cases[1].duration_ms, 1500);
        assert_eq!(suite.cases[1].class, "PlainTest");
        let failure = suite.cases[1].failure.as_deref().unwrap_or("");
        assert!(failure.contains("expected 2"));
        assert!(failure.contains("PlainTest.fails"));
        assert_eq!(suite.cases[1].output, "case output");

        assert_eq!(suite.cases[2].status, TestStatus::Skipped);
        assert_eq!(suite.cases[2].duration_ms, 1);
        assert_eq!(suite.cases[2].output, "");
    }

    #[test]
    fn identities_failed_list_and_totals() {
        let suites = parse_junit(SAMPLE);
        let cases = &suites[0].cases;

        assert_eq!(identity(&cases[0]), "CalcTest.adds");
        assert_eq!(identity(&cases[1]), "PlainTest.fails");
        assert_eq!(identity(&cases[2]), "CalcTest.skips");
        assert_eq!(failed(&suites), vec!["PlainTest.fails"]);
        assert_eq!(totals(&suites), (1, 1, 1));
    }

    #[test]
    fn parses_iso_timestamp() {
        let xml = r#"<testsuite name="Iso" timestamp="2024-01-02T03:04:05Z">
            <testcase name="ok"/>
        </testsuite>"#;
        let suites = parse_junit(xml);
        assert_eq!(suites[0].timestamp, Some(1_704_164_645));
    }

    #[test]
    fn truncated_failure_still_reaches_its_case() {
        let suites = parse_junit(
            "<testsuite name='Partial'><testcase classname='A' name='b'><failure>boom",
        );
        assert_eq!(suites.len(), 1);
        assert_eq!(suites[0].cases.len(), 1);
        assert_eq!(suites[0].cases[0].status, TestStatus::Failed);
        assert_eq!(suites[0].cases[0].failure.as_deref(), Some("boom"));
    }

    #[test]
    fn malformed_input_never_panics() {
        let inputs = [
            "",
            "<testsuite",
            "not xml at all < > </ >",
            "<testsuite><testcase classname='A' name='b'><failure message='x'>stack",
            "<testsuite><testcase time='NaN' classname='A' name='b'/>",
            "<testsuite><testcase time='-5' classname='A' name='b'/>",
            "<testsuite><testcase time='1e999' classname='A' name='b'/>",
            "<testsuite timestamp='9999-99-99T99:99:99'><testcase name='x'/></testsuite>",
            "<testsuite><testcase><failure message='x'><system-out>y</failure></testcase>",
            "<!-- open comment",
            "<![CDATA[ open cdata",
            "<!DOCTYPE testsuite [ <!ELEMENT testsuite ANY> ]><testsuite>",
        ];

        for input in inputs {
            let suites = parse_junit(input);
            let _ = totals(&suites);
            let _ = failed(&suites);
        }
    }

    #[test]
    fn stale_and_fresh_reports_use_the_build_start() {
        let path = temp_report_path("fresh");
        std::fs::write(&path, b"<testsuite/>").expect("write temp report");
        let modified = std::fs::metadata(&path)
            .and_then(|metadata| metadata.modified())
            .expect("modified time")
            .duration_since(UNIX_EPOCH)
            .expect("post-epoch mtime")
            .as_secs();

        // Equal is fresh: a report written at the build start belongs to it.
        assert!(is_fresh(&path, modified));
        assert!(is_fresh(&path, modified.saturating_sub(30)));
        assert!(!is_fresh(&path, modified + 1));

        let missing = path.with_extension("missing");
        assert!(!is_fresh(&missing, modified));

        let _ = std::fs::remove_file(&path);
    }

    fn temp_report_path(label: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|duration| duration.as_nanos())
            .unwrap_or(0);
        std::env::temp_dir().join(format!(
            "testreport_{label}_{}_{nanos}.xml",
            std::process::id()
        ))
    }

    fn temp_dir(label: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("testreport_dir_{label}_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("create temp dir");
        dir
    }

    #[test]
    fn reopens_an_exported_run_without_executing_it() {
        let dir = temp_dir("exported");
        std::fs::write(dir.join("TEST-Calc.xml"), SAMPLE).expect("write report");
        std::fs::write(dir.join("notes.txt"), "ignore").expect("write noise");

        // The chooser only offers report files.
        assert_eq!(reports_in(&dir), vec![dir.join("TEST-Calc.xml")]);

        let run = reopen(&dir.join("TEST-Calc.xml")).expect("reopen exported run");
        assert_eq!((run.passed, run.failed, run.skipped), (1, 1, 1));
        assert_eq!(run.failures, vec!["PlainTest.fails".to_string()]);
        // The failure text is available for inspection without rerunning.
        let failure = run.suites[0].cases[1].failure.as_deref().unwrap_or("");
        assert!(failure.contains("expected 2"), "{failure}");

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn missing_exported_run_reports_the_path() {
        let path = temp_report_path("missing-export");
        let error = reopen(&path).expect_err("file does not exist");
        assert!(error.contains("could not read"), "{error}");
        assert!(error.contains("missing-export"), "{error}");
        assert!(reports_in(&path).is_empty());
    }

    #[test]
    fn finds_declarations_for_every_case_status() {
        let files = vec![
            (
                "app/src/test/java/com/example/CalcTest.kt".to_string(),
                "class CalcTest {\n    @Test\n    fun adds() {\n    }\n\n    @Test\n    fun skips() {\n    }\n}\n".to_string(),
            ),
            (
                "app/src/test/java/com/example/Other.kt".to_string(),
                "class Other {\n    fun adds() {\n    }\n}\n".to_string(),
            ),
        ];
        let suites = parse_junit(
            "<testsuite name='CalcTest'>\
             <testcase classname='com.example.CalcTest' name='adds'/>\
             <testcase classname='com.example.CalcTest' name='skips'><skipped/></testcase>\
             <testcase classname='com.example.CalcTest' name='adds[0]'/>\
             <testcase classname='com.example.CalcTest' name='gone'/>\
             </testsuite>",
        );
        let cases = &suites[0].cases;

        // Passed and skipped methods are as navigable as failures.
        let adds = declaration(&cases[0], &files).expect("adds declaration");
        assert_eq!(adds.path, files[0].0);
        assert_eq!(adds.line, 3);
        let skips = declaration(&cases[1], &files).expect("skips declaration");
        assert_eq!(skips.line, 7);
        // Parameterized names reduce to the method.
        assert_eq!(
            declaration(&cases[2], &files),
            Some(Declaration {
                path: files[0].0.clone(),
                line: 3
            })
        );
        // Unknown method.
        assert_eq!(declaration(&cases[3], &files), None);
    }

    #[test]
    fn finds_java_method_declarations_but_not_calls() {
        let suites = parse_junit(
            "<testsuite><testcase classname='com.example.JavaTest' name='works'/></testsuite>",
        );
        let files = vec![(
            "app/src/test/java/com/example/JavaTest.java".to_string(),
            "class JavaTest {\n    @Test\n    public void works() {\n        helper();\n    }\n}\n"
                .to_string(),
        )];
        assert_eq!(
            declaration(&suites[0].cases[0], &files).map(|found| found.line),
            Some(3)
        );

        // A call with the same name is not a declaration.
        let call_only = vec![(
            "app/src/test/java/com/example/JavaTest.java".to_string(),
            "class JavaTest {\n    void run() {\n        works();\n    }\n}\n".to_string(),
        )];
        assert_eq!(declaration(&suites[0].cases[0], &call_only), None);
    }
}
