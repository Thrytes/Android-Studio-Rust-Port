//! C/C++ error-tolerant parser.
//!
//! One pass over the token stream, fully total: every malformed input still
//! yields a `CppFile` with a symbol list and diagnostics. The parser models the
//! declarations an IDE needs for navigation: namespaces, classes/structs/
//! unions, enums, typedefs/using aliases, functions, `#include` imports and
//! `#define` constants. Everything else is skipped with a brace-depth walk.

use super::lexer::{lex, Token, TokenKind};
use super::super::diag::Diagnostic;
use super::super::source::Span;
use super::super::{Symbol, SymbolKind};

/// A parsed C++ file.
#[derive(Debug, Default)]
pub struct CppFile {
    pub symbols: Vec<Symbol>,
    pub diagnostics: Vec<Diagnostic>,
}

/// A parser over a token vector.
struct Parser<'a> {
    text: &'a str,
    tokens: Vec<Token>,
    pos: usize,
    diagnostics: Vec<Diagnostic>,
    symbols: Vec<Symbol>,
}

impl<'a> Parser<'a> {
    fn new(text: &'a str) -> Self {
        Self {
            text,
            tokens: lex(text),
            pos: 0,
            diagnostics: Vec::new(),
            symbols: Vec::new(),
        }
    }

    fn peek(&self) -> Option<&Token> {
        self.tokens.get(self.pos)
    }

    fn next(&mut self) -> Option<Token> {
        let t = self.tokens.get(self.pos).copied();
        if t.is_some() {
            self.pos += 1;
        }
        t
    }

    fn peek_str(&self) -> Option<&'a str> {
        let token = self.peek()?;
        let start = token.span.start.min(self.text.len());
        let end = token.span.end.min(self.text.len()).max(start);
        Some(&self.text[start..end])
    }

    fn text_of(&self, span: &Span) -> &'a str {
        let start = span.start.min(self.text.len());
        let end = span.end.min(self.text.len()).max(start);
        &self.text[start..end]
    }

    fn is_keyword(&self, word: &str) -> bool {
        self.peek()
            .map(|t| t.kind == TokenKind::Keyword)
            .unwrap_or(false)
            && self.peek_str().map(|s| s == word).unwrap_or(false)
    }

    fn is_any_keyword(&self, words: &[&str]) -> Option<usize> {
        if self.peek().map(|t| t.kind) != Some(TokenKind::Keyword) {
            return None;
        }
        let word = self.peek_str()?;
        words.iter().position(|w| *w == word)
    }

    fn eat_identifier(&mut self) -> Option<(String, Span)> {
        if self.peek().map(|t| t.kind) != Some(TokenKind::Identifier) {
            return None;
        }
        let token = self.peek().unwrap();
        let name = self.text_of(&token.span).to_string();
        let span = token.span;
        self.pos += 1;
        Some((name, span))
    }

    /// Skip a balanced block starting at `self.pos` (`{` ... `}`). Returns the
    /// position after the closing brace, or false if unbalanced.
    fn skip_balanced(&mut self) -> bool {
        if self.peek_str() != Some("{") {
            return false;
        }
        let mut depth = 0usize;
        loop {
            let Some(token) = self.peek() else { return false };
            let text = self.peek_str().unwrap_or("").to_string();
            if text == "{" {
                depth += 1;
                self.pos += 1;
                continue;
            }
            if text == "}" {
                depth -= 1;
                self.pos += 1;
                if depth == 0 {
                    return true;
                }
                continue;
            }
            if token.kind == TokenKind::Eof {
                return false;
            }
            self.pos += 1;
        }
    }

    /// Skip a balanced parenthesis group starting at `self.pos`.
    fn skip_parens(&mut self) -> bool {
        if self.peek_str() != Some("(") {
            return false;
        }
        let mut depth = 0usize;
        loop {
            let Some(token) = self.peek() else { return false };
            let text = self.peek_str().unwrap_or("").to_string();
            if text == "(" {
                depth += 1;
                self.pos += 1;
                continue;
            }
            if text == ")" {
                depth -= 1;
                self.pos += 1;
                if depth == 0 {
                    return true;
                }
                continue;
            }
            if token.kind == TokenKind::Eof {
                return false;
            }
            self.pos += 1;
        }
    }

    /// Skip a template parameter list starting at the first `<` after
    /// `template`.
    fn skip_template_params(&mut self) {
        let mut depth = 0usize;
        let mut seen_open = false;
        loop {
            let Some(token) = self.peek() else { return };
            let text = self.peek_str().unwrap_or("").to_string();
            if text == "<" {
                depth += 1;
                seen_open = true;
                self.pos += 1;
                continue;
            }
            if text == ">" {
                depth -= 1;
                self.pos += 1;
                if seen_open && depth == 0 {
                    return;
                }
                continue;
            }
            if token.kind == TokenKind::Eof {
                return;
            }
            self.pos += 1;
            if depth == 0 && seen_open == false {
                // No `<` after template: give up instead of consuming the file.
                self.pos -= 1;
                return;
            }
        }
    }

    /// Read a qualified name: `a::b::c` -> ("a::b::c", span).
    fn qualified_name(&mut self) -> Option<(String, Span)> {
        let (first, first_span) = self.eat_identifier()?;
        let mut name = first.clone();
        let mut span = first_span;
        loop {
            if self.peek_str() != Some("::") {
                break;
            }
            self.pos += 1;
            let Some((part, part_span)) = self.eat_identifier() else {
                break;
            };
            name.push_str("::");
            name.push_str(&part);
            span = Span::new(span.start, part_span.end);
        }
        Some((name, span))
    }

    /// Skip the rest of a declaration: to the next `;`, `}`, or EOF.
    fn skip_statement(&mut self) {
        loop {
            let Some(token) = self.peek() else { return };
            let text = self.peek_str().unwrap_or("").to_string();
            match token.kind {
                TokenKind::Eof => return,
                TokenKind::Punctuation if text == ";" => {
                    self.pos += 1;
                    return;
                }
                TokenKind::Punctuation if text == "}" => return,
                _ => {
                    self.pos += 1;
                }
            }
        }
    }

    /// Find an identifier immediately followed by `(` within the next 60
    /// tokens; on success record a Function symbol and skip the parameter
    /// list and body.
    fn parse_function_decl(&mut self, scope: Option<&str>) -> bool {
        let start = self.pos;
        let scan_limit = (self.pos + 60).min(self.tokens.len());
        let mut i = self.pos;
        while i < scan_limit {
            let Some(token) = self.tokens.get(i) else { break };
            // The scan stops at the caller's block boundary or any statement
            // separator: it must never consume tokens belonging to the next
            // declaration (or worse, the caller's closing brace).
            let current_text = self.text_of(&token.span);
            if current_text == "}" || current_text == ";" || current_text == "{" {
                break;
            }
            if token.kind != TokenKind::Identifier {
                i += 1;
                continue;
            }
            let next = self.tokens.get(i + 1);
            let next_text = next.and_then(|t| {
                let s = t.span.start.min(self.text.len());
                let e = t.span.end.min(self.text.len()).max(s);
                Some(&self.text[s..e])
            });
            if next_text != Some("(") {
                i += 1;
                continue;
            }

            // Function found.
            let name = self.text_of(&token.span).to_string();
            let name_span = token.span;

            // Compute the span of the whole declaration: from `start` to the
            // close of the parameter list.
            let mut depth = 0usize;
            let mut j = i + 1; // position of `(`
            let mut close_end = None;
            loop {
                let Some(tok) = self.tokens.get(j) else { break };
                let t = self.text_of(&tok.span).to_string();
                if t == "(" {
                    depth += 1;
                } else if t == ")" {
                    depth -= 1;
                    if depth == 0 {
                        close_end = Some(tok.span.end);
                        break;
                    }
                }
                j += 1;
            }
            let end = close_end.unwrap_or_else(|| {
                self.tokens.last().map(|t| t.span.end).unwrap_or(self.text.len())
            });
            let span_start = self.tokens.get(start).map(|t| t.span.start).unwrap_or(self.text.len());
            let span = Span::new(span_start.min(self.text.len()), end.min(self.text.len()));

            // A constructor is a function named after the enclosing class.
            let (sym_name, sym_kind) = match scope {
                Some(scope) if scope == name.as_str() => ("<init>".to_string(), SymbolKind::Constructor),
                _ => (name, SymbolKind::Function),
            };
            self.symbols.push(Symbol {
                name: sym_name,
                kind: sym_kind,
                span,
                name_span,
                scope: scope.map(|s| s.to_string()),
            });

            self.pos = i + 1;
            self.skip_parens();

            // Skip an optional const / noexcept / attributes tail.
            for _ in 0..3 {
                if self.peek_str() == Some("const")
                    || self.peek_str() == Some("noexcept")
                    || self.peek_str() == Some("override")
                    || self.peek_str() == Some("volatile")
                {
                    self.pos += 1;
                } else {
                    break;
                }
            }

            // After the parameter list: either a body `{` or a `;`.
            if self.peek_str() == Some("{") {
                self.skip_balanced();
            } else {
                self.skip_statement();
            }
            return true;
        }
        false
    }

    /// The full statement-body loop. Stops at `}` (left in the stream for the
    /// caller) or Eof.
    fn parse_body(&mut self, scope: Option<&str>) {
        loop {
            let Some(token) = self.peek().copied() else { return };
            let text = self.peek_str().unwrap_or("").to_string();
            let kind = token.kind;

            // Preprocessor directives.
            if kind == TokenKind::Preprocessor {
                self.handle_directive(scope);
                continue;
            }

            // End of the caller's block.
            if kind == TokenKind::Punctuation && text == "}" {
                return;
            }

            // EOF.
            if kind == TokenKind::Eof {
                return;
            }

            // Stray `{` — diagnostic, then skip to the matching close.
            if kind == TokenKind::Punctuation && text == "{" {
                self.diagnostics.push(Diagnostic::error(
                    Span::new(token.span.start, token.span.end),
                    "unexpected '{'",
                    "cpp.unexpected_brace",
                ));
                self.skip_balanced();
                continue;
            }

            // namespace
            if self.is_keyword("namespace") {
                self.next();
                if self.peek_str() == Some("inline") {
                    self.next();
                }
                let Some((name, name_span)) = self.qualified_name() else {
                    self.diagnostics.push(Diagnostic::error(
                        Span::new(token.span.start, token.span.end),
                        "namespace without a name",
                        "cpp.namespace_missing_name",
                    ));
                    self.skip_statement();
                    continue;
                };
                let span;
                if self.peek_str() == Some("{") {
                    let open = self.next().unwrap(); // `{`
                    let open_span = open.span;
    self.parse_body(Some(&name));
                    let span_end;
                    if self.peek_str() == Some("}") {
                        let close = self.next().unwrap();
                        span_end = close.span.end;
                    } else {
                        self.diagnostics.push(Diagnostic::error(
                            Span::new(open_span.start, open_span.end),
                            "namespace without closing brace",
                            "cpp.missing_brace",
                        ));
                        span_end = self.tokens.last().map(|t| t.span.end).unwrap_or(open_span.end);
                    }
                    span = Span::new(open_span.start, span_end.min(self.text.len()));
                } else {
                    // Namespace alias: `namespace foo = bar::baz;`
                    self.skip_statement();
                    span = Span::new(name_span.start, name_span.end);
                }
                self.symbols.push(Symbol {
                    name: name.clone(),
                    kind: SymbolKind::Namespace,
                    span,
                    name_span,
                    scope: scope.map(|s| s.to_string()),
                });
                continue;
            }

            // class / struct / union
            if self.is_any_keyword(&["class", "struct", "union"]).is_some() {
                self.parse_class_like(scope);
                continue;
            }

            // enum
            if self.is_keyword("enum") {
                self.next();
                // `enum class` is the scoped-enum spelling.
                if self.is_keyword("class") {
                    self.next();
                }
                let mut name = String::new();
                let mut name_span = Span::new(token.span.start, token.span.end);
                if let Some((n, s)) = self.eat_identifier() {
                    name = n;
                    name_span = s;
                } else {
                    self.diagnostics.push(Diagnostic::error(
                        Span::new(token.span.start, token.span.end),
                        "enum without a name",
                        "cpp.enum_missing_name",
                    ));
                }
                if self.peek_str() == Some("{") {
                    self.skip_balanced();
                } else {
                    self.skip_statement();
                }
                if !name.is_empty() {
                    self.symbols.push(Symbol {
                        name: name.clone(),
                        kind: SymbolKind::Enum,
                        span: Span::new(token.span.start, name_span.end),
                        name_span,
                        scope: scope.map(|s| s.to_string()),
                    });
                }
                continue;
            }

            // template
            if self.is_keyword("template") {
                self.next();
                self.skip_template_params();
                continue;
            }

            // extern "C"
            if self.is_keyword("extern") {
                self.next();
                if self.peek().map(|t| t.kind) == Some(TokenKind::String) {
                    self.next();
                }
                continue;
            }

            // using / typedef aliases
            if self.is_keyword("using") || self.is_keyword("typedef") {
                self.parse_alias(scope);
                continue;
            }

            // static_assert: skip to `;`.
            if self.is_keyword("static_assert") {
                self.skip_statement();
                continue;
            }

            // function declaration attempt
            if self.parse_function_decl(scope) {
                continue;
            }

            // Anything else: skip to next `;` or `}`.
            self.skip_statement();
        }
    }

    /// Parse a class-like declaration (`class`, `struct`, `union`).
    fn parse_class_like(&mut self, scope: Option<&str>) {
        let kind_token = *self.peek().unwrap();
        let keyword = self.peek_str().unwrap_or("").to_string();
        self.next(); // class/struct/union

        // Skip optional specifiers.
        while let Some(_kw) = self.is_any_keyword(&["final", "explicit", "abstract", "sealed"]) {
            self.next();
        }

        // Name (possibly with template args: `class Foo<int>`).
        let (name, name_span) = match self.eat_identifier() {
            Some((n, s)) => (n, s),
            None => {
                self.diagnostics.push(Diagnostic::error(
                    Span::new(kind_token.span.start, kind_token.span.end),
                    format!("{} without a name", keyword),
                    "cpp.class_missing_name",
                ));
                self.skip_statement();
                return;
            }
        };

        // Template arguments: `<...>`.
        if self.peek_str() == Some("<") {
            self.skip_template_params();
        }

        // Base specifiers: skip `: ...` up to `{` or `;`.
        let mut saw_brace = false;
        loop {
            let Some(tok) = self.peek() else { break };
            let text = self.peek_str().unwrap_or("").to_string();
            if text == "{" {
                saw_brace = true;
                break;
            }
            if text == ";" || tok.kind == TokenKind::Eof {
                break;
            }
            self.pos += 1;
        }

        let span_end;
        if saw_brace {
            let open = self.next().unwrap(); // `{`
            let open_span = open.span;
            self.parse_body(Some(&name));
            if self.peek_str() == Some("}") {
                let close = self.next().unwrap();
                span_end = close.span.end;
            } else {
                self.diagnostics.push(Diagnostic::error(
                    Span::new(open_span.start, open_span.end),
                    format!("{} without closing brace", keyword),
                    "cpp.missing_brace",
                ));
                span_end = self.tokens.last().map(|t| t.span.end).unwrap_or(open_span.end);
            }
        } else {
            // Forward declaration: no body.
            span_end = self.peek().map(|t| t.span.end).unwrap_or(name_span.end);
        }

        self.symbols.push(Symbol {
            name: name.clone(),
            kind: SymbolKind::Class,
            span: Span::new(kind_token.span.start, span_end.min(self.text.len())),
            name_span,
            scope: scope.map(|s| s.to_string()),
        });
    }

    /// Parse `using` / `typedef` aliases.
    fn parse_alias(&mut self, scope: Option<&str>) {
        let start = self.peek().unwrap().span;
        self.next(); // using or typedef

        // Namespace-using: `using namespace std;` — skip.
        if self.is_keyword("namespace") {
            let _ = self.qualified_name();
            self.skip_statement();
            return;
        }

        let mut last_ident: Option<(String, Span)> = None;
        loop {
            let Some(tok) = self.peek().copied() else { return };
            let text = self.peek_str().unwrap_or("").to_string();
            let kind = tok.kind;
            if kind == TokenKind::Eof {
                return;
            }
            if text == ";" {
                self.next();
                break;
            }
            if text == "=" {
                self.next();
                break;
            }
            if kind == TokenKind::Identifier {
                last_ident = Some((self.text_of(&tok.span).to_string(), tok.span));
            }
            self.pos += 1;
        }
        if let Some((name, name_span)) = last_ident {
            self.symbols.push(Symbol {
                name: name.clone(),
                kind: SymbolKind::TypeAlias,
                span: Span::new(start.start, name_span.end),
                name_span,
                scope: scope.map(|s| s.to_string()),
            });
        }
        // Skip any remaining body (`;` remains for the caller).
        self.skip_statement();
    }

    /// Handle a `#include` / `#define` preprocessor directive.
    fn handle_directive(&mut self, scope: Option<&str>) {
        let directive_span = self.peek().unwrap().span;
        let directive_text = self.text_of(&directive_span).to_string();
        self.next();
        let text = directive_text.trim_start().trim_start_matches('#').trim().to_string();
        let mut words = text.split_whitespace();
        let Some(first) = words.next() else { return };
        if first == "include" {
            let rest = text[first.len()..].trim().to_string();
            let path = if let Some(rest) = rest.strip_prefix('<') {
                rest.trim_end_matches('>').trim().to_string()
            } else if let Some(rest) = rest.strip_prefix('"') {
                rest.trim_end_matches('"').trim().to_string()
            } else {
                rest.split(|c: char| c.is_whitespace() || c == '\n').next().unwrap_or("").to_string()
            };
            if !path.is_empty() {
                self.symbols.push(Symbol {
                    name: path,
                    kind: SymbolKind::Import,
                    span: directive_span,
                    name_span: directive_span,
                    scope: scope.map(|s| s.to_string()),
                });
            }
            return;
        }
        if first == "define" {
            let rest = text[first.len()..].trim().to_string();
            let name = rest.split(|c: char| c.is_whitespace() || c == '(').next().unwrap_or("").to_string();
            if !name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
                self.symbols.push(Symbol {
                    name: name.clone(),
                    kind: SymbolKind::Constant,
                    span: directive_span,
                    name_span: directive_span,
                    scope: scope.map(|s| s.to_string()),
                });
            }
            return;
        }
        // #if / #ifdef / etc.: nothing to do.
    }
}

/// Parse `text` into a `CppFile`.
pub fn parse(text: &str) -> CppFile {
    let mut parser = Parser::new(text);
    parser.parse_body(None);
    CppFile {
        symbols: parser.symbols,
        diagnostics: parser.diagnostics,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse_symbols(text: &str) -> Vec<Symbol> {
        parse(text).symbols
    }

    #[test]
    fn top_level_function() {
        let symbols = parse_symbols("void foo() { }");
        assert!(symbols.iter().any(|s| s.name == "foo" && s.kind == SymbolKind::Function));
    }

    #[test]
    fn class_with_member_function() {
        let symbols = parse_symbols("class Foo {\n  void bar() {}\n}\n");
        assert!(symbols.iter().any(|s| s.name == "Foo" && s.kind == SymbolKind::Class));
        let bar = symbols.iter().find(|s| s.name == "bar").unwrap();
        assert_eq!(bar.scope.as_deref(), Some("Foo"));
    }

    #[test]
    fn namespace_with_inner_class() {
        let symbols = parse_symbols("namespace NS {\n  class Inner {}\n}\n");
        let ns = symbols.iter().find(|s| s.name == "NS").unwrap();
        assert_eq!(ns.kind, SymbolKind::Namespace);
        let inner = symbols.iter().find(|s| s.name == "Inner").unwrap();
        assert_eq!(inner.scope.as_deref(), Some("NS"));
    }

    #[test]
    fn typedef_alias() {
        let symbols = parse_symbols("typedef int MyInt;\n");
        assert!(symbols.iter().any(|s| s.name == "MyInt" && s.kind == SymbolKind::TypeAlias));
    }

    #[test]
    fn include_and_define_are_symbols() {
        let symbols = parse_symbols("#include <iostream>\n#define MAX_VALUE 100\n");
        assert!(symbols.iter().any(|s| s.name == "iostream" && s.kind == SymbolKind::Import));
        assert!(symbols.iter().any(|s| s.name == "MAX_VALUE" && s.kind == SymbolKind::Constant));
    }

    #[test]
    fn malformed_input_does_not_panic() {
        let file = parse("class Foo {\n  void bar() {\n}\n");
        assert!(!file.symbols.is_empty());
    }
}
