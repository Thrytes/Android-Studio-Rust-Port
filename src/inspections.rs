//! Local code inspections: the editor's on-the-fly problem highlighting.
//!
//! These checks are deliberately cheap and line-oriented so they can run on
//! every keystroke without a parser, a language server or a symbol index. Every
//! rule is conservative: it only reports something that is wrong or clearly
//! suspicious in normal code, because a noisy inspection trains people to
//! ignore it.
//!
//! This module covers the local half of the INSPECTIONS section of
//! `docs/re/feature-gap-editor.md`: on-the-fly inspection, inline diagnostics
//! for the problems view and gutter severity markers. Analysis that needs
//! whole-file binding information is intentionally out of scope: unused
//! imports, unused variables/parameters, redundant overrides, string-format
//! validation and quick fixes.
//!
//! Supported languages are Java, Kotlin (`.kt`/`.kts`), XML and Rust. Generic
//! whitespace rules run on every text; language rules only on their language.

/// The style limit for one line, matching the IDE's default editor setting.
const MAX_LINE_LENGTH: usize = 120;

/// More than this many blank lines in a row is reported.
const MAX_BLANK_RUN: usize = 2;

/// Severity of a finding, mirroring the IDE's four levels.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Severity {
    /// Broken code, such as unbalanced XML.
    Error,
    /// Likely a bug.
    Warning,
    /// A style problem.
    WeakWarning,
    /// Informational only, such as a TODO marker.
    Hint,
}

/// One inspection result.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Finding {
    /// How serious the problem is.
    pub severity: Severity,
    /// 1-based line number.
    pub line: usize,
    /// Human-readable explanation.
    pub message: String,
    /// Stable identifier of the rule that produced the finding.
    pub rule: &'static str,
}

impl Finding {
    fn new(
        severity: Severity,
        line: usize,
        message: impl Into<String>,
        rule: &'static str,
    ) -> Self {
        Self {
            severity,
            line,
            message: message.into(),
            rule,
        }
    }
}

/// Run every applicable inspection over `text`.
///
/// `extension` is a file extension such as `java`, `kt`, `xml` or `rs`; a
/// leading dot or a whole file name is accepted too. The returned findings are
/// sorted by line.
pub fn inspect(text: &str, extension: &str) -> Vec<Finding> {
    let extension = normalize_extension(extension);
    let lines = split_lines(text);
    let mut findings = Vec::new();

    inspect_whitespace(&lines, &mut findings);
    inspect_blank_runs(&lines, &mut findings);
    inspect_todo_markers(&lines, &mut findings);
    inspect_final_newline(text, &lines, &mut findings);

    match extension.as_str() {
        "java" | "kt" | "kts" | "rs" => {
            let block_comment = block_comment_lines(&lines);
            inspect_empty_blocks(&lines, &block_comment, &mut findings);
            if extension != "rs" {
                inspect_string_equality(&lines, &block_comment, extension != "java", &mut findings);
            }
        }
        "xml" => inspect_xml(text, &mut findings),
        _ => {}
    }

    findings.sort_by_key(|finding| finding.line);
    findings
}

/// Reduce `extension` to a lowercase bare extension.
///
/// Accepts `kt`, `.kt`, `Main.kt` and `MAIN.KT` alike.
fn normalize_extension(extension: &str) -> String {
    let lower = extension.trim().to_ascii_lowercase();
    lower.rsplit('.').next().unwrap_or(&lower).to_string()
}

/// Split `text` into lines, dropping CR from CRLF and the phantom line after a
/// final newline. Line `n` is `lines[n - 1]`.
fn split_lines(text: &str) -> Vec<&str> {
    let mut lines: Vec<&str> = text
        .split('\n')
        .map(|line| line.strip_suffix('\r').unwrap_or(line))
        .collect();
    if text.ends_with('\n') {
        lines.pop();
    }
    lines
}

fn is_blank(line: &str) -> bool {
    line.chars().all(|c| c == ' ' || c == '\t')
}

fn is_word_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

// ---------------------------------------------------------------------------
// Generic rules
// ---------------------------------------------------------------------------

fn inspect_whitespace(lines: &[&str], findings: &mut Vec<Finding>) {
    for (index, line) in lines.iter().enumerate() {
        let line_number = index + 1;

        if line.ends_with(' ') || line.ends_with('\t') {
            findings.push(Finding::new(
                Severity::WeakWarning,
                line_number,
                "Trailing whitespace",
                "trailing-whitespace",
            ));
        }

        // Only the indentation counts: a tab inside a string literal next to
        // spaces in the code is not mixed indentation.
        let rest = line.trim_start_matches([' ', '\t']);
        let indent = &line[..line.len() - rest.len()];
        if indent.contains('\t') && indent.contains(' ') {
            findings.push(Finding::new(
                Severity::WeakWarning,
                line_number,
                "Tabs and spaces mixed in indentation",
                "mixed-indent",
            ));
        }

        let length = line.chars().count();
        if length > MAX_LINE_LENGTH {
            findings.push(Finding::new(
                Severity::WeakWarning,
                line_number,
                format!("Line is {length} characters long (limit {MAX_LINE_LENGTH})"),
                "long-line",
            ));
        }
    }
}

fn inspect_blank_runs(lines: &[&str], findings: &mut Vec<Finding>) {
    let mut run_start = 0;
    let mut run_length = 0;
    for (index, line) in lines.iter().enumerate() {
        if is_blank(line) {
            if run_length == 0 {
                run_start = index;
            }
            run_length += 1;
        } else {
            report_blank_run(run_start, run_length, findings);
            run_length = 0;
        }
    }
    report_blank_run(run_start, run_length, findings);
}

fn report_blank_run(start: usize, length: usize, findings: &mut Vec<Finding>) {
    if length > MAX_BLANK_RUN {
        findings.push(Finding::new(
            Severity::WeakWarning,
            start + MAX_BLANK_RUN + 1,
            format!("{length} consecutive blank lines (max {MAX_BLANK_RUN})"),
            "consecutive-blank-lines",
        ));
    }
}

fn inspect_todo_markers(lines: &[&str], findings: &mut Vec<Finding>) {
    for (index, line) in lines.iter().enumerate() {
        for marker in ["TODO", "FIXME"] {
            for (offset, _) in line.match_indices(marker) {
                if !marker_is_whole_word(line, offset, marker.len()) {
                    continue;
                }
                if inside_double_quoted(line, offset) {
                    continue;
                }
                if !in_comment_context(&line[..offset]) {
                    continue;
                }
                findings.push(Finding::new(
                    Severity::Hint,
                    index + 1,
                    format!("{marker} marker"),
                    "todo-comment",
                ));
            }
        }
    }
}

fn marker_is_whole_word(line: &str, offset: usize, length: usize) -> bool {
    let before = line[..offset].chars().next_back();
    let after = line[offset + length..].chars().next();
    !before.is_some_and(is_word_char) && !after.is_some_and(is_word_char)
}

/// True when `offset` falls inside a double-quoted string literal.
///
/// Only double quotes are tracked; that is what the supported languages use
/// for text, and a wrong guess only suppresses a hint.
fn inside_double_quoted(line: &str, offset: usize) -> bool {
    let mut in_string = false;
    let mut escaped = false;
    for c in line[..offset].chars() {
        if in_string {
            if escaped {
                escaped = false;
            } else if c == '\\' {
                escaped = true;
            } else if c == '"' {
                in_string = false;
            }
        } else if c == '"' {
            in_string = true;
        }
    }
    in_string
}

/// A TODO marker counts only in a comment: at line start, or after comment
/// punctuation. A marker in ordinary text is not a task.
fn in_comment_context(prefix: &str) -> bool {
    let prefix = prefix.trim_end();
    prefix.is_empty()
        || prefix.ends_with("//")
        || prefix.ends_with("/*")
        || prefix.ends_with('*')
        || prefix.ends_with("<!--")
        || prefix.ends_with('#')
}

fn inspect_final_newline(text: &str, lines: &[&str], findings: &mut Vec<Finding>) {
    if !text.is_empty() && !text.ends_with('\n') {
        findings.push(Finding::new(
            Severity::WeakWarning,
            lines.len().max(1),
            "File does not end with a newline",
            "missing-final-newline",
        ));
    }
}

// ---------------------------------------------------------------------------
// Java / Kotlin / Rust rules
// ---------------------------------------------------------------------------

/// Marks every line that begins inside a `/* ... */` comment.
///
/// The scan is naive about strings, which can only make it mark too many
/// lines, never too few, so rules using it stay conservative.
fn block_comment_lines(lines: &[&str]) -> Vec<bool> {
    let mut inside = false;
    let mut flags = Vec::with_capacity(lines.len());
    for line in lines {
        flags.push(inside);
        let bytes = line.as_bytes();
        let mut i = 0;
        while i + 1 < bytes.len() {
            if !inside && bytes[i] == b'/' && bytes[i + 1] == b'*' {
                inside = true;
                i += 2;
            } else if inside && bytes[i] == b'*' && bytes[i + 1] == b'/' {
                inside = false;
                i += 2;
            } else {
                i += 1;
            }
        }
    }
    flags
}

/// Control-flow constructs whose empty body is almost always a mistake.
const CONTROL_KEYWORDS: &[&str] = &[
    "if",
    "else",
    "for",
    "while",
    "do",
    "try",
    "catch",
    "finally",
    "when",
    "switch",
    "synchronized",
];

fn inspect_empty_blocks(lines: &[&str], block_comment: &[bool], findings: &mut Vec<Finding>) {
    for (index, line) in lines.iter().enumerate() {
        if block_comment.get(index).copied().unwrap_or(false) {
            continue;
        }
        let trimmed = line.trim();
        if trimmed.starts_with("//") || trimmed.starts_with('*') || trimmed.starts_with("/*") {
            continue;
        }
        let code = match trimmed.find("//") {
            Some(cut) => trimmed[..cut].trim_end(),
            None => trimmed,
        };
        if let Some(keyword) = empty_block_keyword(code) {
            findings.push(Finding::new(
                Severity::Warning,
                index + 1,
                format!("Empty `{keyword}` block"),
                "empty-block",
            ));
        }
    }
}

/// Detect a statement ending in an empty block, e.g. `if (x) {}`.
///
/// Only same-line braces are considered, and only for control-flow keywords:
/// an empty method, class or lambda body is a legitimate shape.
fn empty_block_keyword(code: &str) -> Option<&'static str> {
    if !code.ends_with('}') {
        return None;
    }
    let open = code.rfind('{')?;
    let inner = &code[open + 1..code.len() - 1];
    if !inner.trim().is_empty() {
        return None;
    }
    let head = &code[..open];
    let mut best: Option<(usize, &'static str)> = None;
    for keyword in CONTROL_KEYWORDS {
        if let Some(position) = last_word_position(head, keyword) {
            if best.is_none_or(|(best_position, _)| position > best_position) {
                best = Some((position, keyword));
            }
        }
    }
    best.map(|(_, keyword)| keyword)
}

/// Position of the last whole-word occurrence of `word` in `text`.
fn last_word_position(text: &str, word: &str) -> Option<usize> {
    let mut position = None;
    let mut from = 0;
    while let Some(offset) = text[from..].find(word) {
        let start = from + offset;
        let end = start + word.len();
        let before_ok = text[..start]
            .chars()
            .next_back()
            .is_none_or(|c| !is_word_char(c));
        let after_ok = text[end..].chars().next().is_none_or(|c| !is_word_char(c));
        if before_ok && after_ok {
            position = Some(start);
        }
        from = end;
    }
    position
}

/// String comparison through identity.
///
/// Java's `==` and Kotlin's `===` compare references, so comparing against a
/// string literal is almost always a bug. Kotlin's `==` is structural equality
/// and therefore correct for strings, so it is not reported.
fn inspect_string_equality(
    lines: &[&str],
    block_comment: &[bool],
    kotlin: bool,
    findings: &mut Vec<Finding>,
) {
    let mut in_text_block = false;
    for (index, line) in lines.iter().enumerate() {
        let marks = line.matches("\"\"\"").count();
        let starts_in_text_block = in_text_block;
        if marks % 2 == 1 {
            in_text_block = !in_text_block;
        }
        if block_comment.get(index).copied().unwrap_or(false) || starts_in_text_block || marks > 0 {
            continue;
        }
        if !has_suspicious_equality(line, kotlin) {
            continue;
        }
        let message = if kotlin {
            "String identity comparison with `===`; use `==` or `.equals`"
        } else {
            "String comparison with `==`; use `.equals`"
        };
        findings.push(Finding::new(
            Severity::Warning,
            index + 1,
            message,
            "string-equality",
        ));
    }
}

fn has_suspicious_equality(line: &str, kotlin: bool) -> bool {
    let chars: Vec<char> = line.chars().collect();
    let mut in_string = false;
    let mut in_char_literal = false;
    let mut in_block_comment = false;
    let mut escaped = false;
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if in_string {
            if escaped {
                escaped = false;
            } else if c == '\\' {
                escaped = true;
            } else if c == '"' {
                in_string = false;
            }
            i += 1;
            continue;
        }
        if in_char_literal {
            if escaped {
                escaped = false;
            } else if c == '\\' {
                escaped = true;
            } else if c == '\'' {
                in_char_literal = false;
            }
            i += 1;
            continue;
        }
        if in_block_comment {
            if c == '*' && chars.get(i + 1) == Some(&'/') {
                in_block_comment = false;
                i += 2;
            } else {
                i += 1;
            }
            continue;
        }
        if c == '/' && chars.get(i + 1) == Some(&'*') {
            in_block_comment = true;
            i += 2;
            continue;
        }
        if c == '/' && chars.get(i + 1) == Some(&'/') {
            return false;
        }
        if c == '"' {
            in_string = true;
            i += 1;
            continue;
        }
        if c == '\'' {
            in_char_literal = true;
            i += 1;
            continue;
        }
        if kotlin {
            if c == '=' && chars.get(i + 1) == Some(&'=') && chars.get(i + 2) == Some(&'=') {
                if adjacent_to_string(&chars, i, 3) {
                    return true;
                }
                i += 3;
                continue;
            }
            if c == '=' && chars.get(i + 1) == Some(&'=') {
                i += 2;
                continue;
            }
        } else if c == '=' && chars.get(i + 1) == Some(&'=') {
            // Java has no `===`, but skip it rather than misread it.
            if chars.get(i + 2) == Some(&'=') {
                i += 3;
                continue;
            }
            if adjacent_to_string(&chars, i, 2) {
                return true;
            }
            i += 2;
            continue;
        }
        i += 1;
    }
    false
}

/// True when either operand next to the operator is a string literal.
fn adjacent_to_string(chars: &[char], operator: usize, length: usize) -> bool {
    let mut left = operator;
    while left > 0 && chars[left - 1].is_whitespace() {
        left -= 1;
    }
    let left_is_string = left > 0 && chars[left - 1] == '"';

    let mut right = operator + length;
    while right < chars.len() && chars[right].is_whitespace() {
        right += 1;
    }
    let right_is_string = right < chars.len() && chars[right] == '"';

    left_is_string || right_is_string
}

// ---------------------------------------------------------------------------
// XML rules
// ---------------------------------------------------------------------------

/// Start offset of every line, used to turn a byte offset into a line number.
fn line_starts(text: &str) -> Vec<usize> {
    let mut starts = vec![0];
    for (index, byte) in text.bytes().enumerate() {
        if byte == b'\n' {
            starts.push(index + 1);
        }
    }
    starts
}

fn line_at(starts: &[usize], offset: usize) -> usize {
    starts.partition_point(|&start| start <= offset)
}

/// Balance XML tags and validate attributes.
///
/// Comments, CDATA sections, processing instructions and declarations are
/// skipped, self-closing tags are respected, and a tag is only recognised when
/// it starts with a legal XML name character, so plain `<` in text is ignored.
fn inspect_xml(text: &str, findings: &mut Vec<Finding>) {
    let starts = line_starts(text);
    let bytes = text.as_bytes();
    let mut stack: Vec<(&str, usize)> = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] != b'<' {
            i += 1;
            continue;
        }
        let tag_line = line_at(&starts, i);
        let rest = &text[i..];

        let next = rest.as_bytes().get(1).copied();
        let plausible = match next {
            Some(b'/') | Some(b'!') | Some(b'?') => true,
            Some(byte) => byte.is_ascii_alphabetic() || byte == b'_' || byte == b':',
            None => false,
        };
        if !plausible {
            i += 1;
            continue;
        }

        if let Some(comment) = rest.strip_prefix("<!--") {
            match comment.find("-->") {
                Some(offset) => i += 4 + offset + 3,
                None => {
                    findings.push(Finding::new(
                        Severity::Error,
                        tag_line,
                        "Unterminated XML comment",
                        "xml-unterminated-comment",
                    ));
                    return;
                }
            }
            continue;
        }
        if let Some(cdata) = rest.strip_prefix("<![CDATA[") {
            match cdata.find("]]>") {
                Some(offset) => i += 9 + offset + 3,
                None => return,
            }
            continue;
        }
        if let Some(pi) = rest.strip_prefix("<?") {
            match pi.find("?>") {
                Some(offset) => i += 2 + offset + 2,
                None => return,
            }
            continue;
        }
        if rest.starts_with("<!") {
            match find_declaration_end(rest, 2) {
                Some(end) => i += end + 1,
                None => return,
            }
            continue;
        }

        let end = match find_tag_end(rest, 1) {
            Some(end) => end,
            None => {
                findings.push(Finding::new(
                    Severity::Error,
                    tag_line,
                    "Unterminated XML tag",
                    "xml-unterminated-tag",
                ));
                return;
            }
        };
        let tag_start = i;
        let inner = &rest[1..end];
        i += end + 1;

        if let Some(closing) = inner.strip_prefix('/') {
            let name = xml_name(closing.trim_start());
            if name.is_empty() {
                continue;
            }
            match stack
                .last()
                .map(|&(open_name, open_line)| (open_name, open_line))
            {
                Some((open_name, _)) if open_name == name => {
                    stack.pop();
                }
                Some((open_name, _)) => {
                    findings.push(Finding::new(
                        Severity::Error,
                        tag_line,
                        format!("Mismatched closing tag </{name}>; expected </{open_name}>"),
                        "xml-mismatched-tag",
                    ));
                    // Recover as if the intended element was closed.
                    if let Some(position) = stack.iter().rposition(|&(open, _)| open == name) {
                        stack.truncate(position);
                    }
                }
                None => {
                    findings.push(Finding::new(
                        Severity::Error,
                        tag_line,
                        format!("Unexpected closing tag </{name}>"),
                        "xml-unexpected-close",
                    ));
                }
            }
        } else {
            let self_closing = inner.trim_end().ends_with('/');
            let name = xml_name(inner.trim_start());
            if name.is_empty() {
                continue;
            }
            check_xml_attributes(inner, tag_start + 1, &starts, findings);
            if !self_closing {
                stack.push((name, tag_line));
            }
        }
    }
    for (name, line) in stack {
        findings.push(Finding::new(
            Severity::Error,
            line,
            format!("Unclosed XML tag <{name}>"),
            "xml-unclosed-tag",
        ));
    }
}

/// Index of the `>` that ends a tag, skipping `>` inside quoted values.
fn find_tag_end(text: &str, start: usize) -> Option<usize> {
    let bytes = text.as_bytes();
    let mut quote: Option<u8> = None;
    let mut i = start;
    while i < bytes.len() {
        let byte = bytes[i];
        match quote {
            Some(open) => {
                if byte == open {
                    quote = None;
                }
            }
            None => {
                if byte == b'"' || byte == b'\'' {
                    quote = Some(byte);
                } else if byte == b'>' {
                    return Some(i);
                }
            }
        }
        i += 1;
    }
    None
}

/// Index of the `>` that ends a declaration such as `<!DOCTYPE ...>`, honouring
/// an internal subset in square brackets.
fn find_declaration_end(text: &str, start: usize) -> Option<usize> {
    let bytes = text.as_bytes();
    let mut quote: Option<u8> = None;
    let mut depth = 0usize;
    let mut i = start;
    while i < bytes.len() {
        let byte = bytes[i];
        match quote {
            Some(open) => {
                if byte == open {
                    quote = None;
                }
            }
            None => match byte {
                b'"' | b'\'' => quote = Some(byte),
                b'[' => depth += 1,
                b']' => depth = depth.saturating_sub(1),
                b'>' if depth == 0 => return Some(i),
                _ => {}
            },
        }
        i += 1;
    }
    None
}

/// The XML name at the start of `text`, or an empty slice when there is none.
fn xml_name(text: &str) -> &str {
    let mut end = 0;
    for c in text.chars() {
        let valid = if end == 0 {
            c.is_ascii_alphabetic() || c == '_' || c == ':'
        } else {
            c.is_ascii_alphanumeric() || matches!(c, '_' | ':' | '-' | '.')
        };
        if !valid {
            break;
        }
        end += c.len_utf8();
    }
    &text[..end]
}

/// Report attributes that have no `=value`.
fn check_xml_attributes(
    inner: &str,
    inner_offset: usize,
    starts: &[usize],
    findings: &mut Vec<Finding>,
) {
    let bytes = inner.as_bytes();
    let mut i = 0;
    // Skip the element name.
    while i < bytes.len() && !bytes[i].is_ascii_whitespace() && bytes[i] != b'/' {
        i += 1;
    }
    while i < bytes.len() {
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= bytes.len() || bytes[i] == b'/' {
            break;
        }
        let name_start = i;
        while i < bytes.len()
            && (bytes[i].is_ascii_alphanumeric() || matches!(bytes[i], b'_' | b':' | b'-' | b'.'))
        {
            i += 1;
        }
        if i == name_start {
            // Not an attribute-name byte; step over it to make progress.
            i += 1;
            continue;
        }
        let name = &inner[name_start..i];

        let mut after = i;
        while after < bytes.len() && bytes[after].is_ascii_whitespace() {
            after += 1;
        }
        if after < bytes.len() && bytes[after] == b'=' {
            i = after + 1;
            while i < bytes.len() && bytes[i].is_ascii_whitespace() {
                i += 1;
            }
            if i < bytes.len() && (bytes[i] == b'"' || bytes[i] == b'\'') {
                let quote = bytes[i];
                i += 1;
                while i < bytes.len() && bytes[i] != quote {
                    i += 1;
                }
                if i < bytes.len() {
                    i += 1;
                }
            } else {
                while i < bytes.len() && !bytes[i].is_ascii_whitespace() {
                    i += 1;
                }
            }
        } else {
            findings.push(Finding::new(
                Severity::Warning,
                line_at(starts, inner_offset + name_start),
                format!("XML attribute `{name}` has no value"),
                "xml-attribute-without-value",
            ));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn count_rule(text: &str, extension: &str, rule: &str) -> usize {
        inspect(text, extension)
            .iter()
            .filter(|finding| finding.rule == rule)
            .count()
    }

    fn clean(text: &str, extension: &str) {
        let findings = inspect(text, extension);
        assert!(
            findings.is_empty(),
            "expected no findings, got {findings:?}"
        );
    }

    // -- clean fixtures -----------------------------------------------------

    #[test]
    fn clean_java_file_has_no_findings() {
        clean(
            "package com.example;\n\
             \n\
             import java.util.List;\n\
             \n\
             public final class Greeter {\n\
             \x20   private static final int LIMIT = 10;\n\
             \n\
             \x20   public String greet(String name) {\n\
             \x20       if (name == null) {\n\
             \x20           return \"hello\";\n\
             \x20       }\n\
             \x20       List<String> parts = List.of(name);\n\
             \x20       return \"hello \" + parts.get(0);\n\
             \x20   }\n\
             }\n",
            "java",
        );
    }

    #[test]
    fn clean_kotlin_file_has_no_findings() {
        clean(
            "package com.example\n\
             \n\
             fun greet(name: String?): String {\n\
             \x20   if (name == null) {\n\
             \x20       return \"hello\"\n\
             \x20   }\n\
             \x20   return \"hello $name\"\n\
             }\n",
            "kt",
        );
    }

    #[test]
    fn clean_xml_layout_has_no_findings() {
        clean(
            "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n\
             <resources>\n\
             \x20   <string name=\"app_name\">Demo</string>\n\
             \x20   <TextView\n\
             \x20       android:layout_width=\"match_parent\"\n\
             \x20       android:layout_height=\"wrap_content\"\n\
             \x20       android:text=\"Hi\" />\n\
             \x20   <!-- a comment with <angle> brackets -->\n\
             </resources>\n",
            "xml",
        );
    }

    #[test]
    fn clean_rust_file_has_no_findings() {
        clean(
            "fn main() {\n\
             \x20   let values = vec![1, 2, 3];\n\
             \x20   for value in values {\n\
             \x20       if value > 1 {\n\
             \x20           println!(\"{value}\");\n\
             \x20       }\n\
             \x20   }\n\
             }\n",
            "rs",
        );
    }

    // -- whitespace ---------------------------------------------------------

    #[test]
    fn trailing_whitespace_is_reported_with_line() {
        let findings = inspect("let x = 1;   \nlet y = 2;\n", "rs");
        assert_eq!(findings.len(), 1);
        assert_eq!(findings[0].rule, "trailing-whitespace");
        assert_eq!(findings[0].line, 1);
        assert_eq!(findings[0].severity, Severity::WeakWarning);
    }

    #[test]
    fn trailing_whitespace_handles_crlf() {
        clean("int x = 1;\r\nint y = 2;\r\n", "java");
        assert_eq!(
            count_rule("int x = 1;  \r\n", "java", "trailing-whitespace"),
            1
        );
    }

    #[test]
    fn mixed_indentation_is_reported() {
        assert_eq!(count_rule("\t  int x = 1;\n", "java", "mixed-indent"), 1);
        assert_eq!(count_rule("  \tint x = 1;\n", "java", "mixed-indent"), 1);
        assert_eq!(count_rule("    int x = 1;\n", "java", "mixed-indent"), 0);
        assert_eq!(count_rule("\tint x = 1;\n", "java", "mixed-indent"), 0);
    }

    #[test]
    fn spaces_in_code_after_tab_indent_are_not_mixed_indentation() {
        assert_eq!(
            count_rule("\tint x = f(a, b);\n", "java", "mixed-indent"),
            0
        );
        assert_eq!(count_rule("\tval s = \"a b\"\n", "kt", "mixed-indent"), 0);
    }

    #[test]
    fn long_lines_over_limit() {
        let exactly_120 = format!("// {}\n", "a".repeat(117));
        let one_too_long = format!("// {}\n", "a".repeat(118));
        assert_eq!(count_rule(&exactly_120, "rs", "long-line"), 0);
        assert_eq!(count_rule(&one_too_long, "rs", "long-line"), 1);
        let findings = inspect(&one_too_long, "rs");
        assert!(findings[0].message.contains("121"));
    }

    // -- empty blocks -------------------------------------------------------

    #[test]
    fn empty_block_statements_are_reported() {
        assert_eq!(count_rule("if (ready) {}\n", "java", "empty-block"), 1);
        assert_eq!(count_rule("while (x) { }\n", "kt", "empty-block"), 1);
        assert_eq!(count_rule("if x {}\n", "rs", "empty-block"), 1);
        assert_eq!(
            count_rule("try { }\ncatch (Exception e) {}\n", "java", "empty-block"),
            2
        );
    }

    #[test]
    fn empty_block_message_names_the_construct() {
        let findings = inspect("if (a) { b(); } else {}\n", "java");
        let empty: Vec<&Finding> = findings
            .iter()
            .filter(|f| f.rule == "empty-block")
            .collect();
        assert_eq!(empty.len(), 1);
        assert!(empty[0].message.contains("else"));
        assert_eq!(empty[0].severity, Severity::Warning);
    }

    #[test]
    fn non_statement_empty_blocks_are_allowed() {
        assert_eq!(count_rule("void run() {}\n", "java", "empty-block"), 0);
        assert_eq!(count_rule("class Empty {}\n", "java", "empty-block"), 0);
        assert_eq!(
            count_rule("if (ready) { work(); }\n", "java", "empty-block"),
            0
        );
        assert_eq!(
            count_rule("if (ready) { /* later */ }\n", "java", "empty-block"),
            0
        );
        assert_eq!(count_rule("items.forEach { }\n", "kt", "empty-block"), 0);
        assert_eq!(count_rule("loop {}\n", "rs", "empty-block"), 0);
        assert_eq!(count_rule("struct Unit {}\n", "rs", "empty-block"), 0);
    }

    // -- TODO markers -------------------------------------------------------

    #[test]
    fn todo_and_fixme_are_hints() {
        let findings = inspect("// TODO: write docs\n", "rs");
        assert_eq!(findings.len(), 1);
        assert_eq!(findings[0].severity, Severity::Hint);
        assert_eq!(findings[0].rule, "todo-comment");
        assert_eq!(findings[0].line, 1);

        assert_eq!(
            count_rule("/* FIXME broken */\n", "java", "todo-comment"),
            1
        );
        assert_eq!(
            count_rule("<!-- TODO layout -->\n", "xml", "todo-comment"),
            1
        );
        assert_eq!(
            count_rule("int x = 1; // FIXME off by one\n", "java", "todo-comment"),
            1
        );
    }

    #[test]
    fn todo_markers_need_a_comment_context() {
        assert_eq!(count_rule("// TODOs are fine\n", "rs", "todo-comment"), 0);
        assert_eq!(
            count_rule("// todos are lowercase\n", "rs", "todo-comment"),
            0
        );
        assert_eq!(
            count_rule("let marker = \"TODO\";\n", "rs", "todo-comment"),
            0
        );
        assert_eq!(
            count_rule("let marker = \"// TODO\";\n", "rs", "todo-comment"),
            0
        );
    }

    // -- final newline ------------------------------------------------------

    #[test]
    fn missing_final_newline() {
        assert_eq!(count_rule("val x = 1", "kt", "missing-final-newline"), 1);
        assert_eq!(count_rule("val x = 1\n", "kt", "missing-final-newline"), 0);
        assert_eq!(
            count_rule("val x = 1\r\n", "kt", "missing-final-newline"),
            0
        );
        assert_eq!(count_rule("", "kt", "missing-final-newline"), 0);

        let findings = inspect("val a = 1\nval b = 2", "kt");
        let finding = findings
            .iter()
            .find(|f| f.rule == "missing-final-newline")
            .unwrap();
        assert_eq!(finding.line, 2);
    }

    // -- blank lines --------------------------------------------------------

    #[test]
    fn more_than_two_blank_lines() {
        assert_eq!(
            count_rule("a\n\n\n\nb\n", "rs", "consecutive-blank-lines"),
            1
        );
        assert_eq!(count_rule("a\n\n\nb\n", "rs", "consecutive-blank-lines"), 0);

        let findings = inspect("a\n\n\n\nb\n", "rs");
        assert_eq!(findings.len(), 1);
        assert_eq!(findings[0].line, 4);
    }

    // -- XML ----------------------------------------------------------------

    #[test]
    fn xml_tag_balance_reports_unclosed_tags() {
        let findings = inspect("<root>\n    <child>\n", "xml");
        assert_eq!(findings.len(), 2);
        assert!(findings
            .iter()
            .any(|f| f.rule == "xml-unclosed-tag" && f.line == 1 && f.message.contains("root")));
        assert!(findings
            .iter()
            .any(|f| f.rule == "xml-unclosed-tag" && f.line == 2 && f.message.contains("child")));
        assert!(findings.iter().all(|f| f.severity == Severity::Error));
    }

    #[test]
    fn xml_mismatched_and_unexpected_closing_tags() {
        let findings = inspect("<root>\n    <a>\n</root>\n", "xml");
        assert_eq!(findings.len(), 1);
        assert_eq!(findings[0].rule, "xml-mismatched-tag");
        assert_eq!(findings[0].line, 3);

        let findings = inspect("</a>\n", "xml");
        assert_eq!(findings.len(), 1);
        assert_eq!(findings[0].rule, "xml-unexpected-close");
    }

    #[test]
    fn xml_comments_and_cdata_are_ignored() {
        clean("<!-- <a> -->\n<root/>\n", "xml");
        clean("<![CDATA[ <b> unclosed ]]>\n", "xml");
        clean(
            "<?xml version=\"1.0\"?>\n<root>\n    <a/>\n</root>\n",
            "xml",
        );
    }

    #[test]
    fn xml_attribute_without_value() {
        assert_eq!(
            count_rule("<Button text />\n", "xml", "xml-attribute-without-value"),
            1
        );
        assert_eq!(
            count_rule(
                "<Button android:text=\"Ok\" />\n",
                "xml",
                "xml-attribute-without-value"
            ),
            0
        );
    }

    #[test]
    fn xml_multiline_tag_attributes_keep_their_line() {
        let findings = inspect("<Button\n    text\n    id=\"x\" />\n", "xml");
        let attribute = findings
            .iter()
            .find(|f| f.rule == "xml-attribute-without-value")
            .unwrap();
        assert_eq!(attribute.line, 2);
        assert_eq!(attribute.severity, Severity::Warning);
    }

    // -- string equality ----------------------------------------------------

    #[test]
    fn java_string_equality_warns() {
        assert_eq!(
            count_rule("if (s == \"x\") { go(); }\n", "java", "string-equality"),
            1
        );
        assert_eq!(
            count_rule("if (\"x\" == s) { go(); }\n", "java", "string-equality"),
            1
        );
        assert_eq!(
            count_rule("if (s == other) { go(); }\n", "java", "string-equality"),
            0
        );
        assert_eq!(
            count_rule(
                "if (s.equals(\"x\")) { go(); }\n",
                "java",
                "string-equality"
            ),
            0
        );
        assert_eq!(
            count_rule("// if (s == \"x\") {}\n", "java", "string-equality"),
            0
        );
        assert_eq!(
            count_rule("String t = \"a == b\";\n", "java", "string-equality"),
            0
        );
        assert_eq!(
            count_rule("/* s == \"x\" */\n", "java", "string-equality"),
            0
        );
    }

    #[test]
    fn kotlin_identity_equality_warns() {
        let findings = inspect("if (s === \"x\") { go() }\n", "kt");
        assert_eq!(findings.len(), 1);
        assert_eq!(findings[0].rule, "string-equality");
        assert_eq!(findings[0].severity, Severity::Warning);
        assert_eq!(
            count_rule("val ok = name === \"root\"\n", "kts", "string-equality"),
            1
        );
    }

    #[test]
    fn kotlin_structural_equality_is_clean() {
        // In Kotlin `==` compares strings structurally, so it is correct.
        assert_eq!(
            count_rule("if (s == \"x\") { go() }\n", "kt", "string-equality"),
            0
        );
    }

    // -- routing and shape --------------------------------------------------

    #[test]
    fn extension_is_normalized() {
        assert_eq!(
            count_rule("if (s == \"x\") { go(); }\n", ".JAVA", "string-equality"),
            1
        );
        assert_eq!(
            count_rule(
                "if (s == \"x\") { go(); }\n",
                "Main.java",
                "string-equality"
            ),
            1
        );
        assert_eq!(count_rule("if x {}\n", "RS", "empty-block"), 1);
    }

    #[test]
    fn unknown_extension_only_runs_generic_rules() {
        assert_eq!(count_rule("some text   \n", "md", "trailing-whitespace"), 1);
        assert_eq!(count_rule("<a>\n", "md", "xml-unclosed-tag"), 0);
        assert_eq!(count_rule("if (x) {}\n", "md", "empty-block"), 0);
    }

    #[test]
    fn unused_import_and_variable_are_out_of_scope() {
        // Both need whole-file binding analysis, which this engine does not do.
        let text = "import java.util.List;\n\nclass A {\n    void run() {\n        int unused = 1;\n    }\n}\n";
        clean(text, "java");
    }

    #[test]
    fn findings_are_sorted_by_line() {
        let findings = inspect("<a>\n  <b>\n</c>\n", "xml");
        let lines: Vec<usize> = findings.iter().map(|finding| finding.line).collect();
        assert_eq!(lines, vec![1, 2, 3]);
    }
}
