//! Error-tolerant Java parser for the declared supported subset.
//!
//! Understands `package`, `import`, top-level `class` / `interface` / `enum` /
//! `record` declarations, constructors, methods and fields. Everything it
//! does not model is reported as a diagnostic and skipped. Never panics.

use super::super::diag::{Diagnostic, Severity};
use super::lexer::{lex, Token, TokenKind};
use super::super::source::Span;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DeclarationKind {
    Class,
    Interface,
    Enum,
    Record,
}

impl DeclarationKind {
    pub fn label(&self) -> &'static str {
        match self {
            Self::Class => "class",
            Self::Interface => "interface",
            Self::Enum => "enum",
            Self::Record => "record",
        }
    }
}

/// One annotation captured on a declaration (`@Override`, `@Nullable`).
#[derive(Clone, Debug, PartialEq)]
pub struct Annotation {
    /// The full annotation text as written, excluding the leading `@` and
    /// any argument list.
    pub name: String,
    /// Span covering the annotation, excluding the argument list (if any).
    pub span: Span,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ClassDecl {
    pub kind: DeclarationKind,
    pub name: String,
    pub span: Span,
    pub name_span: Span,
    pub members: Vec<Member>,
    /// Leading annotations, e.g. `@Override`.
    pub annotations: Vec<Annotation>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Member {
    Function(FunctionDecl),
    Field(FieldDecl),
    /// Constructor: `public Foo(...)`.
    Constructor(Span),
    /// A nested class / interface / enum / record inside the class body.
    NestedClass(ClassDecl),
    /// Anything the subset did not model (skipped, span recorded).
    Other(Span),
}

#[derive(Clone, Debug, PartialEq)]
pub struct FunctionDecl {
    pub name: String,
    pub span: Span,
    pub name_span: Span,
    /// The declared return type text as written, if present.
    pub return_type: Option<String>,
    pub params: Vec<Param>,
    /// The body span, if one was parsed.
    pub body: Option<Span>,
    /// Leading annotations, e.g. `@Override`.
    pub annotations: Vec<Annotation>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Param {
    pub name: String,
    pub span: Span,
}

#[derive(Clone, Debug, PartialEq)]
pub struct FieldDecl {
    pub name: String,
    pub span: Span,
    pub name_span: Span,
    /// The declared type text as written, if present.
    pub type_text: Option<String>,
    /// Leading annotations, e.g. `@Override`.
    pub annotations: Vec<Annotation>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Import {
    pub name: String,
    pub span: Span,
}

#[derive(Clone, Debug, PartialEq)]
pub struct JavaFile {
    pub package: Option<String>,
    pub imports: Vec<Import>,
    pub declarations: Vec<Declaration>,
    pub diagnostics: Vec<Diagnostic>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Declaration {
    Class(ClassDecl),
}

/// Parse `text` into a `JavaFile`. Never panics.
pub fn parse(text: &str) -> JavaFile {
    let tokens = lex(text);
    let mut parser = Parser {
        text,
        tokens,
        pos: 0,
        diagnostics: Vec::new(),
        open_braces: Vec::new(),
        class_name: String::new(),
        member_buffer: Vec::new(),
    };
    parser.run()
}

struct Parser<'a> {
    text: &'a str,
    tokens: Vec<Token>,
    pos: usize,
    diagnostics: Vec<Diagnostic>,
    open_braces: Vec<Span>,
    /// Name of the class currently being parsed (for constructor detection).
    class_name: String,
    member_buffer: Vec<Member>,
}

impl<'a> Parser<'a> {
    fn run(&mut self) -> JavaFile {
        let mut package = None;
        let mut imports = Vec::new();
        let mut declarations = Vec::new();

        while !self.at_eof() {
            // Capture leading annotations; attach them to the next declaration.
            let annotations = self.take_pending_annotations();
            let start = self.peek_span();
            match self.peek_kind() {
                Some(TokenKind::Keyword) => {
                    let word = self.peek_text();
                    match word.as_str() {
                        "package" => package = self.parse_package(),
                        "import" => {
                            if let Some(import) = self.parse_import() {
                                imports.push(import);
                            }
                        }
                        "class" | "interface" | "enum" | "record" | "public" | "private"
                        | "protected" | "abstract" | "final" | "sealed" | "strictfp" => {
                            if let Some(decl) = self.parse_class(start, annotations) {
                                declarations.push(Declaration::Class(decl));
                            }
                        }
                        _ => self.unexpected(start, format!("unexpected keyword '{word}'")),
                    }
                }
                Some(_) => self.unexpected(start, format!("unexpected token '{}'", self.peek_text())),
                None => break,
            }
        }

        if let Some(first) = self.open_braces.first() {
            self.diagnostics.push(Diagnostic {
                span: *first,
                severity: Severity::Error,
                message: "missing closing brace for '{'".to_string(),
                code: Some("java.missing_brace".to_string()),
                related: Vec::new(),
            });
        }

        JavaFile {
            package,
            imports,
            declarations,
            diagnostics: self.diagnostics.clone(),
        }
    }

    fn unexpected(&mut self, span: Span, message: String) {
        self.diagnostics.push(Diagnostic {
            span,
            severity: Severity::Error,
            message,
            code: Some("java.unexpected".to_string()),
            related: Vec::new(),
        });
        self.advance();
    }

    fn advance(&mut self) -> Token {
        if self.pos < self.tokens.len() {
            let token = self.tokens[self.pos];
            self.pos += 1;
            return token;
        }
        Token {
            kind: TokenKind::Eof,
            span: Span::new(self.text.len(), self.text.len()),
        }
    }

    fn peek(&self) -> Token {
        self.tokens.get(self.pos).copied().unwrap_or(Token {
            kind: TokenKind::Eof,
            span: Span::new(self.text.len(), self.text.len()),
        })
    }

    fn peek_kind(&self) -> Option<TokenKind> {
        Some(self.peek().kind)
    }

    fn peek_span(&self) -> Span {
        self.peek().span
    }

    fn peek_text(&self) -> String {
        let token = self.peek();
        self.text[token.span.start.min(self.text.len())..token.span.end.min(self.text.len())]
            .to_string()
    }

    fn at_eof(&self) -> bool {
        self.pos >= self.tokens.len() || self.peek().kind == TokenKind::Eof
    }

    fn at_keyword(&self, text: &str) -> bool {
        self.peek_kind() == Some(TokenKind::Keyword) && self.peek_text() == text
    }

    fn at_identifier(&self) -> bool {
        self.peek_kind() == Some(TokenKind::Identifier)
    }

    fn consume_keyword(&mut self, text: &str) -> bool {
        if self.at_keyword(text) {
            self.advance();
            true
        } else {
            false
        }
    }

    fn take_identifier(&mut self) -> Option<(String, Span)> {
        if self.at_identifier() {
            let token = self.advance();
            Some((
                self.text[token.span.start..token.span.end].to_string(),
                token.span,
            ))
        } else {
            None
        }
    }

    fn consume_punct(&mut self, text: &str) -> bool {
        if self.peek_text() == text {
            self.advance();
            true
        } else {
            false
        }
    }

    // ---- annotations ----

    /// Consume and return all leading annotations: `@Foo`, `@bar.baz.Foo`,
    /// `@Foo(1, x = "y")`.
    fn take_pending_annotations(&mut self) -> Vec<Annotation> {
        let mut annotations = Vec::new();
        while self.peek_kind() == Some(TokenKind::Annotation) {
            if let Some(annotation) = self.parse_annotation() {
                annotations.push(annotation);
            } else {
                break;
            }
        }
        annotations
    }

    /// Parse one annotation starting at the current token: `@Name` possibly
    /// followed by a balanced argument list `(...)`.
    fn parse_annotation(&mut self) -> Option<Annotation> {
        if self.peek_kind() != Some(TokenKind::Annotation) {
            return None;
        }
        let start = self.peek_span();
        let raw = self.peek_text();
        let name = raw.trim_start_matches('@').to_string();
        self.advance();
        // Optional argument list: skip balanced parens.
        if self.peek_text() == "(" {
            let mut depth = 1usize;
            while !self.at_eof() && depth > 0 {
                let text = self.peek_text();
                if text == "(" {
                    depth += 1;
                } else if text == ")" {
                    depth -= 1;
                }
                self.advance();
            }
        }
        let end = self.peek_span().end;
        Some(Annotation {
            name,
            span: Span::new(start.start, end),
        })
    }

    // ---- top-level statements ----

    fn parse_package(&mut self) -> Option<String> {
        self.advance(); // `package`
        let mut parts = Vec::new();
        loop {
            if let Some((word, _)) = self.take_identifier() {
                parts.push(word);
            } else {
                break;
            }
            if !self.consume_punct(".") {
                break;
            }
        }
        if parts.is_empty() {
            return None;
        }
        let _ = self.consume_punct(";");
        Some(parts.join("."))
    }

    fn parse_import(&mut self) -> Option<Import> {
        self.advance(); // `import`
        let start_span = self.peek_span();
        let mut parts = Vec::new();
        while let Some((word, _)) = self.take_identifier() {
            parts.push(word);
            if !self.consume_punct(".") {
                break;
            }
        }
        if parts.is_empty() {
            return None;
        }
        if self.consume_punct(".") && self.peek_text() == "*" {
            self.advance();
            parts.push("*".to_string());
        }
        let _ = self.consume_punct(";");
        Some(Import {
            name: parts.join("."),
            span: Span::new(start_span.start, self.peek_span().end),
        })
    }

    // ---- classes ----

    /// Skip the leading visibility / modifier keywords before a member.
    fn skip_modifiers(&mut self) {
        loop {
            if self.peek_kind() == Some(TokenKind::Keyword) {
                let text = self.peek_text();
                if matches!(
                    text.as_str(),
                    "public" | "private" | "protected" | "static" | "final" | "abstract"
                        | "native" | "synchronized" | "strictfp" | "transient" | "volatile"
                        | "default" | "sealed" | "non-sealed"
                ) {
                    self.advance();
                    continue;
                }
            }
            break;
        }
    }

    fn parse_class(&mut self, start: Span, annotations: Vec<Annotation>) -> Option<ClassDecl> {
        let outer_len = self.member_buffer.len();
        let outer_class_name = self.class_name.clone();
        self.skip_modifiers();
        let kind = if self.consume_keyword("class") {
            DeclarationKind::Class
        } else if self.consume_keyword("interface") {
            DeclarationKind::Interface
        } else if self.consume_keyword("enum") {
            DeclarationKind::Enum
        } else if self.consume_keyword("record") {
            DeclarationKind::Record
        } else {
            self.diagnostics.push(Diagnostic {
                span: start,
                severity: Severity::Error,
                message: "expected 'class', 'interface', 'enum' or 'record'".to_string(),
                code: Some("java.unexpected_class".to_string()),
                related: Vec::new(),
            });
            self.advance();
            return None;
        };

        self.skip_modifiers();

        let (name, name_span) = match self.take_identifier() {
            Some(found) => found,
            None => {
                self.diagnostics.push(Diagnostic {
                    span: start,
                    severity: Severity::Error,
                    message: "missing class name".to_string(),
                    code: Some("java.missing_name".to_string()),
                    related: Vec::new(),
                });
                if self.peek_text() == "{" {
                    let _ = self.parse_block_skip();
                }
                return Some(ClassDecl {
                    kind,
                    name: String::new(),
                    span: start,
                    name_span: start,
                    members: Vec::new(),
                    annotations: annotations.clone(),
                });
            }
        };
        self.class_name = name.clone();

        // Optional supertypes `extends`/`implements`: skipped entirely.
        if self.peek_text() == "extends" || self.peek_text() == "implements" {
            while !self.at_eof() && !matches!(self.peek_text().as_str(), "{" | ";") {
                self.advance();
            }
        }

        // `record Foo(String x, int y)` â€” the parameter list is skipped.
        if matches!(kind, DeclarationKind::Record) && self.peek_text() == "(" {
            self.advance();
            let mut depth = 1usize;
            while !self.at_eof() && depth > 0 {
                let text = self.peek_text();
                if text == "(" {
                    depth += 1;
                } else if text == ")" {
                    depth -= 1;
                }
                self.advance();
            }
        }

        let mut body_span = None;
        if self.peek_text() == "{" {
            body_span = Some(self.parse_class_body());
        }

        let end = body_span.map(|s| s.end).unwrap_or(name_span.end);
        let members = self.member_buffer.split_off(outer_len);
        self.class_name = outer_class_name;
        Some(ClassDecl {
            kind,
            name,
            span: Span::new(start.start, end),
            name_span,
            members,
            annotations: annotations.clone(),
        })
    }

    fn parse_class_body(&mut self) -> Span {
        let open = self.advance().span;
        self.open_braces.push(open);
        let start = open.start;
        let mut end = open.end;
        loop {
            if self.at_eof() {
                break;
            }
            let token = self.peek();
            let text = self.peek_text();
            end = token.span.end;
            if text == "{" {
                let _ = self.parse_block_skip();
                continue;
            }
            if text == "}" {
                let close = self.advance().span;
                self.open_braces.pop();
                end = close.end;
                return Span::new(start, end);
            }
            if let Some(member) = self.parse_member() {
                self.member_buffer.push(member);
            } else {
                self.advance();
            }
        }
        // Unterminated: leave open brace on stack so run() reports missing_brace.
        Span::new(start, end)
    }

    /// Skip a balanced block (current token is `{` or `}`). The opening brace
    /// is NOT consumed by the caller in parse_block_skip; this is a helper.
    fn parse_block_skip(&mut self) -> Span {
        let open = self.advance().span;
        self.open_braces.push(open);
        let mut depth = 1usize;
        let mut end = open.end;
        while !self.at_eof() {
            let token = self.peek();
            let text = self.peek_text();
            end = token.span.end;
            match text.as_str() {
                "{" => {
                    self.advance();
                    depth += 1;
                    self.open_braces.push(token.span);
                }
                "}" => {
                    self.advance();
                    depth -= 1;
                    self.open_braces.pop();
                    if depth == 0 {
                        return Span::new(open.start, token.span.end);
                    }
                }
                _ => {
                    self.advance();
                }
            }
        }
        self.open_braces.pop();
        Span::new(open.start, end)
    }

    fn parse_member(&mut self) -> Option<Member> {
        let start = self.peek_span();
        let text = self.peek_text();
        if text == ";" {
            self.advance();
            return None;
        }
        // Capture leading annotations; attach them to whatever follows.
        let annotations = self.take_pending_annotations();
        self.skip_modifiers();
        // `class Inner {` â€” nested type. Skip it.
        if self.peek_kind() == Some(TokenKind::Keyword) {
            match self.peek_text().as_str() {
                "class" | "interface" | "enum" | "record" => {
                    if let Some(decl) = self.parse_class(start, annotations) {
                        return Some(Member::NestedClass(decl));
                    }
                    return None;
                }
                _ => {}
            }
        }

        // Scan the type/return side until `(` or `;` at depth 0. Consumed
        // tokens are tracked for the name/type split.
        let mut scanned: Vec<(String, Span)> = Vec::new();
        loop {
            if self.at_eof() {
                break;
            }
            let token = self.peek();
            let text = self.peek_text();
            match text.as_str() {
                "(" | ";" | "{" | "=" | "}" => break,
                _ => {
                    scanned.push((text, token.span));
                    self.advance();
                }
            }
        }
        if scanned.is_empty() {
            return None;
        }
        // The name is the last identifier-like token in the scanned range.
        let (name, name_span) = match scanned
            .iter()
            .rev()
            .find(|(text, _)| is_identifier_like(text))
        {
            Some((text, span)) => (text.clone(), *span),
            None => {
                self.advance();
                return None;
            }
        };

        if self.peek_text() == "(" {
            // Method or constructor.
            let is_constructor = name == self.class_name;
            let mut body = None;
            let mut return_type = None;
            if !is_constructor {
                let first_start = scanned[0].1.start;
                let type_text = self.text[first_start..name_span.start].trim().to_string();
                if !type_text.is_empty() {
                    return_type = Some(type_text);
                }
            }
            // Consume the parameter list.
            self.advance(); // `(`
            let params = self.parse_params();
            if self.peek_text() == "{" {
                body = Some(self.parse_block_skip());
            } else {
                self.skip_to_member_end();
            }
            let end = body.map(|b| b.end).unwrap_or(self.peek_span().end);
            let span = Span::new(start.start, end);

            if is_constructor {
                return Some(Member::Constructor(span));
            }
            return Some(Member::Function(FunctionDecl {
                name,
                span,
                name_span,
                return_type,
                params,
                body,
                annotations: annotations.clone(),
            }));
        }

        if self.peek_text() == ";" || self.peek_text() == "=" {
            // Field.
            if self.peek_text() == "=" {
                self.advance();
                while !self.at_eof() && !matches!(self.peek_text().as_str(), ";" | "}") {
                    self.advance();
                }
            }
            let _ = self.consume_punct(";");
            let first_start = scanned[0].1.start;
            let type_text = self.text[first_start..name_span.start].trim().to_string();
            let type_text = if type_text.is_empty() {
                None
            } else {
                Some(type_text)
            };
            let span = Span::new(start.start, self.peek_span().end);
            return Some(Member::Field(FieldDecl {
                name,
                span,
                name_span,
                type_text,
                annotations: annotations.clone(),
            }));
        }

        // Unknown member: skip one token and let the loop advance.
        self.advance();
        None
    }

    /// Parse the parameter list. The opening `(` is consumed by the caller.
    fn parse_params(&mut self) -> Vec<Param> {
        let mut params = Vec::new();
        loop {
            if self.at_eof() {
                return params;
            }
            if self.consume_punct(")") {
                return params;
            }
            if self.at_identifier() {
                let (name, span) = self.take_identifier().unwrap();
                params.push(Param { name, span });
            } else {
                self.advance();
            }
            while !self.at_eof() && !matches!(self.peek_text().as_str(), "," | ")") {
                self.advance();
            }
            if self.consume_punct(",") {
                continue;
            }
            if self.consume_punct(")") {
                return params;
            }
            // Guaranteed progress.
            self.advance();
        }
    }

    fn skip_to_member_end(&mut self) {
        while !self.at_eof() {
            let text = self.peek_text();
            if matches!(text.as_str(), ";" | "}" | "{") {
                if text == ";" {
                    self.advance();
                }
                return;
            }
            self.advance();
        }
    }
}

fn is_identifier_like(text: &str) -> bool {
    let first = text.chars().next();
    matches!(first, Some(c) if c.is_ascii_alphabetic() || c == '_' || c == '$')
}

#[cfg(test)]
mod tests {
    use super::*;

    fn find_class<'a>(file: &'a JavaFile, name: &str) -> Option<&'a ClassDecl> {
        file.declarations.iter().find_map(|decl| match decl {
            Declaration::Class(c) if c.name == name => Some(c),
            Declaration::Class(_) => None,
        })
    }

    #[test]
    fn parses_class_with_members() {
        let text = "package com.example;\n\nimport com.example.Foo;\n\npublic class Foo {\n  private int id;\n  public void run() {}\n}\n";
        let file = parse(text);
        assert_eq!(file.package.as_deref(), Some("com.example"));
        let class = find_class(&file, "Foo").expect("Foo not found");
        assert_eq!(class.kind, DeclarationKind::Class);
        assert_eq!(class.members.len(), 2, "{:?}", class.members);
        assert!(file.diagnostics.is_empty(), "{:?}", file.diagnostics);
    }

    #[test]
    fn tolerates_missing_brace() {
        let text = "class Foo {\n  int x;\n";
        let file = parse(text);
        assert!(file.diagnostics.iter().any(|d| d.code.as_deref() == Some("java.missing_brace")));
    }

    #[test]
    fn reports_unexpected_token() {
        let text = "this is not java\n";
        let file = parse(text);
        assert!(file.diagnostics.iter().any(|d| d.code.as_deref() == Some("java.unexpected")));
    }

    #[test]
    fn parses_constructor_and_fields() {
        let text = "class Foo {\n  private int id;\n  public Foo() {}\n}\n";
        let file = parse(text);
        let class = find_class(&file, "Foo").expect("Foo not found");
        let constructors = class
            .members
            .iter()
            .filter(|m| matches!(m, Member::Constructor(_)))
            .count();
        assert!(constructors >= 1);
        let fields = class
            .members
            .iter()
            .filter(|m| matches!(m, Member::Field(_)))
            .count();
        assert!(fields >= 1);
    }
}
