use crate::{lang::LangOps, languages::LanguageConfig, types::*};
use regex::Regex;
use std::ops::Range as Span;
use std::sync::LazyLock;

static WORD: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[\w-]+").unwrap());
pub struct RegexEngine {
    config: LanguageConfig,
    rules: Vec<(Regex, u64)>,
    lexer: Regex,
}

impl RegexEngine {
    pub fn new(config: LanguageConfig) -> Self {
        let rules = config
            .symbols
            .iter()
            .map(|rule| {
                let prefix = if rule.line_anchored { "(?m)" } else { "" };
                (
                    Regex::new(&format!("{prefix}{}", rule.pattern)).unwrap(),
                    rule.kind,
                )
            })
            .collect();
        let comments = match config.id {
            "json" | "csv" | "tsv" => r"\x00",
            "html" => {
                r"(?is)<!--.*?(?:-->|\z)|<(?:script|style)\b[^>]*>.*?(?:</(?:script|style)>|\z)"
            }
            "xml" => r"(?s)<!--.*?(?:-->|\z)|<!\[CDATA\[.*?(?:\]\]>|\z)",
            "markdown" => r"<!--(?s:.*?)(?:-->|\z)",
            "ini" | "editorconfig" => r"(?m)^[ \t]*[#;].*",
            "properties" => r"(?m)^[ \t]*[#!].*",
            "mermaid" => r"%%[^\n]*",
            "lua" => r"--\[\[(?s:.*?)(?:\]\]|\z)|--[^\n]*",
            "sql" => r"--[^\n]*|/\*(?s:.*?)(?:\*/|\z)",
            "hcl" | "dot" => r"#[^\n]*|//[^\n]*|/\*(?s:.*?)(?:\*/|\z)",
            _ => match config.comment {
                CommentStyle::Hash => r"#[^\n]*",
                CommentStyle::Dash => r"--[^\n]*",
                CommentStyle::Slash => r"//[^\n]*|/\*(?s:.*?)(?:\*/|\z)",
            },
        };
        let strings = match config.id {
            "markdown" | "properties" | "ini" | "editorconfig" => r"\x00",
            "json" => r#""(?:\\.|[^"\\])*""#,
            _ => r#""(?:\\.|[^"\\])*"|'(?:\\.|[^'\\])*'"#,
        };
        let lexer = Regex::new(&format!("({comments})|({strings})")).unwrap();
        Self {
            config,
            rules,
            lexer,
        }
    }

    fn scan(&self, text: &str) -> (String, Vec<(Span<usize>, TokenKind)>) {
        let mut mask = text.as_bytes().to_vec();
        let mut spans = Vec::new();
        for cap in self.lexer.captures_iter(text) {
            let span = cap.get(0).unwrap().range();
            let kind = if cap.get(1).is_some() {
                TokenKind::Comment
            } else {
                TokenKind::String
            };
            for b in &mut mask[span.clone()] {
                if *b != b'\n' {
                    *b = b' '
                }
            }
            spans.push((span, kind));
        }

        if self.config.id == "markdown" {
            let mut active = None;
            let mut start = 0;
            for line in text.split_inclusive('\n') {
                if crate::format::fence(line, &mut active) {
                    for b in &mut mask[start..start + line.len()] {
                        if *b != b'\n' {
                            *b = b' '
                        }
                    }
                }
                start += line.len();
            }
        }
        (String::from_utf8(mask).unwrap(), spans)
    }

    fn declarations(&self, text: &str) -> Vec<(Span<usize>, u64)> {
        if self.config.id == "yaml" {
            if let Some(symbols) = crate::lang::yaml::declarations(text) {
                return symbols;
            }
        }
        let (mask, spans) = self.scan(text);
        if self.config.id == "json" {
            return spans
                .into_iter()
                .filter(|(r, k)| {
                    *k == TokenKind::String && text[r.end..].trim_start().starts_with(':')
                })
                .map(|(r, _)| (r.start + 1..r.end - 1, 20))
                .collect();
        }

        if matches!(self.config.id, "csv" | "tsv") {
            return crate::lang::csv::columns(
                text,
                if self.config.id == "csv" { b',' } else { b'\t' },
            );
        }
        let mut out = Vec::new();
        if self.config.id == "yaml" {
            static ANCHOR: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"&([\w-]+)").unwrap());
            for c in ANCHOR.captures_iter(&mask) {
                out.push((c.get(1).unwrap().range(), 13));
            }
        }

        for (rule, kind) in &self.rules {
            let input = match self.config.id {
                "toml" | "yaml" | "html" | "dot" | "starlark" | "hcl" | "cmake" => text,
                _ => &mask,
            };
            for caps in rule.captures_iter(input) {
                if let Some(name) = caps.iter().skip(1).flatten().next() {
                    let mut span = name.range();
                    if matches!(self.config.id, "yaml" | "toml")
                        && name.as_str().starts_with(['"', '\''])
                        && span.len() >= 2
                        && name.as_str().ends_with(['"', '\''])
                    {
                        span.start += 1;
                        span.end -= 1;
                    }

                    if text.get(span.clone()).is_some()
                        && !mask[caps.get(0).unwrap().range()].trim().is_empty()
                    {
                        let matched = caps.get(0).unwrap().as_str().trim();
                        let kind = match self.config.id {
                            "ini" | "editorconfig" if !matched.starts_with('[') => 20,
                            "makefile"
                                if text[span.end..]
                                    .lines()
                                    .next()
                                    .unwrap_or_default()
                                    .trim_start()
                                    .starts_with(['=', '+', '?'])
                                    || text[span.end..].trim_start().starts_with(":=") =>
                            {
                                13
                            }
                            "graphql"
                                if matched.starts_with("query ")
                                    || matched.starts_with("mutation ")
                                    || matched.starts_with("subscription ") =>
                            {
                                12
                            }
                            "protobuf" if matched.starts_with("message ") => 23,
                            "protobuf" if matched.starts_with("enum ") => 10,
                            "protobuf" if matched.starts_with("rpc ") => 6,
                            "protobuf" if matched.starts_with("service ") => 11,
                            "glsl" | "wgsl" if matched.starts_with("struct ") => 23,
                            "glsl" if matched.ends_with('(') => 12,
                            "wgsl" if !matched.starts_with("fn ") => 13,
                            "cmake" if matched.to_ascii_lowercase().starts_with("project") => 2,
                            _ => *kind,
                        };
                        out.push((span, kind))
                    }
                }
            }
        }
        out.sort_by_key(|v| v.0.start);
        out
    }

    fn lookup(&self, text: &str, offset: usize) -> Option<(String, Vec<Span<usize>>)> {
        let byte = char_to_byte_offset(text, offset);
        let (mask, _) = self.scan(text);
        let mut declarations = self.declarations(text);
        if self.config.id == "dot" {
            static EDGE: LazyLock<Regex> = LazyLock::new(|| {
                Regex::new(r#""([^"]+)"\s*(?:->|--)|(?:->|--)\s*"([^"]+)""#).unwrap()
            });
            for caps in EDGE.captures_iter(text) {
                if !mask[caps.get(0).unwrap().range()].trim().is_empty() {
                    if let Some(label) = caps.get(1).or_else(|| caps.get(2)) {
                        declarations.push((label.range(), 13))
                    }
                }
            }
        }
        let hit = |r: &Span<usize>| r.start <= byte && byte <= r.end;
        let name = declarations
            .iter()
            .find(|(r, _)| hit(r))
            .map(|(r, _)| &text[r.clone()])
            .or_else(|| {
                WORD.find_iter(&mask)
                    .find(|m| hit(&m.range()))
                    .map(|m| m.as_str())
            })?;
        let mut ranges: Vec<_> = declarations
            .into_iter()
            .filter(|(r, _)| &text[r.clone()] == name)
            .map(|v| v.0)
            .collect();
        if ranges.is_empty()
            && !self
                .config
                .keywords
                .iter()
                .any(|k| k.eq_ignore_ascii_case(name))
        {
            return None;
        }
        ranges.extend(
            WORD.find_iter(&mask)
                .filter(|m| m.as_str() == name)
                .map(|m| m.range()),
        );
        ranges.sort_by_key(|r| r.start);
        ranges.dedup();
        Some((name.into(), ranges))
    }
}

impl LangOps for RegexEngine {
    fn tokenize(&self, text: &str) -> Vec<Token> {
        let (mask, mut spans) = self.scan(text);
        for word in WORD.find_iter(&mask) {
            let kind = if self.config.keywords.contains(&word.as_str()) {
                TokenKind::Keyword
            } else if word.as_str().parse::<f64>().is_ok() {
                TokenKind::Number
            } else {
                TokenKind::Variable
            };
            spans.push((word.range(), kind))
        }
        let mut positions = Positions::new(text);
        spans.sort_by_key(|v| v.0.start);
        spans
            .into_iter()
            .map(|(r, kind)| Token {
                range: positions.range(r),
                kind,
            })
            .collect()
    }
    fn symbols(&self, text: &str) -> Vec<Symbol> {
        let mut positions = Positions::new(text);
        self.declarations(text)
            .into_iter()
            .map(|(span, kind)| Symbol {
                name: text[span.clone()].into(),
                kind,
                range: positions.range(span),
                children: vec![],
            })
            .collect()
    }
    fn completions(&self, text: &str, offset: usize) -> Vec<CompletionItem> {
        let prefix = text[..char_to_byte_offset(text, offset)]
            .rsplit(|c: char| !c.is_alphanumeric() && c != '_')
            .next()
            .unwrap()
            .to_lowercase();
        let mut names = std::collections::BTreeSet::new();
        names.extend(self.config.keywords.iter().map(|s| s.to_string()));
        names.extend(self.symbols(text).into_iter().map(|s| s.name));
        names
            .into_iter()
            .filter(|s| s.to_lowercase().starts_with(&prefix))
            .map(|label| CompletionItem {
                insert_text: label.clone(),
                label,
                detail: Some(self.config.id.into()),
                range: None,
            })
            .collect()
    }
    fn hover(&self, text: &str, offset: usize) -> Option<String> {
        let (name, _) = self.lookup(text, offset)?;
        let id = self.config.id;
        Some(match self.definition(text, offset) {
            Some(r) => {
                let line = text
                    .lines()
                    .nth(r.start.line)
                    .unwrap_or_default()
                    .trim()
                    .chars()
                    .take(120)
                    .collect::<String>();
                format!("{id} {name} — line {} · {line}", r.start.line + 1)
            }
            None => format!("{id} keyword {name}"),
        })
    }
    fn diagnostics(&self, text: &str) -> Vec<Diagnostic> {
        let result = match self.config.id {
            "json" => serde_json::from_str::<serde_json::Value>(text)
                .map(|_| ())
                .map_err(|e| e.to_string()),
            "toml" => toml::from_str::<toml::Value>(text)
                .map(|_| ())
                .map_err(|e| e.to_string()),
            "xml" => roxmltree::Document::parse(text)
                .map(|_| ())
                .map_err(|e| e.to_string()),
            "yaml" => crate::lang::yaml::parse(text).map(|_| ()),
            "csv" | "tsv" => self.formatting(text).map(|_| ()),

            "ini" | "editorconfig"
                if text
                    .lines()
                    .any(|l| l.trim_start().starts_with('[') && !l.contains(']')) =>
            {
                Err("Unclosed section".into())
            }
            "properties"
                if text
                    .trim_end_matches(['\r', '\n'])
                    .chars()
                    .rev()
                    .take_while(|c| *c == '\\')
                    .count()
                    % 2
                    == 1 =>
            {
                Err("Incomplete continuation".into())
            }

            "bash"
                if text.lines().any(|line| line.trim() == "function")
                    || text.trim_end().ends_with("() {") =>
            {
                Err("Expected function name".into())
            }
            "makefile"
                if text.lines().any(|line| {
                    line.trim() == "include" || line.starts_with("ifeq (") && !line.contains(')')
                }) =>
            {
                Err("Expected include path".into())
            }
            "dockerfile"
                if text.lines().any(|l| {
                    matches!(
                        l.trim().to_ascii_uppercase().as_str(),
                        "ARG" | "ENV" | "FROM" | "RUN" | "COPY"
                    )
                }) =>
            {
                Err("Missing instruction arguments".into())
            }
            "markdown" => {
                let mut active = None;
                for line in text.lines() {
                    crate::format::fence(line, &mut active);
                }
                if active.is_some() {
                    Err("Unclosed code fence".into())
                } else {
                    Ok(())
                }
            }
            "html" if self.scan(text).0.rsplit('>').next().unwrap().contains('<') => {
                Err("Unfinished tag".into())
            }
            "mermaid" if text.trim_end().ends_with("-->") => Err("Expected destination".into()),
            "css" | "dot" | "sql" | "graphql" | "lua" | "hcl" | "protobuf" | "cmake"
            | "starlark" | "glsl" | "wgsl" => balanced(&self.scan(text).0),
            _ => Ok(()),
        };
        result
            .err()
            .into_iter()
            .map(|message| Diagnostic {
                message,
                range: byte_range_to_range(text, 0..text.len()),
                severity: SEVERITY_ERROR,
                source: Some(self.config.id.into()),
            })
            .collect()
    }
    fn definition(&self, text: &str, offset: usize) -> Option<Range> {
        let (name, _) = self.lookup(text, offset)?;
        self.symbols(text)
            .into_iter()
            .find(|s| s.name == name)
            .map(|s| s.range)
    }
    fn references(&self, text: &str, offset: usize) -> Vec<Range> {
        let mut positions = Positions::new(text);
        self.lookup(text, offset)
            .map(|(_, ranges)| ranges.into_iter().map(|r| positions.range(r)).collect())
            .unwrap_or_default()
    }
    fn formatting(&self, text: &str) -> Result<String, String> {
        crate::format::format(self.config.id, text)
    }
}

fn balanced(mask: &str) -> Result<(), String> {
    let mut stack = Vec::new();
    for c in mask.chars() {
        match c {
            '(' => stack.push(')'),
            '{' => stack.push('}'),
            '[' => stack.push(']'),
            ')' | '}' | ']' if stack.pop() != Some(c) => return Err(format!("Unexpected {c}")),
            _ => {}
        }
    }
    match stack.pop() {
        Some(c) => Err(format!("Expected {c}")),
        None => Ok(()),
    }
}
