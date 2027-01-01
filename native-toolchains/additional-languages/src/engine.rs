//! Shared lexical/structural analysis engine.
//!
//! All results are lexical or structural within one document. Symbol tables
//! come from configured declaration patterns, navigation resolves names within
//! the same document, and diagnostics cover unterminated comments/strings,
//! unbalanced delimiters and a small set of language-specific rules. This is
//! deliberately not a compiler frontend and makes no semantic-resolution claim.

use crate::lexer::{is_ident_char, scan, word_span};
use crate::languages::{symbol_kind_name, LanguageConfig, SymbolRule};
use crate::types::{
    byte_range_to_range, byte_to_position, Diagnostic, Position, Range, Symbol, Token,
    SEVERITY_WARNING,
};
use regex::Regex;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::{Arc, Mutex, OnceLock};

pub struct Compiled {
    rules: Vec<(Regex, u64)>,
}

static COMPILED: OnceLock<Mutex<HashMap<&'static str, Arc<Compiled>>>> = OnceLock::new();

pub fn compiled(cfg: &'static LanguageConfig) -> Arc<Compiled> {
    let cache = COMPILED.get_or_init(|| Mutex::new(HashMap::new()));
    let mut guard = cache.lock().unwrap_or_else(|poison| poison.into_inner());
    if let Some(compiled) = guard.get(cfg.id) {
        return Arc::clone(compiled);
    }
    let compiled = Arc::new(Compiled {
        rules: cfg
            .rules
            .iter()
            .map(|rule: &SymbolRule| {
                let regex = Regex::new(rule.pattern)
                    .unwrap_or_else(|error| panic!("{}: invalid symbol rule: {error}", cfg.id));
                (regex, rule.kind)
            })
            .collect(),
    });
    guard.insert(cfg.id, Arc::clone(&compiled));
    compiled
}

pub fn tokenize(cfg: &'static LanguageConfig, text: &str) -> Vec<Token> {
    scan(text, &cfg.lex_config()).tokens
}

fn name_eq(cfg: &LanguageConfig, a: &str, b: &str) -> bool {
    if cfg.case_insensitive {
        a.eq_ignore_ascii_case(b)
    } else {
        a == b
    }
}

pub fn symbols(cfg: &'static LanguageConfig, text: &str) -> Vec<Symbol> {
    let lexed = scan(text, &cfg.lex_config());
    let compiled = compiled(cfg);
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for (regex, kind) in &compiled.rules {
        for captures in regex.captures_iter(&lexed.masked) {
            let Some(matched) = captures.iter().skip(1).flatten().next() else {
                continue;
            };
            let mut start = matched.start();
            let mut end = matched.end();
            if start == end {
                continue;
            }
            let raw = &lexed.masked[start..end];
            let trimmed = raw.trim();
            if trimmed.is_empty() {
                continue;
            }
            if trimmed.len() != raw.len() {
                let leading = raw.len() - raw.trim_start().len();
                start += leading;
                end = start + trimmed.len();
            }
            if !seen.insert((start, end)) {
                continue;
            }
            let name = lexed.masked[start..end].to_string();
            out.push(Symbol {
                name,
                kind: *kind,
                range: byte_range_to_range(text, start, end),
            });
            if out.len() >= 512 {
                break;
            }
        }
        if out.len() >= 512 {
            break;
        }
    }
    out.sort_by_key(|s| (s.range.start.line, s.range.start.character));
    out
}

pub fn diagnostics(cfg: &'static LanguageConfig, text: &str) -> Vec<Diagnostic> {
    let mut out = scan(text, &cfg.lex_config()).diagnostics;
    if cfg.id == "rst" {
        out.extend(rst_diagnostics(text));
    }
    out.sort_by_key(|d| (d.range.start.line, d.range.start.character));
    out
}

fn rst_diagnostics(text: &str) -> Vec<Diagnostic> {
    let mut out = Vec::new();
    let mut lines: Vec<(usize, &str)> = Vec::new();
    let mut offset = 0usize;
    for raw in text.split_inclusive('\n') {
        let content = raw.trim_end_matches(['\r', '\n']);
        lines.push((offset, content));
        offset += raw.len();
    }
    let underline_chars = "=-~^\"'`#*+";
    for pair in lines.windows(2) {
        let (title_at, title) = pair[0];
        let (underline_at, underline) = pair[1];
        let trimmed_title = title.trim();
        let trimmed_underline = underline.trim();
        if trimmed_title.is_empty() || trimmed_underline.len() < 3 {
            continue;
        }
        let ch = trimmed_underline.chars().next().unwrap_or(' ');
        if !underline_chars.contains(ch) || !trimmed_underline.chars().all(|c| c == ch) {
            continue;
        }
        if trimmed_underline.chars().count() < trimmed_title.chars().count() {
            let start = underline_at + underline.find(ch).unwrap_or(0);
            out.push(Diagnostic {
                range: byte_range_to_range(text, start, underline_at + underline.len()),
                severity: SEVERITY_WARNING,
                message: "Title underline is shorter than the title".to_string(),
                source: Some("rstudio-lang-lsp".to_string()),
            });
        }
        let _ = title_at;
    }
    out
}

fn word_at(cfg: &LanguageConfig, masked: &str, byte: usize) -> Option<(String, Range, usize, usize)> {
    let byte = byte.min(masked.len());
    let range = word_span(masked, byte, cfg.extra_ident)?;
    let start = position_to_byte_unchecked(masked, range.start);
    let end = position_to_byte_unchecked(masked, range.end);
    Some((masked[start..end].to_string(), range, start, end))
}

fn position_to_byte_unchecked(text: &str, position: Position) -> usize {
    crate::types::position_to_byte(text, position).unwrap_or(text.len())
}

/// Locate the innermost `{ ... }` block enclosing `byte` inside comment/string-masked source.
fn enclosing_block_span(masked: &str, byte: usize) -> Option<(usize, usize)> {
    let bytes = masked.as_bytes();
    let target = byte.min(bytes.len());
    let mut stack: Vec<usize> = Vec::new();
    let mut best: Option<(usize, usize)> = None;
    for (i, &b) in bytes.iter().enumerate() {
        if b == b'{' {
            stack.push(i);
        } else if b == b'}' {
            if let Some(open) = stack.pop() {
                if open < target && target <= i {
                    best = Some((open, i + 1));
                    break;
                }
            }
        }
    }
    best
}

/// True if `name` is declared as a local variable inside `[block_start, block_end)` or as a
/// parameter in the signature header immediately preceding `block_start`.
fn is_local_symbol_in_block(masked: &str, name: &str, block_start: usize, block_end: usize) -> bool {
    let block = &masked[block_start..block_end.min(masked.len())];
    for kw in ["let mut ", "let ", "const ", "var ", "val ", "auto "] {
        let needle = format!("{kw}{name}");
        let mut off = 0usize;
        while let Some(rel) = block[off..].find(&needle) {
            let after = off + rel + needle.len();
            let next = block[after..].chars().next();
            if next.is_none_or(|c| !c.is_ascii_alphanumeric() && c != '_') {
                return true;
            }
            off = after;
        }
    }
    // Check function parameter list immediately preceding `{` (e.g. `fn f(x: i32) {` or `function f(x) {`).
    let header_start = block_start.saturating_sub(240);
    let header = &masked[header_start..block_start];
    if let (Some(po), Some(pc)) = (header.rfind('('), header.rfind(')')) {
        if po < pc {
            let params = &header[po + 1..pc];
            let mut cur = String::new();
            for ch in params.chars() {
                if ch.is_ascii_alphanumeric() || ch == '_' {
                    cur.push(ch);
                } else {
                    if cur == name {
                        return true;
                    }
                    cur.clear();
                }
            }
            if cur == name {
                return true;
            }
        }
    }
    false
}

/// Infer a conservative type label for `name` from declarations at or before `cursor_line`.
pub fn infer_type(cfg: &'static LanguageConfig, text: &str, name: &str, cursor_line: usize) -> Option<String> {
    let lines: Vec<&str> = text.lines().collect();
    let max_line = cursor_line.min(lines.len().saturating_sub(1));
    for line in lines[..=max_line].iter().rev() {
        let t = line.trim();
        if t.starts_with(cfg.line_comment) && !cfg.line_comment.is_empty() {
            continue;
        }
        // Check `let x: Type`, `val x: Type`, `var x: Type`, `const x: Type`, `x: Type =`
        for prefix in ["let mut ", "let ", "const ", "var ", "val ", ""] {
            if let Some(rest) = if prefix.is_empty() { Some(t) } else { t.strip_prefix(prefix) } {
                if let Some(after_name) = rest.strip_prefix(name) {
                    let after_trim = after_name.trim_start();
                    if let Some(after_colon) = after_trim.strip_prefix(':') {
                        let ty: String = after_colon
                            .trim()
                            .chars()
                            .take_while(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '<' | '>' | '[' | ']' | '?' | '.'))
                            .collect();
                        if !ty.is_empty() {
                            return Some(ty);
                        }
                    }
                    if let Some(rhs) = after_trim.strip_prefix('=') {
                        let rv = rhs.trim();
                        if rv.starts_with('=') { continue; }
                        if rv.starts_with('"') || rv.starts_with('\'') || rv.starts_with('`') {
                            return Some("string".to_string());
                        }
                        if rv.starts_with("true") || rv.starts_with("false") || rv.starts_with("True") || rv.starts_with("False") {
                            return Some("bool".to_string());
                        }
                        if rv.starts_with('[') {
                            return Some("Array".to_string());
                        }
                        if rv.starts_with('{') {
                            return Some("Object".to_string());
                        }
                        if let Some(rest_new) = rv.strip_prefix("new ") {
                            let ty: String = rest_new.trim().chars().take_while(|c| c.is_ascii_alphanumeric() || *c == '_').collect();
                            if !ty.is_empty() { return Some(ty); }
                        }
                        if let Some((ty, _)) = rv.split_once("::") {
                            let ty = ty.trim();
                            if ty.chars().next().is_some_and(|c| c.is_ascii_uppercase()) {
                                return Some(ty.to_string());
                            }
                        }
                        let ctor: String = rv.chars().take_while(|c| c.is_ascii_alphanumeric() || *c == '_').collect();
                        if !ctor.is_empty() && ctor.chars().next().is_some_and(|c| c.is_ascii_uppercase()) && rv[ctor.len()..].trim_start().starts_with('(') {
                            return Some(ctor);
                        }
                        let num: String = rv.chars().take_while(|c| c.is_ascii_digit() || *c == '.').collect();
                        if !num.is_empty() && num.chars().next().is_some_and(|c| c.is_ascii_digit()) {
                            return Some(if num.contains('.') { "float" } else { "int" }.to_string());
                        }
                    }
                }
            }
        }
        // Check C/Java/Go style `Type name = ...` or `Type name;`
        if let Some((lhs, _)) = t.split_once('=') {
            let parts: Vec<&str> = lhs.split_whitespace().collect();
            if parts.len() == 2 && parts[1] == name && parts[0].chars().next().is_some_and(|c| c.is_ascii_uppercase() || matches!(parts[0], "int" | "long" | "double" | "float" | "boolean" | "bool" | "char" | "String")) {
                return Some(parts[0].to_string());
            }
        }
    }
    None
}

/// Extract the dot-completion receiver identifier immediately before `byte` (e.g. `user.` -> `user`).
pub fn dot_receiver(text: &str, byte: usize) -> Option<(String, String)> {
    let before = &text[..byte.min(text.len())];
    let prefix_start = before
        .rfind(|c: char| !c.is_ascii_alphanumeric() && c != '_')
        .map(|i| i + 1)
        .unwrap_or(0);
    let prefix = before[prefix_start..].to_lowercase();
    let before_ident = before[..prefix_start].trim_end();
    let without_dot = before_ident.strip_suffix('.')?;
    let recv_start = without_dot
        .rfind(|c: char| !c.is_ascii_alphanumeric() && c != '_')
        .map(|i| i + 1)
        .unwrap_or(0);
    let recv = without_dot[recv_start..].trim();
    if recv.is_empty() { None } else { Some((recv.to_string(), prefix)) }
}

/// Extract field/method members declared inside `struct/class/interface/impl <type_name>`.
pub fn members_of_type(text: &str, type_name: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    let lines: Vec<&str> = text.lines().collect();
    for (i, line) in lines.iter().enumerate() {
        let t = line.trim();
        let is_decl = ["struct ", "class ", "interface ", "type ", "impl ", "record ", "data class "]
            .iter()
            .any(|kw| {
                t.strip_prefix(kw)
                    .or_else(|| t.strip_prefix("pub ").and_then(|r| r.strip_prefix(kw)))
                    .or_else(|| t.strip_prefix("export ").and_then(|r| r.strip_prefix(kw)))
                    .is_some_and(|rest| {
                        let nm: String = rest.trim().chars().take_while(|c| c.is_ascii_alphanumeric() || *c == '_').collect();
                        nm == type_name
                    })
            });
        if !is_decl {
            continue;
        }
        // Brace block body
        if t.contains('{') || lines.get(i + 1).is_some_and(|l| l.trim().starts_with('{')) {
            let mut depth = 0i32;
            let mut started = false;
            for bl in &lines[i..] {
                let bt = bl.trim();
                for ch in bt.chars() {
                    if ch == '{' { depth += 1; started = true; } else if ch == '}' { depth -= 1; }
                }
                if !started { continue; }
                if depth <= 0 && bt.contains('}') { break; }
                if bt.starts_with('{') || bt.starts_with("//") || bt.starts_with("/*") || bt.is_empty() { continue; }
                let cleaned = bt.strip_prefix("pub ").unwrap_or(bt).strip_prefix("private ").unwrap_or(bt).strip_prefix("def ").unwrap_or(bt).strip_prefix("fn ").unwrap_or(bt).strip_prefix("func ").unwrap_or(bt).strip_prefix("fun ").unwrap_or(bt).trim();
                let mem: String = cleaned.chars().take_while(|c| c.is_ascii_alphanumeric() || *c == '_').collect();
                if !mem.is_empty() && mem != type_name && !matches!(mem.as_str(), "struct" | "class" | "interface" | "impl" | "return" | "if" | "for" | "let" | "const" | "var" | "val") && seen.insert(mem.clone()) {
                    let kind = if bt.contains('(') && (bt.contains("fn ") || bt.contains("def ") || bt.contains("func ") || bt.contains("fun ") || bt.ends_with('{')) {
                        "method"
                    } else {
                        "field"
                    };
                    out.push((mem, format!("{type_name}.{kind}")));
                }
            }
        } else if t.ends_with(':') {
            // Python indented class body
            let base_indent = line.bytes().take_while(|&b| b == b' ' || b == b'\t').count();
            for bl in &lines[i + 1..] {
                let trimmed = bl.trim();
                if trimmed.is_empty() { continue; }
                let indent = bl.bytes().take_while(|&b| b == b' ' || b == b'\t').count();
                if indent <= base_indent { break; }
                if let Some(after) = trimmed.strip_prefix("def ") {
                    let m: String = after.trim().chars().take_while(|c| c.is_ascii_alphanumeric() || *c == '_').collect();
                    if !m.is_empty() && m != "__init__" && seen.insert(m.clone()) {
                        out.push((m, format!("{type_name}.method")));
                    }
                } else if let Some((lhs, _)) = trimmed.split_once(':') {
                    let m = lhs.trim();
                    if !m.is_empty() && m.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') && seen.insert(m.to_string()) {
                        out.push((m.to_string(), format!("{type_name}.field")));
                    }
                }
            }
        }
    }
    out
}

pub fn hover(cfg: &'static LanguageConfig, text: &str, byte: usize) -> Option<String> {
    let lexed = scan(text, &cfg.lex_config());
    let (name, _, _, _) = word_at(cfg, &lexed.masked, byte)?;
    let cursor_line = byte_to_position(text, byte).line;
    let inferred = infer_type(cfg, text, &name, cursor_line);
    let symbol = symbols(cfg, text)
        .into_iter()
        .find(|symbol| name_eq(cfg, &symbol.name, &name));
    if let Some(symbol) = symbol {
        let line = text
            .lines()
            .nth(symbol.range.start.line)
            .unwrap_or_default()
            .trim()
            .chars()
            .take(140)
            .collect::<String>();
        let ty_note = inferred
            .map(|ty| format!(" — type `{ty}`"))
            .unwrap_or_default();
        return Some(format!(
            "**{}** `{}`{ty_note} — {} declaration (line {})\n\n`{}`",
            symbol_kind_name(symbol.kind),
            symbol.name,
            cfg.name,
            symbol.range.start.line + 1,
            line
        ));
    }
    if let Some(ty) = inferred {
        return Some(format!("**{}** `{}`: `{ty}` (inferred type)", cfg.name, name));
    }
    let keyword = if cfg.case_insensitive {
        cfg.keywords.iter().any(|k| k.eq_ignore_ascii_case(&name))
    } else {
        cfg.keywords.contains(&name.as_str())
    };
    if keyword {
        Some(format!("**{}** keyword `{}` (lexical match)", cfg.name, name))
    } else {
        Some(format!(
            "**{}** identifier `{}` (lexical match; no symbol found in this document)",
            cfg.name, name
        ))
    }
}

pub fn completion(cfg: &'static LanguageConfig, text: &str, byte: usize) -> Vec<crate::types::CompletionItem> {
    let lexed = scan(text, &cfg.lex_config());
    let byte = byte.min(lexed.masked.len());
    // Context-aware member completion after `receiver.`
    if let Some((recv, prefix)) = dot_receiver(&lexed.masked, byte) {
        let cursor_line = byte_to_position(text, byte).line;
        let ty = infer_type(cfg, text, &recv, cursor_line).unwrap_or(recv);
        let mems = members_of_type(text, &ty);
        if !mems.is_empty() {
            return mems
                .into_iter()
                .filter(|(label, _)| label.to_lowercase().starts_with(&prefix))
                .map(|(label, detail)| crate::types::CompletionItem {
                    insert_text: label.clone(),
                    label,
                    detail: Some(detail),
                })
                .collect();
        }
    }
    let mut start = byte;
    while let Some(ch) = lexed.masked[..start].chars().next_back() {
        if is_ident_char(ch, cfg.extra_ident) {
            start -= ch.len_utf8();
        } else {
            break;
        }
    }
    let prefix = lexed.masked[start..byte].to_lowercase();
    let mut items: BTreeMap<String, String> = BTreeMap::new();
    for keyword in cfg.keywords {
        items
            .entry((*keyword).to_string())
            .or_insert_with(|| format!("{} keyword", cfg.id));
    }
    for symbol in symbols(cfg, text) {
        items
            .entry(symbol.name.clone())
            .or_insert_with(|| format!("{} {}", symbol_kind_name(symbol.kind), cfg.id));
    }
    for (label, detail) in cfg.completion {
        items.insert((*label).to_string(), (*detail).to_string());
    }
    items
        .into_iter()
        .filter(|(label, _)| label.to_lowercase().starts_with(&prefix))
        .take(200)
        .map(|(label, detail)| crate::types::CompletionItem {
            insert_text: label.clone(),
            label,
            detail: Some(detail),
        })
        .collect()
}

/// Extract imported module/file stem hints from a document for ranking cross-file lookups.
pub fn imported_stems(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    for line in text.lines() {
        let t = line.trim();
        for pat in ["from ", "import ", "use ", "require(", "#include "] {
            if t.starts_with(pat) || (pat == "require(" && t.contains("require(")) {
                let rest = if pat == "require(" {
                    t.split("require(").nth(1).unwrap_or("")
                } else {
                    &t[pat.len()..]
                };
                let token: String = rest
                    .trim_start_matches(['"', '\'', '<', '.', '/'])
                    .chars()
                    .take_while(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '/' | '.'))
                    .collect();
                if let Some(stem) = token
                    .rsplit(['/', '\\', ':'])
                    .next()
                    .map(|s| s.split('.').next().unwrap_or(s))
                {
                    if !stem.is_empty() && !out.iter().any(|x| x == stem) {
                        out.push(stem.to_ascii_lowercase());
                    }
                }
            }
        }
    }
    out
}

/// Resolve definition with scope-aware shadowing: prefers the nearest declaration
/// at or before `byte`'s line inside the active document before falling back to
/// forward declarations.
pub fn definition(cfg: &'static LanguageConfig, text: &str, byte: usize) -> Option<Range> {
    let lexed = scan(text, &cfg.lex_config());
    let (name, _, _, _) = word_at(cfg, &lexed.masked, byte)?;
    let cursor_line = byte_to_position(text, byte).line;
    let matches: Vec<Range> = symbols(cfg, text)
        .into_iter()
        .filter(|symbol| name_eq(cfg, &symbol.name, &name))
        .map(|symbol| symbol.range)
        .collect();
    matches
        .iter()
        .copied()
        .rev()
        .find(|r| r.start.line <= cursor_line)
        .or_else(|| matches.first().copied())
}

/// Return `(ranges, is_local_scope)`: when the cursor sits inside a `{ ... }` block where
/// `name` is locally declared (via `let`/`const`/`var`/`val` or parameter list), limit
/// matches to that block so sibling functions' shadowed locals are untouched.
pub fn scoped_references(cfg: &'static LanguageConfig, text: &str, byte: usize) -> (Vec<Range>, bool) {
    let lexed = scan(text, &cfg.lex_config());
    let Some((name, _, _, _)) = word_at(cfg, &lexed.masked, byte) else {
        return (Vec::new(), false);
    };
    let span = enclosing_block_span(&lexed.masked, byte).and_then(|(s, e)| {
        if is_local_symbol_in_block(&lexed.masked, &name, s, e) {
            Some((s, e))
        } else {
            None
        }
    });
    let (lo, hi, is_local) = match span {
        Some((s, e)) => (s, e, true),
        None => (0, lexed.masked.len(), false),
    };
    let mut out = Vec::new();
    let mut i = lo;
    while i < hi {
        let ch = lexed.masked[i..].chars().next().unwrap();
        if is_ident_char(ch, cfg.extra_ident) {
            let start = i;
            i += ch.len_utf8();
            while i < hi {
                let next = lexed.masked[i..].chars().next().unwrap();
                if is_ident_char(next, cfg.extra_ident) {
                    i += next.len_utf8();
                } else {
                    break;
                }
            }
            let word = &lexed.masked[start..i];
            if name_eq(cfg, word, &name) {
                out.push(byte_range_to_range(text, start, i));
            }
        } else {
            i += ch.len_utf8();
        }
    }
    (out, is_local)
}

pub fn references(cfg: &'static LanguageConfig, text: &str, byte: usize) -> Vec<Range> {
    scoped_references(cfg, text, byte).0
}

/// Return `(name, range)` of the identifier at `byte` if it is a valid
/// non-keyword symbol suitable for rename.
pub fn preparable_rename(cfg: &'static LanguageConfig, text: &str, byte: usize) -> Option<(String, Range)> {
    let lexed = scan(text, &cfg.lex_config());
    let (name, range, _, _) = word_at(cfg, &lexed.masked, byte)?;
    let is_kw = if cfg.case_insensitive {
        cfg.keywords.iter().any(|k| k.eq_ignore_ascii_case(&name))
    } else {
        cfg.keywords.contains(&name.as_str())
    };
    if is_kw || name.chars().next().is_some_and(|c| c.is_ascii_digit()) {
        return None;
    }
    Some((name, range))
}

/// Find all masked (non-comment, non-string) identifier occurrences matching `name`.
pub fn occurrences_of(cfg: &'static LanguageConfig, text: &str, name: &str) -> Vec<Range> {
    let lexed = scan(text, &cfg.lex_config());
    let mut out = Vec::new();
    let mut i = 0usize;
    while i < lexed.masked.len() {
        let ch = lexed.masked[i..].chars().next().unwrap();
        if is_ident_char(ch, cfg.extra_ident) {
            let start = i;
            i += ch.len_utf8();
            while i < lexed.masked.len() {
                let next = lexed.masked[i..].chars().next().unwrap();
                if is_ident_char(next, cfg.extra_ident) {
                    i += next.len_utf8();
                } else {
                    break;
                }
            }
            let word = &lexed.masked[start..i];
            if name_eq(cfg, word, name) {
                out.push(byte_range_to_range(text, start, i));
            }
        } else {
            i += ch.len_utf8();
        }
    }
    out
}

/// Conservative formatting: normalize CRLF, trim trailing horizontal
/// whitespace and end non-empty text with exactly one newline.
pub fn format(text: &str) -> Result<String, String> {
    format_with_options(text, 4, true)
}

/// Formatting respecting LSP `tabSize` and `insertSpaces` options.
pub fn format_with_options(text: &str, tab_size: usize, insert_spaces: bool) -> Result<String, String> {
    let normalized = text.replace("\r\n", "\n").replace('\r', "\n");
    let spaces = " ".repeat(tab_size.clamp(1, 16));
    let mut lines: Vec<String> = normalized
        .split('\n')
        .map(|line| {
            let trimmed = line.trim_end_matches([' ', '\t']);
            if insert_spaces {
                let lead_tabs = trimmed.bytes().take_while(|&b| b == b'\t').count();
                if lead_tabs > 0 {
                    format!("{}{}", spaces.repeat(lead_tabs), &trimmed[lead_tabs..])
                } else {
                    trimmed.to_string()
                }
            } else {
                trimmed.to_string()
            }
        })
        .collect();
    while lines.last().is_some_and(|line| line.is_empty()) {
        lines.pop();
    }
    let mut out = lines.join("\n");
    if !out.is_empty() {
        out.push('\n');
    }
    Ok(out)
}

/// Generate real, safe quick-fix edits for common formatting issues in `text`.
pub fn quick_fixes(text: &str) -> Vec<(&'static str, String)> {
    let mut fixes = Vec::new();
    if text.lines().any(|l| l.ends_with(' ') || l.ends_with('\t')) {
        if let Ok(cleaned) = format(text) {
            if cleaned != text {
                fixes.push(("Trim trailing whitespace and normalize EOF", cleaned));
            }
        }
    } else if !text.is_empty() && !text.ends_with('\n') {
        let mut with_nl = text.to_string();
        with_nl.push('\n');
        fixes.push(("Add missing trailing newline", with_nl));
    }
    fixes
}

/// Position (UTF-16) variant of hover for callers that work in LSP positions.
pub fn hover_at(cfg: &'static LanguageConfig, text: &str, position: Position) -> Option<String> {
    let byte = crate::types::position_to_byte(text, position)?;
    hover(cfg, text, byte)
}

pub fn byte_from_position(text: &str, position: Position) -> Option<usize> {
    crate::types::position_to_byte(text, position)
}

pub fn position_from_byte(text: &str, byte: usize) -> Position {
    byte_to_position(text, byte)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::languages::find_by_id;

    #[test]
    fn all_symbol_rules_compile() {
        for lang in crate::languages::registry() {
            let compiled = compiled(lang);
            assert_eq!(compiled.rules.len(), lang.rules.len());
        }
    }

    #[test]
    fn every_language_has_symbols_on_a_representative_fixture() {
        for lang in crate::languages::registry() {
            let fixture_dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("fixtures");
            let path = lang
                .extensions
                .iter()
                .map(|ext| fixture_dir.join(format!("{}.{}", sample_stem(lang.id), ext)))
                .find(|p| p.exists());
            let Some(path) = path else { continue };
            let text = std::fs::read_to_string(&path).unwrap();
            let syms = symbols(lang, &text);
            assert!(!syms.is_empty(), "{} fixture produced no symbols", lang.id);
        }
    }

    fn sample_stem(id: &str) -> &str {
        id
    }

    #[test]
    fn diagnostics_flag_unterminated_inputs() {
        let nim = find_by_id("nim").unwrap();
        let diags = diagnostics(nim, "proc broken() =\n  echo \"unclosed\n");
        assert!(diags.iter().any(|d| d.message.contains("Unterminated string")));
        let py = find_by_id("python").unwrap();
        let diags = diagnostics(py, "def f(:\n    pass\n");
        assert!(diags.iter().any(|d| d.message.contains("Unterminated")) || diags.iter().any(|d| d.message.contains("Expected")));
    }

    #[test]
    fn hover_completion_definition_are_lexical() {
        let nim = find_by_id("nim").unwrap();
        let text = "proc greet(name: string): string =\n  result = name\n";
        let syms = symbols(nim, text);
        assert_eq!(syms[0].name, "greet");
        let byte = text.find("greet").unwrap() + 1;
        assert!(hover(nim, text, byte).unwrap().contains("declaration"));
        assert!(completion(nim, text, byte).iter().any(|c| c.label == "greet"));
        let use_byte = text.rfind("greet").unwrap_or(byte);
        assert!(definition(nim, text, use_byte).is_some() || definition(nim, text, byte).is_some());
        assert!(references(nim, text, byte).len() >= 1);
    }
}
