//! Gradle deprecation warnings: attribute each warning to the build script or
//! plugin that produced it (catalog RS-519).
//!
//! Gradle's console output mixes one summary line with individual warnings, and
//! the useful part of a warning - which script or plugin is to blame - is buried
//! in prose, quoted paths and stack frames. This module parses that text into a
//! [`DeprecationReport`] so a tool window can group warnings by origin.
//!
//! Understood shapes (all matched case-insensitively where sensible):
//!
//! - **Summary**: `Deprecated Gradle features were used in this build, making
//!   it incompatible with Gradle 9.0.` The version after `incompatible with
//!   Gradle` is captured in [`Summary::incompatible_with`].
//! - **Hint**: any line containing `--warning-mode` sets [`Summary::hint`].
//! - **Warning**: a block of consecutive non-blank lines whose first line
//!   contains `deprecat`. The first line is the message; later lines are
//!   scanned for an origin and, when they carry none, kept as
//!   [`Deprecation::details`].
//! - **Location**: `Location: build file 'C:\app\build.gradle.kts' line: 42`,
//!   `'C:\app\build.gradle':12:5`, `file:///C:/app/build.gradle.kts:5:18`, or
//!   any text naming a `.gradle` / `.gradle.kts` path, quoted or bare.
//! - **Plugin**: `Plugin 'com.android.application'`, `in plugin 'x'`, or
//!   `plugin com.foo.Bar` (an unquoted name must contain a dot).
//! - **Stack frame**: an `at pkg.Class.method(File.java:12)` line.
//!
//! Because Gradle prints a location or a stack trace after a blank line, a
//! following block that is a `Location:` line, an origin line or nothing but
//! stack frames is merged into the previous warning.
//!
//! Origin precedence is build script, then plugin, then stack frame. Malformed
//! text is never fatal: a truncated path, an unterminated quote or unrelated
//! output simply yields fewer origins.

/// Where a deprecation warning came from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Origin {
    /// A Gradle build script (`.gradle` or `.gradle.kts`). `line` and
    /// `column` are 1-based and present only when Gradle reported them.
    BuildScript {
        /// Path exactly as it appeared in the output.
        path: String,
        /// 1-based line number, when known.
        line: Option<u32>,
        /// 1-based column, when known.
        column: Option<u32>,
    },
    /// A named Gradle plugin, for example `com.android.application`.
    Plugin {
        /// Plugin id or implementation name.
        name: String,
    },
    /// A JVM stack frame, kept when no script or plugin is named.
    StackFrame {
        /// The trimmed frame, for example `at build_x(App/build.gradle:12)`.
        frame: String,
    },
}

impl Origin {
    /// Short category name: `"build script"`, `"plugin"` or `"stack frame"`.
    pub fn kind(&self) -> &'static str {
        match self {
            Origin::BuildScript { .. } => "build script",
            Origin::Plugin { .. } => "plugin",
            Origin::StackFrame { .. } => "stack frame",
        }
    }

    /// One-line description suitable for a list row: the path with its
    /// position, the plugin name, or the frame text.
    pub fn describe(&self) -> String {
        match self {
            Origin::BuildScript {
                path,
                line,
                column,
            } => {
                let mut out = path.clone();
                if let Some(line) = line {
                    out.push(':');
                    out.push_str(&line.to_string());
                    if let Some(column) = column {
                        out.push(':');
                        out.push_str(&column.to_string());
                    }
                }
                out
            }
            Origin::Plugin { name } => format!("plugin {name}"),
            Origin::StackFrame { frame } => frame.clone(),
        }
    }
}

/// One individual deprecation warning.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Deprecation {
    /// The first line of the warning block.
    pub message: String,
    /// Continuation lines that carried no origin (reasons, advice, counts).
    pub details: Vec<String>,
    /// The best origin found for this warning, if any.
    pub origin: Option<Origin>,
}

impl Deprecation {
    /// A label for the origin, or `"unknown origin"` when nothing was found.
    pub fn origin_label(&self) -> String {
        match &self.origin {
            Some(origin) => origin.describe(),
            None => "unknown origin".to_string(),
        }
    }

    /// The build-script path, when the origin is a script.
    pub fn script_path(&self) -> Option<&str> {
        match &self.origin {
            Some(Origin::BuildScript { path, .. }) => Some(path),
            _ => None,
        }
    }

    /// The plugin name, when the origin is a plugin.
    pub fn plugin_name(&self) -> Option<&str> {
        match &self.origin {
            Some(Origin::Plugin { name }) => Some(name),
            _ => None,
        }
    }

    /// Whether any origin was found at all.
    pub fn is_attributed(&self) -> bool {
        self.origin.is_some()
    }

    fn absorb_line(&mut self, line: &str) {
        if let Some(candidate) = origin_from(line.trim()) {
            let keep = match &self.origin {
                None => true,
                Some(current) => origin_rank(&candidate) < origin_rank(current),
            };
            if keep {
                self.origin = Some(candidate);
            }
        }
    }
}

/// The `Deprecated Gradle features ...` trailer of a build.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Summary {
    /// Gradle version the build is incompatible with, for example `"9.0"`.
    pub incompatible_with: Option<String>,
    /// Whether Gradle pointed at `--warning-mode all`.
    pub hint: bool,
}

impl Summary {
    /// The version this build is incompatible with.
    pub fn target_version(&self) -> Option<&str> {
        self.incompatible_with.as_deref()
    }

    /// Whether the `--warning-mode all` hint was seen.
    pub fn has_hint(&self) -> bool {
        self.hint
    }
}

/// Everything parsed out of one Gradle console log.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DeprecationReport {
    /// Individual warnings in the order Gradle printed them.
    pub warnings: Vec<Deprecation>,
    /// The build-level summary, when present.
    pub summary: Option<Summary>,
}

impl DeprecationReport {
    /// Parse a full Gradle log (or a fragment of one).
    pub fn parse(output: &str) -> Self {
        parse(output)
    }

    /// The individual warnings.
    pub fn warnings(&self) -> &[Deprecation] {
        &self.warnings
    }

    /// The build-level summary.
    pub fn summary(&self) -> Option<&Summary> {
        self.summary.as_ref()
    }

    /// Whether nothing at all was found.
    pub fn is_empty(&self) -> bool {
        self.warnings.is_empty() && self.summary.is_none()
    }

    /// Warnings attributed to a build script.
    pub fn script_warnings(&self) -> Vec<&Deprecation> {
        self.warnings
            .iter()
            .filter(|warning| warning.script_path().is_some())
            .collect()
    }

    /// Warnings attributed to a plugin.
    pub fn plugin_warnings(&self) -> Vec<&Deprecation> {
        self.warnings
            .iter()
            .filter(|warning| warning.plugin_name().is_some())
            .collect()
    }

    /// Warnings with no origin.
    pub fn unattributed(&self) -> Vec<&Deprecation> {
        self.warnings
            .iter()
            .filter(|warning| !warning.is_attributed())
            .collect()
    }
}

/// Parse Gradle output into a [`DeprecationReport`].
pub fn parse(output: &str) -> DeprecationReport {
    let mut report = DeprecationReport::default();
    let mut block: Vec<String> = Vec::new();
    let mut summary_tail = false;

    for raw in output.lines() {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            flush_block(&mut block, &mut report);
            summary_tail = false;
            continue;
        }
        if is_summary_line(trimmed) {
            flush_block(&mut block, &mut report);
            let summary = report.summary.get_or_insert_with(Summary::default);
            if summary.incompatible_with.is_none() {
                summary.incompatible_with = version_after_incompatible(trimmed);
            }
            if trimmed.contains("--warning-mode") {
                summary.hint = true;
            }
            summary_tail = true;
            continue;
        }
        if trimmed.contains("--warning-mode") {
            flush_block(&mut block, &mut report);
            report
                .summary
                .get_or_insert_with(Summary::default)
                .hint = true;
            summary_tail = true;
            continue;
        }
        if summary_tail {
            // The URL and prose Gradle prints under the summary.
            continue;
        }
        block.push(raw.to_string());
    }
    flush_block(&mut block, &mut report);
    report
}

fn is_summary_line(line: &str) -> bool {
    line.to_ascii_lowercase()
        .contains("deprecated gradle features were used")
}

fn version_after_incompatible(line: &str) -> Option<String> {
    let lower = line.to_ascii_lowercase();
    let position = lower.find("incompatible with")?;
    let rest = &line[position + "incompatible with".len()..];
    let rest_lower = rest.to_ascii_lowercase();
    let gradle = rest_lower.find("gradle")?;
    let after = &rest[gradle + "gradle".len()..];
    let start = after.find(|c: char| c.is_ascii_digit())?;
    let version: String = after[start..]
        .chars()
        .take_while(|c| c.is_ascii_alphanumeric() || *c == '.' || *c == '-')
        .collect();
    let version = version.trim_end_matches(|c| c == '.' || c == '-');
    if version.is_empty() {
        None
    } else {
        Some(version.to_string())
    }
}

fn flush_block(block: &mut Vec<String>, report: &mut DeprecationReport) {
    if block.is_empty() {
        return;
    }
    let lines = std::mem::take(block);
    let first = lines[0].trim().to_string();
    let first_is_warning = first.to_ascii_lowercase().contains("deprecat");

    if !first_is_warning {
        let is_location = first.to_ascii_lowercase().starts_with("location:");
        let all_frames = lines.iter().all(|line| {
            let text = line.trim();
            text.starts_with("at ") && text.contains('(')
        });
        let continues_origin = origin_from(&first).is_some();
        if is_location || all_frames || continues_origin {
            if let Some(last) = report.warnings.last_mut() {
                for line in &lines {
                    absorb_or_detail(last, line);
                }
            }
        }
        return;
    }

    let mut warning = Deprecation {
        message: first.clone(),
        details: Vec::new(),
        origin: None,
    };
    warning.absorb_line(&first);
    for line in &lines[1..] {
        absorb_or_detail(&mut warning, line);
    }
    report.warnings.push(warning);
}

fn absorb_or_detail(warning: &mut Deprecation, line: &str) {
    let text = line.trim();
    if text.is_empty() {
        return;
    }
    if origin_from(text).is_some() {
        warning.absorb_line(text);
    } else {
        warning.details.push(text.to_string());
    }
}

fn origin_from(text: &str) -> Option<Origin> {
    if let Some((path, line, column)) = find_script_location(text) {
        return Some(Origin::BuildScript {
            path,
            line,
            column,
        });
    }
    if let Some(name) = find_plugin(text) {
        return Some(Origin::Plugin { name });
    }
    find_frame(text).map(|frame| Origin::StackFrame { frame })
}

fn origin_rank(origin: &Origin) -> u8 {
    match origin {
        Origin::BuildScript { .. } => 0,
        Origin::Plugin { .. } => 1,
        Origin::StackFrame { .. } => 2,
    }
}

/// Find a Gradle script path with an optional `:line[:column]` position.
fn find_script_location(text: &str) -> Option<(String, Option<u32>, Option<u32>)> {
    let lower = text.to_ascii_lowercase();

    // `file:///C:/app/build.gradle.kts:5:18` (Kotlin DSL diagnostics).
    if let Some(position) = lower.find("file://") {
        let after = position + "file://".len();
        let rest = &text[after..];
        let end = rest
            .find(|c: char| {
                c.is_whitespace() || matches!(c, '\'' | '"' | '`' | '(' | ')' | '[' | ']')
            })
            .unwrap_or(rest.len());
        if let Some((path, line, column)) = parse_script_at(&rest[..end]) {
            return Some((strip_uri_prefix(path), line, column));
        }
    }

    // Quoted paths, which may contain spaces.
    for (start, end) in quoted_spans(text) {
        if start >= end || end > text.len() {
            continue;
        }
        if let Some((path, line, column)) = parse_script_at(&text[start..end]) {
            if line.is_none() {
                let (line, column) = position_after(&text[end..]);
                return Some((path, line, column));
            }
            return Some((path, line, column));
        }
    }

    // Bare paths: `C:\app\build.gradle:12`.
    if let Some((marker_start, _)) = marker_span(&lower) {
        let mut start = marker_start;
        while start > 0 {
            let previous = text[..start].chars().next_back().unwrap_or(' ');
            if previous.is_whitespace()
                || matches!(
                    previous,
                    '\'' | '"' | '`' | '(' | ')' | '[' | ']' | '<' | '>' | '=' | ',' | ';'
                )
            {
                break;
            }
            start -= previous.len_utf8();
        }
        if let Some(location) = parse_script_at(&text[start..]) {
            return Some(location);
        }
    }

    None
}

/// Byte ranges of the text between matching quote characters. An unterminated
/// quote spans to the end of the text.
fn quoted_spans(text: &str) -> Vec<(usize, usize)> {
    let mut spans = Vec::new();
    let mut open: Option<(usize, u8)> = None;
    for (index, byte) in text.bytes().enumerate() {
        match open {
            None => {
                if matches!(byte, b'\'' | b'"' | b'`') {
                    open = Some((index, byte));
                }
            }
            Some((start, quote)) => {
                if byte == quote {
                    spans.push((start + 1, index));
                    open = None;
                }
            }
        }
    }
    if let Some((start, _)) = open {
        spans.push((start + 1, text.len()));
    }
    spans
}

/// Span of the first `.gradle` / `.gradle.kts` marker in `lower`.
fn marker_span(lower: &str) -> Option<(usize, usize)> {
    let mut search = 0;
    while search < lower.len() {
        let found = lower[search..].find(".gradle")?;
        let start = search + found;
        let mut end = start + ".gradle".len();
        if lower[end..].starts_with(".kts") {
            end += ".kts".len();
        }
        // A real script path ends at the extension or is followed by a
        // position, quote, bracket or whitespace. `org.gradle.api` is a
        // package name, not a script, so a following `.` disqualifies it.
        let next_ok = lower[end..].chars().next().map_or(true, |c| {
            c.is_whitespace()
                || matches!(
                    c,
                    ':' | '\'' | '"' | '`' | ')' | '(' | ',' | ';' | ']' | '[' | '>' | '<' | '='
                )
        });
        if next_ok {
            return Some((start, end));
        }
        search = end;
    }
    None
}

/// Parse a script path from the start of `text`, plus a position that follows
/// the extension (`:12:5` or `line: 12`).
fn parse_script_at(text: &str) -> Option<(String, Option<u32>, Option<u32>)> {
    let lower = text.to_ascii_lowercase();
    let (_, end) = marker_span(&lower)?;
    let mut start = 0;
    while start < end {
        let Some(c) = text[start..].chars().next() else {
            break;
        };
        if c.is_whitespace()
            || matches!(
                c,
                '\'' | '"' | '`' | '(' | '[' | '<' | '=' | ',' | ';' | '>'
            )
        {
            start += c.len_utf8();
        } else {
            break;
        }
    }
    if start >= end {
        return None;
    }
    let path = text[start..end].to_string();
    let (line, column) = position_after(&text[end..]);
    Some((path, line, column))
}

/// Find `:line[:column]` in the text that follows a path.
fn position_after(rest: &str) -> (Option<u32>, Option<u32>) {
    let bytes = rest.as_bytes();
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b':' {
            let mut digit = index + 1;
            while digit < bytes.len() && bytes[digit] == b' ' {
                digit += 1;
            }
            let start = digit;
            while digit < bytes.len() && bytes[digit].is_ascii_digit() {
                digit += 1;
            }
            if digit > start {
                let line = rest[start..digit].parse::<u32>().ok();
                let mut column = None;
                if digit < bytes.len() && bytes[digit] == b':' {
                    let mut col_digit = digit + 1;
                    let col_start = col_digit;
                    while col_digit < bytes.len() && bytes[col_digit].is_ascii_digit() {
                        col_digit += 1;
                    }
                    if col_digit > col_start {
                        column = rest[col_start..col_digit].parse::<u32>().ok();
                    }
                }
                return (line, column);
            }
        }
        index += 1;
    }
    (None, None)
}

/// `/C:/app` from a `file:///` URI becomes `C:/app`.
fn strip_uri_prefix(path: String) -> String {
    if let Some(rest) = path.strip_prefix('/') {
        let bytes = rest.as_bytes();
        if bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
            return rest.to_string();
        }
    }
    path
}

/// Find a plugin id: quoted after the word `plugin(s)`, or an unquoted dotted
/// token.
fn find_plugin(text: &str) -> Option<String> {
    let lower = text.to_ascii_lowercase();
    let bytes = lower.as_bytes();
    let mut search = 0;
    while let Some(offset) = lower[search..].find("plugin") {
        let word = search + offset;
        let mut index = word + "plugin".len();
        if bytes.get(index) == Some(&b's') {
            index += 1;
        }
        while index < bytes.len() && bytes[index].is_ascii_whitespace() {
            index += 1;
        }
        if index < bytes.len() && matches!(bytes[index], b':' | b'=') {
            index += 1;
            while index < bytes.len() && bytes[index].is_ascii_whitespace() {
                index += 1;
            }
        }
        if index < bytes.len() {
            let byte = bytes[index];
            if matches!(byte, b'\'' | b'"' | b'`') {
                let start = index + 1;
                let mut end = start;
                while end < bytes.len() && bytes[end] != byte {
                    end += 1;
                }
                let name = text[start..end].trim();
                if is_plausible_plugin_name(name) {
                    return Some(name.to_string());
                }
            } else {
                let start = index;
                let mut end = start;
                while end < bytes.len()
                    && (bytes[end].is_ascii_alphanumeric()
                        || matches!(bytes[end], b'.' | b'_' | b'-'))
                {
                    end += 1;
                }
                let name = &text[start..end];
                if name.contains('.') && is_plausible_plugin_name(name) {
                    return Some(name.to_string());
                }
            }
        }
        search = word + "plugin".len();
    }
    None
}

fn is_plausible_plugin_name(name: &str) -> bool {
    if name.is_empty()
        || name.starts_with('.')
        || name.ends_with('.')
        || name.contains('/')
        || name.contains('\\')
        || name.contains(' ')
    {
        return false;
    }
    let lower = name.to_ascii_lowercase();
    !(lower.ends_with(".jar")
        || lower.ends_with(".zip")
        || lower.ends_with(".gradle")
        || lower.ends_with(".kts")
        || lower.ends_with(".xml"))
}

fn find_frame(text: &str) -> Option<String> {
    let trimmed = text.trim();
    if trimmed.starts_with("at ") && trimmed.contains('(') {
        Some(trimmed.to_string())
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn script_origin(warning: &Deprecation) -> (&str, Option<u32>, Option<u32>) {
        match &warning.origin {
            Some(Origin::BuildScript {
                path,
                line,
                column,
            }) => (path.as_str(), *line, *column),
            other => panic!("expected a build-script origin, got {other:?}"),
        }
    }

    #[test]
    fn empty_and_blank_input_yields_empty_report() {
        assert!(parse("").is_empty());
        assert!(parse("   \n\t\n\r\n").is_empty());
        assert!(parse("\u{0}\u{1}\u{feff}").is_empty());
    }

    #[test]
    fn summary_captures_version_hint_and_swallows_tail() {
        let output = "Deprecated Gradle features were used in this build, making it incompatible with Gradle 9.0.\n\
                      \n\
                      You can use '--warning-mode all' to show the individual deprecation warnings and determine if they come from your own scripts or plugins.\n\
                      \n\
                      For more on this, please refer to https://docs.gradle.org/8.5/userguide/command_line_interface.html in the Gradle documentation.\n";
        let report = parse(output);
        let summary = report.summary().expect("summary");
        assert_eq!(summary.target_version(), Some("9.0"));
        assert!(summary.has_hint());
        assert!(report.warnings().is_empty());
    }

    #[test]
    fn summary_without_version_still_parses() {
        let report = parse("Deprecated Gradle features were used in this build.\n");
        assert_eq!(report.summary().and_then(|s| s.incompatible_with.clone()), None);
        assert!(!report.summary().unwrap().hint);
    }

    #[test]
    fn hint_line_alone_creates_summary() {
        let report = parse("You can use '--warning-mode all' to show the individual deprecation warnings.\n");
        assert!(report.summary().unwrap().hint);
    }

    #[test]
    fn location_block_after_blank_line_merges_into_warning() {
        let output = "The Project.getConvention() method has been deprecated. This is scheduled to be removed in Gradle 9.0.\n\
                      \n\
                      Location: build file 'C:\\Users\\dev\\MyApp\\app\\build.gradle.kts' line: 42\n";
        let report = parse(output);
        assert_eq!(report.warnings().len(), 1);
        let (path, line, column) = script_origin(&report.warnings()[0]);
        assert_eq!(path, "C:\\Users\\dev\\MyApp\\app\\build.gradle.kts");
        assert_eq!(line, Some(42));
        assert_eq!(column, None);
        assert_eq!(
            report.warnings()[0].origin_label(),
            "C:\\Users\\dev\\MyApp\\app\\build.gradle.kts:42"
        );
    }

    #[test]
    fn quoted_path_with_spaces_and_column() {
        let output = "Using the buildDir property has been deprecated.\n\
                      \n\
                      Location: build file 'C:\\Users\\Dev Name\\app\\build.gradle':12:5\n";
        let report = parse(output);
        let (path, line, column) = script_origin(&report.warnings()[0]);
        assert_eq!(path, "C:\\Users\\Dev Name\\app\\build.gradle");
        assert_eq!(line, Some(12));
        assert_eq!(column, Some(5));
    }

    #[test]
    fn kotlin_dsl_file_uri_warning() {
        let output = "w: file:///C:/proj/app/build.gradle.kts:5:18: 'kotlinOptions' is deprecated. Please use compilerOptions instead.\n";
        let report = parse(output);
        assert_eq!(report.warnings().len(), 1);
        let warning = &report.warnings()[0];
        let (path, line, column) = script_origin(warning);
        assert_eq!(path, "C:/proj/app/build.gradle.kts");
        assert_eq!(line, Some(5));
        assert_eq!(column, Some(18));
        assert!(warning.message.contains("kotlinOptions"));
    }

    #[test]
    fn plugin_origin_from_quoted_id() {
        let output = "The Foo task type has been deprecated.\n\
                      \n\
                      \tin plugin 'com.android.application'\n";
        let report = parse(output);
        assert_eq!(report.warnings().len(), 1);
        assert_eq!(report.warnings()[0].plugin_name(), Some("com.android.application"));
        assert_eq!(report.warnings()[0].origin_label(), "plugin com.android.application");
        assert_eq!(report.plugin_warnings().len(), 1);
    }

    #[test]
    fn unquoted_plugin_token_requires_a_dot() {
        let report = parse("The extension has been deprecated.\n\nPlugin org.gradle.kotlin.dsl\n");
        assert_eq!(report.warnings()[0].plugin_name(), Some("org.gradle.kotlin.dsl"));
        // A plain word after "plugin" is not treated as a plugin id.
        let report = parse("The extension has been deprecated.\n\nplugin was loaded\n");
        assert_eq!(report.warnings()[0].origin, None);
    }

    #[test]
    fn stack_frame_origin_when_no_script_or_plugin() {
        let output = "The internal API has been deprecated.\n\
                      \n\
                      \tat org.gradle.api.internal.project.DefaultProject.doSomething(DefaultProject.java:1234)\n";
        let report = parse(output);
        match &report.warnings()[0].origin {
            Some(Origin::StackFrame { frame }) => {
                assert!(frame.contains("DefaultProject.java:1234"))
            }
            other => panic!("expected stack frame, got {other:?}"),
        }
        assert_eq!(report.warnings()[0].origin_label().starts_with("at org.gradle"), true);
    }

    #[test]
    fn frame_naming_a_build_script_prefers_the_script() {
        let output = "Using method getConvention() is deprecated.\n\
                      \n\
                      \tat build_9k3q1x2y3z4a5b6c7(MyApp/app/build.gradle:12)\n";
        let report = parse(output);
        let (path, line, _) = script_origin(&report.warnings()[0]);
        assert_eq!(path, "MyApp/app/build.gradle");
        assert_eq!(line, Some(12));
    }

    #[test]
    fn build_script_beats_plugin() {
        let output = "Deprecated access from plugin 'com.foo' to 'C:\\p\\build.gradle' has been removed.\n";
        let report = parse(output);
        assert_eq!(report.warnings().len(), 1);
        assert_eq!(report.warnings()[0].script_path(), Some("C:\\p\\build.gradle"));
        assert_eq!(report.warnings()[0].plugin_name(), None);
    }

    #[test]
    fn details_keep_lines_without_origin() {
        let output = "The JavaExec handle was configured with a non-file classpath. This behaviour has been deprecated.\n\
                      Reason: the classpath entry is a directory\n\
                      \tat org.gradle.process.internal.JavaExecHandleBuilder.build(JavaExecHandleBuilder.java:120)\n";
        let report = parse(output);
        let warning = &report.warnings()[0];
        assert_eq!(warning.details, vec!["Reason: the classpath entry is a directory"]);
        assert!(matches!(warning.origin, Some(Origin::StackFrame { .. })));
    }

    #[test]
    fn unattributed_warning_is_kept() {
        let output = "WARNING: The option setting 'android.defaults.buildfeatures.buildconfig=true' is deprecated.\n";
        let report = parse(output);
        assert_eq!(report.warnings().len(), 1);
        assert_eq!(report.warnings()[0].origin, None);
        assert_eq!(report.warnings()[0].origin_label(), "unknown origin");
        assert_eq!(report.unattributed().len(), 1);
    }

    #[test]
    fn ordinary_build_output_is_ignored() {
        let output = "> Task :app:compileDebugKotlin\n\
                      BUILD SUCCESSFUL in 3s\n\
                      2 actionable tasks: 2 executed\n\
                      \n\
                      FAILURE: Build failed with an exception.\n\
                      * What went wrong:\n\
                      Execution failed for task ':app:compileDebugKotlin'.\n";
        assert!(parse(output).is_empty());
    }

    #[test]
    fn multiple_warnings_keep_order_and_filters_separate_them() {
        let output = "First thing has been deprecated.\n\
                      \n\
                      Location: build file 'C:\\a\\build.gradle' line: 1\n\
                      \n\
                      Second thing has been deprecated.\n\
                      \n\
                      \tin plugin 'com.example.thing'\n\
                      \n\
                      Third thing has been deprecated.\n";
        let report = parse(output);
        assert_eq!(report.warnings().len(), 3);
        assert_eq!(report.script_warnings().len(), 1);
        assert_eq!(report.plugin_warnings().len(), 1);
        assert_eq!(report.unattributed().len(), 1);
    }

    #[test]
    fn crlf_and_lf_parse_identically() {
        let lf = "The Foo API has been deprecated.\n\
                  \n\
                  Location: build file 'C:\\p\\build.gradle.kts' line: 9\n\
                  \n\
                  Deprecated Gradle features were used in this build, making it incompatible with Gradle 9.0.\n";
        let crlf = lf.replace('\n', "\r\n");
        assert_eq!(parse(lf), parse(&crlf));
    }

    #[test]
    fn unicode_path_survives_slicing() {
        let output = "The build logic has been deprecated.\n\
                      \n\
                      Location: build file 'C:\\проекты\\приложение\\build.gradle' line: 3\n";
        let report = parse(output);
        let (path, line, _) = script_origin(&report.warnings()[0]);
        assert_eq!(path, "C:\\проекты\\приложение\\build.gradle");
        assert_eq!(line, Some(3));
    }

    #[test]
    fn malformed_input_never_panics() {
        let nasty = [
            "'",
            "\"",
            "`",
            "''''''",
            "file://",
            "file:///",
            "Location:",
            "Location: build file",
            "Location: build file '",
            "'C:\\x\\build.gradle",
            "'C:\\x\\build.gradle:",
            "'C:\\x\\build.gradle:9999999999999999999999:1",
            "build.gradle.gradle.gradle",
            "::",
            "::::123",
            "plugin",
            "plugin '",
            "plugin 'unterminated",
            "at ",
            "at (",
            "\u{0}\u{1}\u{2}",
            &"deprecated ".repeat(2000),
        ];
        for sample in nasty {
            let _ = parse(sample);
        }
        // A truncated location must not be attributed.
        assert!(parse("Location: build file 'C:\\x\\build.gradle").is_empty());
    }

    #[test]
    fn origin_describe_covers_every_kind() {
        let script = Origin::BuildScript {
            path: "app/build.gradle".to_string(),
            line: Some(7),
            column: Some(2),
        };
        assert_eq!(script.describe(), "app/build.gradle:7:2");
        assert_eq!(script.kind(), "build script");
        let plugin = Origin::Plugin {
            name: "com.android.application".to_string(),
        };
        assert_eq!(plugin.describe(), "plugin com.android.application");
        assert_eq!(plugin.kind(), "plugin");
        let frame = Origin::StackFrame {
            frame: "at Foo.bar(Foo.kt:1)".to_string(),
        };
        assert_eq!(frame.describe(), "at Foo.bar(Foo.kt:1)");
        assert_eq!(frame.kind(), "stack frame");
    }
}
