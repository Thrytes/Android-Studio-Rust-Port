//! Compose preview metadata extraction: read Kotlin source and pull the
//! `@Preview` annotations that describe how a composable should be rendered.
//!
//! This is a structural parser, not a Kotlin compiler. It strips comments
//! (Kotlin block comments nest), keeps string literals intact, and only
//! understands the annotation shapes Compose tooling actually emits:
//! `@Preview(...)` directly above `@Composable fun` declarations and
//! multipreview templates (`@Preview(...) ... annotation class FooPreviews`)
//! that later appear as `@FooPreviews` on a function.
//!
//! Named arguments are read only when the value is a plain literal (string,
//! non-negative int or bool). Anything else - `UI_MODE_NIGHT_YES`,
//! `Devices.PIXEL_4`, array expressions - is tolerated and left as `None`
//! rather than guessed at.
//!
//! Everything is std-only and panic-free: malformed input yields fewer
//! previews, never an exception.

use std::collections::{BTreeMap, HashMap};

/// One `@Preview` annotation attached to a composable.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Preview {
    /// Composable function the annotation decorates. Empty for the entries
    /// returned by [`parse_multipreview`], which are templates, not attached
    /// to a function yet.
    pub function: String,
    /// `name` argument: display name of the preview.
    pub name: Option<String>,
    /// `group` argument: bucket used to organise previews in the UI.
    pub group: Option<String>,
    /// `widthDp` argument: preview width in dp.
    pub width_dp: Option<u32>,
    /// `heightDp` argument: preview height in dp.
    pub height_dp: Option<u32>,
    /// `locale` argument, e.g. `"fr-rCA"`.
    pub locale: Option<String>,
    /// `uiMode` argument (bit mask from `Configuration.UI_MODE_*`).
    pub ui_mode: Option<u32>,
    /// `nightMode` argument.
    pub night_mode: Option<u32>,
    /// `device` argument, e.g. `"id:pixel_4"` or a `spec:` string.
    pub device: Option<String>,
    /// `showBackground` argument, default `false` like Compose.
    pub show_background: bool,
    /// `showSystemUi` argument, default `false` like Compose.
    pub show_system_ui: bool,
}

/// An annotation as written in source: simple name plus the raw text between
/// its parentheses.
#[derive(Debug, Clone)]
struct RawAnnotation {
    name: String,
    args: Option<String>,
}

/// Collect the `@Preview(...)` annotations attached to `@Composable fun`
/// declarations, in source order.
///
/// Multipreview annotations (`@ThemePreviews`) are expanded in place using the
/// templates declared in the same source, so one function annotated with a
/// template contributes one [`Preview`] per template entry.
pub fn parse_previews(source: &str) -> Vec<Preview> {
    let (functions, multipreviews) = scan(source);

    let mut templates: HashMap<String, Vec<Preview>> = HashMap::new();
    for (name, annotations) in &multipreviews {
        let previews = previews_from(annotations);
        if !previews.is_empty() {
            templates.insert(name.clone(), previews);
        }
    }

    let mut out = Vec::new();
    for (function, annotations) in functions {
        let is_composable = annotations.iter().any(|a| a.name == "Composable");
        if !is_composable {
            continue;
        }
        for annotation in &annotations {
            if annotation.name == "Preview" {
                let mut preview = parse_preview_args(annotation.args.as_deref());
                preview.function = function.clone();
                out.push(preview);
            } else if let Some(template) = templates.get(&annotation.name) {
                for entry in template {
                    let mut preview = entry.clone();
                    preview.function = function.clone();
                    out.push(preview);
                }
            }
        }
    }
    out
}

/// Collect multipreview template declarations: annotation classes decorated
/// with one or more `@Preview(...)` annotations.
///
/// Returns `(annotation class name, previews)` in source order. Templates with
/// no `@Preview` are not reported.
pub fn parse_multipreview(source: &str) -> Vec<(String, Vec<Preview>)> {
    let (_, multipreviews) = scan(source);
    multipreviews
        .into_iter()
        .map(|(name, annotations)| (name, previews_from(&annotations)))
        .filter(|(_, previews)| !previews.is_empty())
        .collect()
}

/// Group previews by their `group` argument, defaulting to `""`.
///
/// The default group comes first and the remaining groups are sorted
/// alphabetically; previews keep their original order inside a group.
pub fn group_by_group(previews: &[Preview]) -> Vec<(String, Vec<Preview>)> {
    let mut groups: BTreeMap<String, Vec<Preview>> = BTreeMap::new();
    for preview in previews {
        groups
            .entry(preview.group.clone().unwrap_or_default())
            .or_default()
            .push(preview.clone());
    }
    groups.into_iter().collect()
}

fn previews_from(annotations: &[RawAnnotation]) -> Vec<Preview> {
    annotations
        .iter()
        .filter(|a| a.name == "Preview")
        .map(|a| parse_preview_args(a.args.as_deref()))
        .collect()
}

fn parse_preview_args(args: Option<&str>) -> Preview {
    let mut preview = Preview::default();
    let Some(args) = args else {
        return preview;
    };
    for arg in split_top_level_args(args) {
        let Some((key, value)) = split_named_arg(arg) else {
            continue;
        };
        match key.trim() {
            "name" => preview.name = parse_string_literal(value),
            "group" => preview.group = parse_string_literal(value),
            "widthDp" => preview.width_dp = parse_u32_literal(value),
            "heightDp" => preview.height_dp = parse_u32_literal(value),
            "locale" => preview.locale = parse_string_literal(value),
            "uiMode" => preview.ui_mode = parse_u32_literal(value),
            "nightMode" => preview.night_mode = parse_u32_literal(value),
            "device" => preview.device = parse_string_literal(value),
            "showBackground" => {
                if let Some(flag) = parse_bool_literal(value) {
                    preview.show_background = flag;
                }
            }
            "showSystemUi" => {
                if let Some(flag) = parse_bool_literal(value) {
                    preview.show_system_ui = flag;
                }
            }
            _ => {}
        }
    }
    preview
}

/// Walk the source once, returning every function declaration with the
/// annotations that preceded it, plus every `annotation class` declaration
/// with its annotations.
fn scan(source: &str) -> (Vec<(String, Vec<RawAnnotation>)>, Vec<(String, Vec<RawAnnotation>)>) {
    let cleaned = strip_comments(source);
    let mut scanner = Scanner::new(&cleaned);
    let mut pending: Vec<RawAnnotation> = Vec::new();
    let mut functions = Vec::new();
    let mut multipreviews = Vec::new();
    let mut annotation_modifier = false;

    while let Some(c) = scanner.peek_char() {
        if c.is_whitespace() {
            scanner.bump();
            continue;
        }
        match c {
            '@' => {
                scanner.bump();
                pending.push(scanner.read_annotation());
                annotation_modifier = false;
            }
            '"' => scanner.pos = skip_string_at(scanner.src, scanner.pos),
            '\'' => scanner.pos = skip_char_at(scanner.src, scanner.pos),
            '`' => {
                let _ = scanner.read_backtick();
            }
            ')' | '}' | '{' | ';' => {
                // Delimiters end a declaration/annotation context: drop any
                // annotations that leaked in from parameter lists or bodies.
                pending.clear();
                annotation_modifier = false;
                scanner.bump();
            }
            c if is_ident_char(c) => {
                let word = scanner.read_word();
                match word {
                    "fun" => {
                        let name = scanner.read_fun_name();
                        functions.push((name, std::mem::take(&mut pending)));
                        annotation_modifier = false;
                    }
                    "annotation" => annotation_modifier = true,
                    "class" => {
                        let name = scanner.read_declaration_name();
                        if annotation_modifier && !name.is_empty() {
                            multipreviews.push((name, std::mem::take(&mut pending)));
                        } else {
                            pending.clear();
                        }
                        annotation_modifier = false;
                    }
                    "object" | "interface" | "val" | "var" | "typealias" | "enum" => {
                        pending.clear();
                        annotation_modifier = false;
                    }
                    _ => {}
                }
            }
            _ => scanner.bump(),
        }
    }
    (functions, multipreviews)
}

/// Remove line and block comments while preserving string and char literals.
///
/// Kotlin block comments nest, so a depth counter is used. Newlines inside
/// block comments are kept so token separation is preserved.
fn strip_comments(source: &str) -> String {
    let mut out = String::with_capacity(source.len());
    let mut i = 0;
    while i < source.len() {
        let rest = &source[i..];
        if rest.starts_with("//") {
            out.push(' ');
            while i < source.len() {
                let c = source[i..].chars().next().unwrap();
                if c == '\n' {
                    break;
                }
                i += c.len_utf8();
            }
        } else if rest.starts_with("/*") {
            out.push(' ');
            i += 2;
            let mut depth = 1usize;
            while i < source.len() && depth > 0 {
                let rest = &source[i..];
                if rest.starts_with("/*") {
                    depth += 1;
                    i += 2;
                } else if rest.starts_with("*/") {
                    depth -= 1;
                    i += 2;
                } else {
                    let c = rest.chars().next().unwrap();
                    if c == '\n' {
                        out.push('\n');
                    }
                    i += c.len_utf8();
                }
            }
        } else if rest.starts_with("\"\"\"") || rest.starts_with('"') || rest.starts_with('\'') {
            let end = if rest.starts_with('"') {
                skip_string_at(source, i)
            } else {
                skip_char_at(source, i)
            };
            out.push_str(&source[i..end]);
            i = end;
        } else {
            let c = rest.chars().next().unwrap();
            out.push(c);
            i += c.len_utf8();
        }
    }
    out
}

/// Skip a Kotlin string literal starting at `start` (which must point at a
/// quote), returning the index just past it. Handles raw strings and escapes;
/// an unterminated literal consumes the rest of the input.
fn skip_string_at(src: &str, start: usize) -> usize {
    if src[start..].starts_with("\"\"\"") {
        let mut i = start + 3;
        while i < src.len() {
            if src[i..].starts_with("\"\"\"") {
                return i + 3;
            }
            i += src[i..].chars().next().unwrap().len_utf8();
        }
        src.len()
    } else {
        let mut i = start + 1;
        while i < src.len() {
            let c = src[i..].chars().next().unwrap();
            if c == '\\' {
                i += 1;
                if i < src.len() {
                    i += src[i..].chars().next().unwrap().len_utf8();
                }
            } else if c == '"' {
                return i + 1;
            } else {
                i += c.len_utf8();
            }
        }
        src.len()
    }
}

/// Skip a Kotlin char literal starting at `start` (which must point at `'`).
fn skip_char_at(src: &str, start: usize) -> usize {
    let mut i = start + 1;
    while i < src.len() {
        let c = src[i..].chars().next().unwrap();
        if c == '\\' {
            i += 1;
            if i < src.len() {
                i += src[i..].chars().next().unwrap().len_utf8();
            }
        } else if c == '\'' {
            return i + 1;
        } else {
            i += c.len_utf8();
        }
    }
    src.len()
}

fn is_ident_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

struct Scanner<'a> {
    src: &'a str,
    pos: usize,
}

impl<'a> Scanner<'a> {
    fn new(src: &'a str) -> Self {
        Scanner { src, pos: 0 }
    }

    fn peek_char(&self) -> Option<char> {
        self.src[self.pos..].chars().next()
    }

    fn bump(&mut self) {
        if let Some(c) = self.peek_char() {
            self.pos += c.len_utf8();
        }
    }

    fn skip_ws(&mut self) {
        while let Some(c) = self.peek_char() {
            if c.is_whitespace() {
                self.bump();
            } else {
                break;
            }
        }
    }

    fn eat(&mut self, pat: &str) -> bool {
        if self.src[self.pos..].starts_with(pat) {
            self.pos += pat.len();
            true
        } else {
            false
        }
    }

    fn read_word(&mut self) -> &'a str {
        let start = self.pos;
        while let Some(c) = self.peek_char() {
            if is_ident_char(c) {
                self.bump();
            } else {
                break;
            }
        }
        &self.src[start..self.pos]
    }

    fn read_backtick(&mut self) -> String {
        if self.peek_char() != Some('`') {
            return String::new();
        }
        self.bump();
        let start = self.pos;
        while let Some(c) = self.peek_char() {
            if c == '`' {
                let out = self.src[start..self.pos].to_string();
                self.bump();
                return out;
            }
            self.bump();
        }
        self.src[start..self.pos].to_string()
    }

    /// Read a possibly qualified name, returning its last segment.
    fn read_qualified_name(&mut self) -> String {
        let mut last = String::new();
        loop {
            let part = if self.peek_char() == Some('`') {
                self.read_backtick()
            } else {
                self.read_word().to_string()
            };
            if part.is_empty() {
                break;
            }
            last = part;
            if !self.eat(".") {
                break;
            }
        }
        last
    }

    fn read_annotation(&mut self) -> RawAnnotation {
        self.skip_ws();
        let mut name = self.read_qualified_name();
        if self.peek_char() == Some(':') {
            // Use-site target, e.g. @get:Rule or @file:Suppress.
            self.bump();
            self.skip_ws();
            name = self.read_qualified_name();
        }
        self.skip_ws();
        let args = if self.peek_char() == Some('(') {
            self.balanced_parens().map(|s| s.to_string())
        } else {
            None
        };
        RawAnnotation { name, args }
    }

    fn balanced_parens(&mut self) -> Option<&'a str> {
        if self.peek_char() != Some('(') {
            return None;
        }
        let start = self.pos;
        let mut depth = 0usize;
        let mut i = self.pos;
        while i < self.src.len() {
            let c = self.src[i..].chars().next().unwrap();
            match c {
                '"' => {
                    i = skip_string_at(self.src, i);
                    continue;
                }
                '\'' => {
                    i = skip_char_at(self.src, i);
                    continue;
                }
                '(' => depth += 1,
                ')' => {
                    depth -= 1;
                    if depth == 0 {
                        let inner = &self.src[start + 1..i];
                        self.pos = i + 1;
                        return Some(inner);
                    }
                }
                _ => {}
            }
            i += c.len_utf8();
        }
        self.pos = self.src.len();
        None
    }

    fn skip_balanced(&mut self, open: char, close: char) {
        if self.peek_char() != Some(open) {
            return;
        }
        let mut depth = 0usize;
        while let Some(c) = self.peek_char() {
            self.bump();
            if c == open {
                depth += 1;
            } else if c == close {
                depth -= 1;
                if depth == 0 {
                    break;
                }
            }
        }
    }

    fn read_declaration_name(&mut self) -> String {
        self.skip_ws();
        if self.peek_char() == Some('`') {
            self.read_backtick()
        } else {
            self.read_word().to_string()
        }
    }

    fn read_fun_name(&mut self) -> String {
        self.skip_ws();
        if self.peek_char() == Some('<') {
            self.skip_balanced('<', '>');
        }
        let mut last = String::new();
        loop {
            self.skip_ws();
            let part = if self.peek_char() == Some('`') {
                self.read_backtick()
            } else {
                self.read_word().to_string()
            };
            if part.is_empty() {
                break;
            }
            last = part;
            self.skip_ws();
            if !self.eat(".") {
                break;
            }
        }
        last
    }
}

/// Split an annotation argument list on top-level commas.
fn split_top_level_args(text: &str) -> Vec<&str> {
    let mut parts = Vec::new();
    let mut start = 0;
    let mut depth = 0i32;
    let mut i = 0;
    while i < text.len() {
        let c = text[i..].chars().next().unwrap();
        match c {
            '"' => {
                i = skip_string_at(text, i);
                continue;
            }
            '\'' => {
                i = skip_char_at(text, i);
                continue;
            }
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => depth -= 1,
            ',' if depth == 0 => {
                parts.push(&text[start..i]);
                start = i + 1;
            }
            _ => {}
        }
        i += c.len_utf8();
    }
    if start < text.len() {
        parts.push(&text[start..]);
    }
    parts
}

/// Split `key = value` at the top-level `=`; `None` for positional arguments.
fn split_named_arg(arg: &str) -> Option<(&str, &str)> {
    let mut depth = 0i32;
    let mut i = 0;
    while i < arg.len() {
        let c = arg[i..].chars().next().unwrap();
        match c {
            '"' => {
                i = skip_string_at(arg, i);
                continue;
            }
            '\'' => {
                i = skip_char_at(arg, i);
                continue;
            }
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => depth -= 1,
            '=' if depth == 0 => {
                let next = arg[i + 1..].chars().next();
                let prev = arg[..i].chars().last();
                if next == Some('=')
                    || matches!(prev, Some('<') | Some('>') | Some('!') | Some('='))
                {
                    i += 1;
                    continue;
                }
                return Some((&arg[..i], &arg[i + 1..]));
            }
            _ => {}
        }
        i += c.len_utf8();
    }
    None
}

/// Decode a Kotlin string literal (escaped or raw); `None` if not a string.
fn parse_string_literal(value: &str) -> Option<String> {
    let v = value.trim();
    if let Some(rest) = v.strip_prefix("\"\"\"") {
        let end = rest.find("\"\"\"")?;
        return Some(rest[..end].to_string());
    }
    let rest = v.strip_prefix('"')?;
    let mut out = String::new();
    let mut chars = rest.chars();
    while let Some(c) = chars.next() {
        match c {
            '"' => return Some(out),
            '\\' => {
                let escape = chars.next()?;
                match escape {
                    'n' => out.push('\n'),
                    't' => out.push('\t'),
                    'r' => out.push('\r'),
                    'b' => out.push('\u{8}'),
                    '0' => out.push('\0'),
                    'u' => {
                        let mut hex = String::new();
                        for _ in 0..4 {
                            hex.push(chars.next()?);
                        }
                        if let Some(c) =
                            u32::from_str_radix(&hex, 16).ok().and_then(char::from_u32)
                        {
                            out.push(c);
                        }
                    }
                    other => out.push(other),
                }
            }
            c => out.push(c),
        }
    }
    None
}

/// Parse a non-negative Kotlin integer literal (decimal, hex or binary,
/// underscores and an `L`/`u` suffix allowed).
fn parse_u32_literal(value: &str) -> Option<u32> {
    let mut v = value.trim();
    if v.ends_with('L') || v.ends_with('l') || v.ends_with('u') || v.ends_with('U') {
        v = &v[..v.len() - 1];
    }
    let v = v.strip_prefix('+').unwrap_or(v);
    let cleaned: String = v.chars().filter(|c| *c != '_').collect();
    if let Some(hex) = cleaned.strip_prefix("0x").or_else(|| cleaned.strip_prefix("0X")) {
        u32::from_str_radix(hex, 16).ok()
    } else if let Some(bin) = cleaned.strip_prefix("0b").or_else(|| cleaned.strip_prefix("0B")) {
        u32::from_str_radix(bin, 2).ok()
    } else {
        cleaned.parse::<u32>().ok()
    }
}

fn parse_bool_literal(value: &str) -> Option<bool> {
    match value.trim() {
        "true" => Some(true),
        "false" => Some(false),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_source_produces_nothing() {
        assert!(parse_previews("").is_empty());
        assert!(parse_multipreview("").is_empty());
        assert!(group_by_group(&[]).is_empty());
    }

    #[test]
    fn single_line_preview() {
        let src = r#"
import androidx.compose.ui.tooling.preview.Preview

@Preview(showBackground = true)
@Composable
fun Greeting() {
    Text("Hello")
}
"#;
        let previews = parse_previews(src);
        assert_eq!(previews.len(), 1);
        assert_eq!(previews[0].function, "Greeting");
        assert!(previews[0].show_background);
        assert!(!previews[0].show_system_ui);
        assert_eq!(previews[0].name, None);
    }

    #[test]
    fn multi_line_annotation_with_named_args() {
        let src = r#"
@Preview(
    name = "Dark theme",
    group = "themes",
    widthDp = 320,
    heightDp = 480,
    locale = "fr-rCA",
    uiMode = 0x20,
    nightMode = 1,
    device = "id:pixel_4",
    showBackground = true,
    showSystemUi = true,
)
@Composable
fun Dark() {}
"#;
        let previews = parse_previews(src);
        assert_eq!(previews.len(), 1);
        let p = &previews[0];
        assert_eq!(p.function, "Dark");
        assert_eq!(p.name.as_deref(), Some("Dark theme"));
        assert_eq!(p.group.as_deref(), Some("themes"));
        assert_eq!(p.width_dp, Some(320));
        assert_eq!(p.height_dp, Some(480));
        assert_eq!(p.locale.as_deref(), Some("fr-rCA"));
        assert_eq!(p.ui_mode, Some(32));
        assert_eq!(p.night_mode, Some(1));
        assert_eq!(p.device.as_deref(), Some("id:pixel_4"));
        assert!(p.show_background);
        assert!(p.show_system_ui);
    }

    #[test]
    fn no_argument_preview() {
        let src = "@Preview\n@Composable\nfun Bare() {}\n";
        let previews = parse_previews(src);
        assert_eq!(previews.len(), 1);
        assert_eq!(previews[0].function, "Bare");
        assert_eq!(previews[0].name, None);
        assert!(!previews[0].show_background);

        // Parenthesised but empty argument list is equally fine.
        let src = "@Preview()\n@Composable\nfun Empty() {}\n";
        assert_eq!(parse_previews(src).len(), 1);
    }

    #[test]
    fn function_without_preview_is_skipped() {
        let src = "@Composable\nfun Plain() {}\n";
        assert!(parse_previews(src).is_empty());
    }

    #[test]
    fn preview_without_composable_is_skipped() {
        let src = "@Preview\nfun NotComposable() {}\n";
        assert!(parse_previews(src).is_empty());
    }

    #[test]
    fn comments_are_ignored() {
        let src = r#"
// @Preview(name = "line comment")
/* @Preview(name = "block comment") */
@Preview(name = "real") // trailing
/* a /* nested */ comment */
@Composable
fun Commented() {}
"#;
        let previews = parse_previews(src);
        assert_eq!(previews.len(), 1);
        assert_eq!(previews[0].name.as_deref(), Some("real"));
    }

    #[test]
    fn multiple_previews_and_functions_keep_order() {
        let src = r#"
@Preview(name = "light")
@Preview(name = "dark", uiMode = 32)
@Composable
fun Both() {}

@Composable
fun Other() {}

@Preview(name = "last")
@Composable
fun Last() {}
"#;
        let previews = parse_previews(src);
        let names: Vec<_> = previews
            .iter()
            .map(|p| (p.function.as_str(), p.name.as_deref()))
            .collect();
        assert_eq!(
            names,
            vec![
                ("Both", Some("light")),
                ("Both", Some("dark")),
                ("Last", Some("last")),
            ]
        );
    }

    #[test]
    fn multipreview_template_expands() {
        let src = r#"
@Preview(name = "Light", showBackground = true)
@Preview(name = "Dark", uiMode = 32)
@Target(AnnotationTarget.FUNCTION)
@Retention(AnnotationRetention.SOURCE)
annotation class ThemePreviews

@ThemePreviews
@Composable
fun Themed() {}
"#;
        let templates = parse_multipreview(src);
        assert_eq!(templates.len(), 1);
        assert_eq!(templates[0].0, "ThemePreviews");
        assert_eq!(templates[0].1.len(), 2);
        assert_eq!(templates[0].1[1].ui_mode, Some(32));

        let previews = parse_previews(src);
        assert_eq!(previews.len(), 2);
        assert!(previews.iter().all(|p| p.function == "Themed"));
        assert_eq!(previews[0].name.as_deref(), Some("Light"));
        assert_eq!(previews[1].name.as_deref(), Some("Dark"));
    }

    #[test]
    fn group_by_group_puts_default_first_then_sorted() {
        let previews = vec![
            Preview {
                function: "a".into(),
                group: Some("b".into()),
                ..Preview::default()
            },
            Preview {
                function: "b".into(),
                group: None,
                ..Preview::default()
            },
            Preview {
                function: "c".into(),
                group: Some("a".into()),
                ..Preview::default()
            },
            Preview {
                function: "d".into(),
                group: Some("b".into()),
                ..Preview::default()
            },
        ];
        let groups = group_by_group(&previews);
        let keys: Vec<_> = groups.iter().map(|(k, _)| k.as_str()).collect();
        assert_eq!(keys, vec!["", "a", "b"]);
        assert_eq!(groups[2].1.len(), 2);
    }

    #[test]
    fn qualified_annotation_names_and_escapes() {
        let src = r#"
@androidx.compose.ui.tooling.preview.Preview(name = "quote: \"hi\"\n")
@androidx.compose.runtime.Composable
fun Qualified() {}
"#;
        let previews = parse_previews(src);
        assert_eq!(previews.len(), 1);
        assert_eq!(previews[0].name.as_deref(), Some("quote: \"hi\"\n"));
    }

    #[test]
    fn non_literal_arguments_are_tolerated() {
        let src = "@Preview(uiMode = UI_MODE_NIGHT_YES, name = SOME_CONSTANT, showBackground = true)\n@Composable\nfun Expr() {}\n";
        let previews = parse_previews(src);
        assert_eq!(previews.len(), 1);
        assert_eq!(previews[0].ui_mode, None);
        assert_eq!(previews[0].name, None);
        assert!(previews[0].show_background);
    }
}
