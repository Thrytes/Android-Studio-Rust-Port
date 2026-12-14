//! Safe delete: prove a declaration is unused before removing it.
//!
//! Android Studio's Safe Delete refuses to remove a symbol while references
//! remain. This module is the headless half of that check: it scans open file
//! texts for whole-word references outside comments and string literals, and
//! can remove a declaration together with its brace block. Lines are 1-based.
//!
//! A local scan can be incomplete: a file may be unreadable, too large, of an
//! unknown type, or not parse cleanly. "No usages found" by itself therefore
//! does not mean the declaration is unused. [`scan_usages`] returns a
//! [`ScanResult`] carrying both the usages and the files the scan could not
//! cover; [`ScanResult::allows_delete`] refuses deletion while coverage is
//! incomplete unless the caller explicitly forces it.

/// One remaining reference to a symbol.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Usage {
    pub path: String,
    /// 1-based line number.
    pub line: usize,
    /// The source line, trimmed.
    pub context: String,
}

/// Largest file the scanner will read, matching the project source limit.
pub const MAX_SCAN_BYTES: usize = 4 * 1024 * 1024;

/// One file offered to the usage scan.
///
/// `text` is `None` when the caller could not read the file; that is recorded
/// as incomplete coverage instead of being silently skipped.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SourceFile<'a> {
    pub path: String,
    pub text: Option<&'a str>,
    /// Why `text` is unavailable, when the caller already knows.
    pub issue: Option<Incomplete>,
}

impl<'a> SourceFile<'a> {
    /// A file whose full contents were read.
    pub fn readable(path: impl Into<String>, text: &'a str) -> Self {
        Self {
            path: path.into(),
            text: Some(text),
            issue: None,
        }
    }

    /// A file that exists in the project but could not be read.
    pub fn unreadable(path: impl Into<String>) -> Self {
        Self {
            path: path.into(),
            text: None,
            issue: None,
        }
    }

    /// A file skipped before reading, with the reason already known.
    pub fn skipped(path: impl Into<String>, reason: Incomplete) -> Self {
        Self {
            path: path.into(),
            text: None,
            issue: Some(reason),
        }
    }
}

/// Why a file could not be fully covered by the scan.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Incomplete {
    /// The file was in the project but its contents were unavailable.
    Unreadable,
    /// The file exceeds [`MAX_SCAN_BYTES`] and was not scanned.
    Oversized { bytes: usize, limit: usize },
    /// The extension is not a known plain-text source type, so references may
    /// be encoded in a way a whole-word scan cannot see.
    UnknownExtension { extension: Option<String> },
    /// The text did not parse cleanly (an unterminated block comment or
    /// triple-quoted string), so part of it may have been blanked wrongly.
    ParseError { reason: &'static str },
    /// There was no symbol to check.
    EmptySymbol,
}

impl Incomplete {
    /// Human-readable reason, for banners and reports.
    pub fn describe(&self) -> String {
        match self {
            Incomplete::Unreadable => "could not be read".to_string(),
            Incomplete::Oversized { bytes, limit } => {
                format!("too large to scan ({bytes} bytes, limit {limit})")
            }
            Incomplete::UnknownExtension {
                extension: Some(extension),
            } => format!("unknown file type .{extension}"),
            Incomplete::UnknownExtension { extension: None } => {
                "unknown file type (no extension)".to_string()
            }
            Incomplete::ParseError { reason } => format!("parse error: {reason}"),
            Incomplete::EmptySymbol => "no symbol to check".to_string(),
        }
    }
}

/// One file the scan could not fully cover.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IncompleteScan {
    pub path: String,
    pub reason: Incomplete,
}

/// Outcome of a usage scan for Safe Delete.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DeleteVerdict {
    /// No usages and full coverage: the declaration can be removed.
    Safe,
    /// At least one usage remains: the declaration must not be removed.
    Used,
    /// No usages were found, but coverage was incomplete: not proven safe.
    Uncertain,
}

/// Usages found plus the files the scan could not fully cover.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ScanResult {
    pub usages: Vec<Usage>,
    pub incomplete: Vec<IncompleteScan>,
}

impl ScanResult {
    /// Whether every offered file was fully scanned.
    pub fn is_complete(&self) -> bool {
        self.incomplete.is_empty()
    }

    /// Whether deletion is proven safe: complete coverage and no usages.
    pub fn is_safe_to_delete(&self) -> bool {
        self.is_complete() && self.usages.is_empty()
    }

    /// Whether the declaration may be removed.
    ///
    /// `force` overrides incomplete coverage only; remaining usages always
    /// block deletion.
    pub fn allows_delete(&self, force: bool) -> bool {
        self.usages.is_empty() && (self.is_complete() || force)
    }

    /// Explicit outcome, never conflating "unused" with "not fully scanned".
    pub fn verdict(&self) -> DeleteVerdict {
        if !self.usages.is_empty() {
            DeleteVerdict::Used
        } else if !self.is_complete() {
            DeleteVerdict::Uncertain
        } else {
            DeleteVerdict::Safe
        }
    }

    /// Multi-line summary that never claims "No usages." without mentioning
    /// incomplete coverage.
    pub fn summary(&self) -> String {
        let mut lines: Vec<String> = Vec::new();
        if self.usages.is_empty() {
            if self.is_complete() {
                return "No usages. Scan complete.".to_string();
            }
            lines.push("No usages found, but the scan was incomplete:".to_string());
        } else {
            lines.push(report(&self.usages));
            if !self.is_complete() {
                lines.push(String::new());
                lines.push("The scan was also incomplete:".to_string());
            }
        }
        for issue in &self.incomplete {
            lines.push(format!("{}: {}", issue.path, issue.reason.describe()));
        }
        lines.join("\n")
    }
}

/// Keywords that can introduce a declaration.
const DECLARATION_KEYWORDS: &[&str] = &[
    "class",
    "fun",
    "val",
    "var",
    "interface",
    "object",
    "type",
];

/// Find whole-word uses of `symbol` outside comments and string literals.
///
/// The declaration itself is not a use. In `declaring_path` only the first
/// declaration line is skipped; another reference in that file still counts.
/// Results keep file order and line order, with one entry per matching line.
///
/// This only returns usages. Callers deciding whether to delete should use
/// [`scan_usages`], which also reports incomplete coverage.
pub fn find_usages(
    files: &[(String, &str)],
    symbol: &str,
    declaring_path: &str,
) -> Vec<Usage> {
    if symbol.is_empty() {
        return Vec::new();
    }

    let mut usages = Vec::new();
    for (path, text) in files {
        let (found, _) = scan_text(path, text, symbol, declaring_path);
        usages.extend(found);
    }
    usages
}

/// Scan `files` for usages of `symbol` and record incomplete coverage.
///
/// Unlike [`find_usages`], this never treats a partial scan as proof that the
/// declaration is unused: unreadable, oversized or unknown-type files and
/// texts with parse errors are reported in [`ScanResult::incomplete`].
pub fn scan_usages(
    files: &[SourceFile<'_>],
    symbol: &str,
    declaring_path: &str,
) -> ScanResult {
    let mut result = ScanResult::default();
    if symbol.is_empty() {
        result.incomplete.push(IncompleteScan {
            path: declaring_path.to_string(),
            reason: Incomplete::EmptySymbol,
        });
        return result;
    }

    for file in files {
        let Some(text) = file.text else {
            result.incomplete.push(IncompleteScan {
                path: file.path.clone(),
                reason: file.issue.clone().unwrap_or(Incomplete::Unreadable),
            });
            continue;
        };
        if text.len() > MAX_SCAN_BYTES {
            result.incomplete.push(IncompleteScan {
                path: file.path.clone(),
                reason: Incomplete::Oversized {
                    bytes: text.len(),
                    limit: MAX_SCAN_BYTES,
                },
            });
            continue;
        }
        if !is_known_text_extension(&file.path) {
            result.incomplete.push(IncompleteScan {
                path: file.path.clone(),
                reason: Incomplete::UnknownExtension {
                    extension: extension(&file.path).map(str::to_string),
                },
            });
        }
        let (usages, parse_error) = scan_text(&file.path, text, symbol, declaring_path);
        result.usages.extend(usages);
        if let Some(reason) = parse_error {
            result.incomplete.push(IncompleteScan {
                path: file.path.clone(),
                reason,
            });
        }
    }
    result
}

/// [`scan_usages`] for already-borrowed `(path, text)` pairs.
pub fn scan_texts(
    files: &[(String, &str)],
    symbol: &str,
    declaring_path: &str,
) -> ScanResult {
    let sources: Vec<SourceFile<'_>> = files
        .iter()
        .map(|(path, text)| SourceFile::readable(path.clone(), text))
        .collect();
    scan_usages(&sources, symbol, declaring_path)
}

/// Whether `symbol` has no remaining uses and every file was fully scanned.
///
/// Unreadable files cannot be expressed by this signature; callers that have
/// them should use [`scan_usages`] with [`SourceFile::unreadable`].
pub fn can_delete(files: &[(String, &str)], symbol: &str, declaring_path: &str) -> bool {
    scan_texts(files, symbol, declaring_path).allows_delete(false)
}

/// Remove the declaration line of `symbol` from `text`.
///
/// When the declaration opens a brace block, the matching closing brace is
/// removed too. Returns the new text and the number of removed lines. A symbol
/// with no declaration leaves the text untouched.
pub fn delete_declaration(text: &str, symbol: &str) -> (String, usize) {
    let code = code_lines(text);
    let Some(start) = declaration_index(&code, symbol) else {
        return (text.to_string(), 0);
    };

    let mut depth = 0i32;
    let mut opened = false;
    let mut end = start;
    for (index, line) in code.iter().enumerate().skip(start) {
        for ch in line.chars() {
            match ch {
                '{' => {
                    depth += 1;
                    opened = true;
                }
                '}' => depth -= 1,
                _ => {}
            }
        }
        end = index;
        if opened && depth <= 0 {
            break;
        }
        if index == start && !opened {
            // No brace on the declaration line: this is a one-line declaration.
            break;
        }
    }

    let removed = end - start + 1;
    let mut out = String::with_capacity(text.len());
    for (index, segment) in text.split_inclusive('\n').enumerate() {
        if index < start || index > end {
            out.push_str(segment);
        }
    }
    (out, removed)
}

/// Remove the declaration only when `scan` proves deletion is allowed.
///
/// `force` overrides incomplete coverage, never remaining usages. Returns the
/// new text and removed line count, or a summary explaining the refusal.
pub fn delete_declaration_checked(
    text: &str,
    symbol: &str,
    scan: &ScanResult,
    force: bool,
) -> Result<(String, usize), String> {
    if !scan.allows_delete(force) {
        return Err(scan.summary());
    }
    let (new_text, removed) = delete_declaration(text, symbol);
    if removed == 0 {
        return Err(format!("No declaration of {symbol} in this file."));
    }
    Ok((new_text, removed))
}

/// One line per usage as `path:line: context`, or `No usages.` when empty.
///
/// This only describes the usages it is given; use [`ScanResult::summary`]
/// when incomplete coverage matters.
pub fn report(usages: &[Usage]) -> String {
    if usages.is_empty() {
        return "No usages.".to_string();
    }
    usages
        .iter()
        .map(|usage| format!("{}:{}: {}", usage.path, usage.line, usage.context))
        .collect::<Vec<_>>()
        .join("\n")
}

/// What survives across lines while blanking comments and strings.
#[derive(Clone, Copy, Default)]
struct ScanState {
    block_comment: bool,
    triple_string: bool,
}

impl ScanState {
    /// Parse problem left open at the end of the text, if any.
    fn parse_error(&self) -> Option<&'static str> {
        if self.block_comment {
            Some("unterminated block comment")
        } else if self.triple_string {
            Some("unterminated triple-quoted string")
        } else {
            None
        }
    }
}

/// Blank out comments and string/char literal bodies, keeping code intact.
///
/// Block comments and triple-quoted strings continue across lines, so the
/// caller carries `state` from one line to the next. Other literals end at the
/// line end, matching the editor's recovery for an unterminated quote.
fn code_only(line: &str, state: &mut ScanState) -> String {
    let chars: Vec<char> = line.chars().collect();
    let mut out = String::with_capacity(line.len());
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if state.block_comment {
            if c == '*' && chars.get(i + 1) == Some(&'/') {
                state.block_comment = false;
                i += 2;
                out.push_str("  ");
            } else {
                i += 1;
                out.push(' ');
            }
            continue;
        }
        if state.triple_string {
            if c == '"' && chars.get(i + 1) == Some(&'"') && chars.get(i + 2) == Some(&'"') {
                state.triple_string = false;
                i += 3;
                out.push_str("   ");
            } else {
                i += 1;
                out.push(' ');
            }
            continue;
        }
        if c == '/' && chars.get(i + 1) == Some(&'/') {
            // The rest of the line is a comment.
            break;
        }
        if c == '/' && chars.get(i + 1) == Some(&'*') {
            state.block_comment = true;
            i += 2;
            out.push_str("  ");
            continue;
        }
        if c == '"' && chars.get(i + 1) == Some(&'"') && chars.get(i + 2) == Some(&'"') {
            state.triple_string = true;
            i += 3;
            out.push_str("   ");
            continue;
        }
        if c == '"' || c == '\'' {
            let quote = c;
            i += 1;
            out.push(' ');
            while i < chars.len() {
                if chars[i] == '\\' && i + 1 < chars.len() {
                    // Keep escaped characters, including an escaped quote,
                    // inside the literal.
                    i += 2;
                    out.push_str("  ");
                } else if chars[i] == quote {
                    i += 1;
                    out.push(' ');
                    break;
                } else {
                    i += 1;
                    out.push(' ');
                }
            }
            continue;
        }
        out.push(c);
        i += 1;
    }
    out
}

/// Code-only lines of `text` plus the scan state at the end of the text.
fn code_lines_state(text: &str) -> (Vec<String>, ScanState) {
    let mut state = ScanState::default();
    let lines = text
        .lines()
        .map(|line| code_only(line, &mut state))
        .collect();
    (lines, state)
}

/// Code-only lines of `text`, in order.
fn code_lines(text: &str) -> Vec<String> {
    code_lines_state(text).0
}

/// Scan one file's text.
///
/// Returns its usages and, when the text did not parse cleanly, the reason
/// coverage is incomplete.
fn scan_text(
    path: &str,
    text: &str,
    symbol: &str,
    declaring_path: &str,
) -> (Vec<Usage>, Option<Incomplete>) {
    let (code, state) = code_lines_state(text);
    let declaration = if path == declaring_path {
        declaration_index(&code, symbol)
    } else {
        None
    };

    let mut usages = Vec::new();
    for (index, raw) in text.lines().enumerate() {
        if declaration == Some(index) {
            continue;
        }
        if has_whole_word(&code[index], symbol) {
            usages.push(Usage {
                path: path.to_string(),
                line: index + 1,
                context: raw.trim().to_string(),
            });
        }
    }
    (
        usages,
        state
            .parse_error()
            .map(|reason| Incomplete::ParseError { reason }),
    )
}

/// Extensions whose contents a plain-text whole-word scan can read.
const KNOWN_TEXT_EXTENSIONS: &[&str] = &[
    "c", "cc", "cfg", "cpp", "cs", "csv", "go", "gradle", "groovy", "h", "hpp",
    "html", "ini", "java", "js", "json", "jsx", "kt", "kts", "m", "md", "mm",
    "php", "pro", "properties", "ps1", "py", "rb", "rs", "sbt", "scala", "sh",
    "sql", "swift", "toml", "ts", "tsx", "txt", "xml", "yaml", "yml",
];

/// File extension of `path`, without the dot, if any.
fn extension(path: &str) -> Option<&str> {
    let name = path.rsplit(|c| c == '/' || c == '\\').next().unwrap_or(path);
    let (stem, extension) = name.rsplit_once('.')?;
    if stem.is_empty() || extension.is_empty() {
        None
    } else {
        Some(extension)
    }
}

/// Whether `path` has an extension the textual scan understands.
fn is_known_text_extension(path: &str) -> bool {
    match extension(path) {
        Some(extension) => {
            let lower = extension.to_ascii_lowercase();
            KNOWN_TEXT_EXTENSIONS.contains(&lower.as_str())
        }
        None => false,
    }
}

/// Zero-based index of the first declaration line of `symbol`.
fn declaration_index(code: &[String], symbol: &str) -> Option<usize> {
    if symbol.is_empty() {
        return None;
    }
    code.iter().position(|line| declares(line, symbol))
}

/// Whether one comment-free line declares `symbol`.
fn declares(code: &str, symbol: &str) -> bool {
    let words = words(code);
    for (index, word) in words.iter().enumerate() {
        if !DECLARATION_KEYWORDS.contains(&word.text) {
            continue;
        }
        let name = match word.text {
            "fun" => function_name(code, &words, index),
            "val" | "var" => property_name(code, &words, index),
            _ => words.get(index + 1).map(|next| next.text),
        };
        if name == Some(symbol) {
            return true;
        }
    }
    false
}

/// Identifier-like word with its byte range in the code-only line.
#[derive(Clone, Copy)]
struct Word<'a> {
    text: &'a str,
    start: usize,
    end: usize,
}

/// Identifier words of `code`.
fn words(code: &str) -> Vec<Word<'_>> {
    let mut out = Vec::new();
    let mut start = None;
    for (index, ch) in code.char_indices() {
        if is_word_char(ch) {
            start.get_or_insert(index);
        } else if let Some(begin) = start.take() {
            out.push(Word {
                text: &code[begin..index],
                start: begin,
                end: index,
            });
        }
    }
    if let Some(begin) = start {
        out.push(Word {
            text: &code[begin..],
            start: begin,
            end: code.len(),
        });
    }
    out
}

/// Name declared by `fun`: the word just before the parameter list.
fn function_name<'a>(code: &str, words: &[Word<'a>], keyword: usize) -> Option<&'a str> {
    let after = words[keyword].end;
    match code[after..].find('(') {
        Some(offset) => {
            let open = after + offset;
            words[keyword + 1..]
                .iter()
                .rev()
                .find(|word| word.end <= open)
                .map(|word| word.text)
        }
        None => words.get(keyword + 1).map(|word| word.text),
    }
}

/// Name declared by `val`/`var`, stopping before a type or initializer.
fn property_name<'a>(code: &str, words: &[Word<'a>], keyword: usize) -> Option<&'a str> {
    let first = words.get(keyword + 1)?;
    let tail = &code[first.start..];
    let stop = tail
        .find(|ch| ch == '=' || ch == ':')
        .map(|offset| first.start + offset)
        .or_else(|| {
            words[keyword + 1..]
                .iter()
                .find(|word| word.text == "by")
                .map(|word| word.start)
        })
        .unwrap_or(code.len());
    words[keyword + 1..]
        .iter()
        .rev()
        .find(|word| word.start < stop)
        .map(|word| word.text)
}

/// Letters, digits and `_` form the identifier words the scanner matches.
fn is_word_char(ch: char) -> bool {
    ch.is_alphanumeric() || ch == '_'
}

/// Whether `code` contains `symbol` as a whole word.
fn has_whole_word(code: &str, symbol: &str) -> bool {
    let chars: Vec<char> = code.chars().collect();
    let needle: Vec<char> = symbol.chars().collect();
    if needle.is_empty() || needle.len() > chars.len() {
        return false;
    }
    (0..=chars.len() - needle.len()).any(|start| {
        let end = start + needle.len();
        chars[start..end] == needle[..] && whole_word_at(&chars, start, end)
    })
}

/// Both sides of `[start, end)` are boundaries when neither is a word char.
fn whole_word_at(chars: &[char], start: usize, end: usize) -> bool {
    let before = start.checked_sub(1).map(|index| chars[index]);
    let after = chars.get(end).copied();
    !before.map_or(false, is_word_char) && !after.map_or(false, is_word_char)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unused_symbol_can_be_deleted() {
        let files = vec![("Main.kt".to_string(), "class Main\n")];
        assert!(can_delete(&files, "Main", "Main.kt"));
    }

    #[test]
    fn used_symbol_cannot_be_deleted() {
        let files = vec![(
            "Main.kt".to_string(),
            "class Main\nfun one() { Main() }\nfun two() = Main()\n",
        )];
        let usages = find_usages(&files, "Main", "Main.kt");
        assert_eq!(usages.len(), 2);
        assert!(!can_delete(&files, "Main", "Main.kt"));
    }

    #[test]
    fn comment_occurrence_is_ignored() {
        let files = vec![(
            "Main.kt".to_string(),
            "class Main\n// Main in a line comment\n/* Main in a block comment */\n",
        )];
        assert!(find_usages(&files, "Main", "Main.kt").is_empty());
    }

    #[test]
    fn string_occurrence_is_ignored() {
        let files = vec![(
            "Main.kt".to_string(),
            "class Main\nval text = \"Main\"\nval quote = 'Main'\n",
        )];
        assert!(find_usages(&files, "Main", "Main.kt").is_empty());
    }

    #[test]
    fn declaring_line_is_excluded_but_other_reference_counts() {
        let files = vec![(
            "Main.kt".to_string(),
            "class Main\nval other = Main()\n",
        )];
        let usages = find_usages(&files, "Main", "Main.kt");
        assert_eq!(usages.len(), 1);
        assert_eq!(usages[0].line, 2);
    }

    #[test]
    fn single_line_declaration_is_deleted() {
        let text = "val answer = 42\nval other = 1\n";
        assert_eq!(
            delete_declaration(text, "answer"),
            ("val other = 1\n".to_string(), 1)
        );
    }

    #[test]
    fn block_declaration_is_deleted_through_closing_brace() {
        let text = "class Box {\n    fun value() {\n        1\n    }\n}\nval after = 2\n";
        assert_eq!(
            delete_declaration(text, "Box"),
            ("val after = 2\n".to_string(), 5)
        );
    }

    #[test]
    fn report_formats_each_usage() {
        let usages = vec![
            Usage {
                path: "A.kt".to_string(),
                line: 2,
                context: "val x = foo()".to_string(),
            },
            Usage {
                path: "B.kt".to_string(),
                line: 9,
                context: "foo()".to_string(),
            },
        ];
        assert_eq!(
            report(&usages),
            "A.kt:2: val x = foo()\nB.kt:9: foo()"
        );
        assert_eq!(report(&[]), "No usages.");
    }

    #[test]
    fn missing_declaration_leaves_text_unchanged() {
        let text = "val answer = 42\n";
        assert_eq!(delete_declaration(text, "missing"), (text.to_string(), 0));
    }

    #[test]
    fn clean_scan_is_safe_and_deletes() {
        let source = "class Main {\n}\nfun other() = 1\n";
        let files = vec![SourceFile::readable("Main.kt", source)];
        let scan = scan_usages(&files, "Main", "Main.kt");
        assert!(scan.is_complete());
        assert_eq!(scan.verdict(), DeleteVerdict::Safe);
        assert!(scan.allows_delete(false));

        let (text, removed) =
            delete_declaration_checked(source, "Main", &scan, false).expect("clean scan deletes");
        assert_eq!(text, "fun other() = 1\n");
        assert_eq!(removed, 2);
    }

    #[test]
    fn used_declaration_is_never_safe_even_when_forced() {
        let files = vec![SourceFile::readable(
            "Main.kt",
            "class Main\nfun one() = Main()\n",
        )];
        let scan = scan_usages(&files, "Main", "Main.kt");
        assert_eq!(scan.verdict(), DeleteVerdict::Used);
        assert!(!scan.allows_delete(false));
        assert!(!scan.allows_delete(true));
        assert!(delete_declaration_checked("class Main\n", "Main", &scan, true).is_err());
    }

    #[test]
    fn incomplete_scan_is_not_reported_safe() {
        let files = vec![
            SourceFile::readable("Main.kt", "class Main\n"),
            SourceFile::unreadable("Hidden.kt"),
        ];
        let scan = scan_usages(&files, "Main", "Main.kt");
        assert!(scan.usages.is_empty());
        assert!(!scan.is_complete());
        assert!(!scan.is_safe_to_delete());
        assert_eq!(scan.verdict(), DeleteVerdict::Uncertain);
        assert!(!scan.allows_delete(false));
        assert!(scan.allows_delete(true));
        assert!(delete_declaration_checked("class Main\n", "Main", &scan, false).is_err());
        assert!(delete_declaration_checked("class Main\n", "Main", &scan, true).is_ok());
    }

    #[test]
    fn unknown_extension_makes_scan_incomplete() {
        let files = vec![SourceFile::readable("Weird.bin", "class Main\n")];
        let scan = scan_usages(&files, "Main", "Weird.bin");
        assert!(matches!(
            scan.incomplete.as_slice(),
            [IncompleteScan {
                reason: Incomplete::UnknownExtension {
                    extension: Some(extension),
                },
                ..
            }] if extension == "bin"
        ));
        assert!(!scan.allows_delete(false));
    }

    #[test]
    fn oversized_file_is_reported_not_scanned() {
        let text = " ".repeat(MAX_SCAN_BYTES + 1);
        let files = vec![SourceFile::readable("Big.kt", &text)];
        let scan = scan_usages(&files, "Main", "Big.kt");
        assert!(scan
            .incomplete
            .iter()
            .any(|issue| matches!(issue.reason, Incomplete::Oversized { .. })));
        assert!(!scan.allows_delete(false));
    }

    #[test]
    fn skipped_file_keeps_its_known_reason() {
        let files = vec![
            SourceFile::readable("Main.kt", "class Main\n"),
            SourceFile::skipped("Big.kt", Incomplete::Oversized { bytes: 9, limit: 4 }),
        ];
        let scan = scan_usages(&files, "Main", "Main.kt");
        assert!(scan.incomplete.iter().any(|issue| {
            issue.reason == Incomplete::Oversized { bytes: 9, limit: 4 }
        }));
        assert!(!scan.allows_delete(false));
        assert!(scan.allows_delete(true));
    }

    #[test]
    fn unterminated_block_comment_makes_scan_incomplete() {
        let files = vec![SourceFile::readable(
            "Main.kt",
            "class Main\n/* open\nval x = Main()\n",
        )];
        let scan = scan_usages(&files, "Main", "Main.kt");
        assert!(scan.usages.is_empty());
        assert!(scan
            .incomplete
            .iter()
            .any(|issue| matches!(issue.reason, Incomplete::ParseError { .. })));
        assert_eq!(scan.verdict(), DeleteVerdict::Uncertain);
        assert!(!scan.allows_delete(false));
    }

    #[test]
    fn incomplete_summary_does_not_claim_no_usages() {
        let files = vec![
            SourceFile::readable("Main.kt", "class Main\n"),
            SourceFile::unreadable("Hidden.kt"),
        ];
        let summary = scan_usages(&files, "Main", "Main.kt").summary();
        assert!(!summary.contains("No usages."));
        assert!(summary.contains("incomplete"));
        assert!(summary.contains("Hidden.kt"));
    }
}
