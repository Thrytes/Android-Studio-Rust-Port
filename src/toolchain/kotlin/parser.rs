//! Error-tolerant Kotlin parser for the declared supported subset.
//!
//! The parser is total: any byte sequence yields a `KotlinFile` with a list of
//! diagnostics, never a panic. It understands package + imports, classes
//! (including data, object, enum, annotation and interface), top-level
//! functions and properties, type aliases and constructors. Everything it
//! does not model is preserved as a span the parser skips over.

use super::super::diag::{Diagnostic, Severity};
use super::lexer::{lex, Token, TokenKind};
use super::super::source::Span;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DeclarationKind {
    Class,
    Interface,
    Object,
    Enum,
    DataClass,
    AnnotationClass,
}

impl DeclarationKind {
    pub fn label(&self) -> &'static str {
        match self {
            Self::Class => "class",
            Self::Interface => "interface",
            Self::Object => "object",
            Self::Enum => "enum class",
            Self::DataClass => "data class",
            Self::AnnotationClass => "annotation class",
        }
    }
}

/// One annotation captured on a declaration (`@Composable`, `@Preview ...`).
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
    /// Leading annotations, e.g. `@Composable`.
    pub annotations: Vec<Annotation>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Member {
    Function(FunctionDecl),
    Property(PropertyDecl),
    /// Constructor: `init { ... }` or `constructor(...)`.
    Constructor(Span),
    /// A nested class / interface / object / enum inside the class body.
    NestedClass(ClassDecl),
    /// Anything the subset does not model (skipped, span recorded).
    Other(Span),
}

#[derive(Clone, Debug, PartialEq)]
pub struct FunctionDecl {
    pub name: String,
    pub span: Span,
    pub name_span: Span,
    /// Receiver for an extension function (`fun Foo.bar()`), if any.
    pub extension_receiver: Option<String>,
    pub is_suspend: bool,
    pub params: Vec<Param>,
    /// The return type text as written, excluding the `:` prefix.
    pub return_type: Option<String>,
    /// The function body span, if one was parsed.
    pub body: Option<Span>,
    /// Leading annotations, e.g. `@Composable`.
    pub annotations: Vec<Annotation>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Param {
    pub name: String,
    pub span: Span,
}

#[derive(Clone, Debug, PartialEq)]
pub struct PropertyDecl {
    pub name: String,
    pub span: Span,
    pub name_span: Span,
    /// `true` for `val`, so the IDE knows the property is immutable.
    pub readonly: bool,
    /// The declared type text as written, if present.
    pub type_text: Option<String>,
    /// Leading annotations, e.g. `@Composable`.
    pub annotations: Vec<Annotation>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct TypeAliasDecl {
    pub name: String,
    pub span: Span,
    pub name_span: Span,
    pub target: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Import {
    pub name: String,
    pub span: Span,
}

#[derive(Clone, Debug, PartialEq)]
pub struct KotlinFile {
    pub package: Option<String>,
    pub imports: Vec<Import>,
    pub decls: Vec<Declaration>,
    pub diagnostics: Vec<Diagnostic>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Declaration {
    Class(ClassDecl),
    Function(FunctionDecl),
    Property(PropertyDecl),
    TypeAlias(TypeAliasDecl),
}

impl Declaration {
    pub fn name(&self) -> &str {
        match self {
            Self::Class(c) => &c.name,
            Self::Function(f) => &f.name,
            Self::Property(p) => &p.name,
            Self::TypeAlias(t) => &t.name,
        }
    }

    pub fn span(&self) -> Span {
        match self {
            Self::Class(c) => c.span,
            Self::Function(f) => f.span,
            Self::Property(p) => p.span,
            Self::TypeAlias(t) => t.span,
        }
    }

    pub fn name_span(&self) -> Span {
        match self {
            Self::Class(c) => c.name_span,
            Self::Function(f) => f.name_span,
            Self::Property(p) => p.name_span,
            Self::TypeAlias(t) => t.name_span,
        }
    }
}

/// Parse `text` into a `KotlinFile`. Never panics.
pub fn parse(text: &str) -> KotlinFile {
    let tokens = lex(text);
    let mut parser = Parser {
        text,
        tokens,
        pos: 0,
        diagnostics: Vec::new(),
        open_braces: Vec::new(),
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
    /// Members parsed while inside one class body.
    member_buffer: Vec<Member>,
}

impl<'a> Parser<'a> {
    fn run(&mut self) -> KotlinFile {
        let mut package = None;
        let mut imports = Vec::new();
        let mut decls = Vec::new();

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
                        "class" | "interface" | "object" | "enum" | "data" | "annotation" => {
                            if let Some(decl) = self.parse_class(start, annotations) {
                                decls.push(Declaration::Class(decl));
                            }
                        }
                        "typealias" => {
                            if let Some(decl) = self.parse_typealias(start) {
                                decls.push(Declaration::TypeAlias(decl));
                            }
                        }
                        // `fun` and its modifiers: parse functions from any
                        // modifier position, since parse_function consumes
                        // the leading modifiers itself.
                        "fun" | "suspend" | "inline" | "private" | "public" | "protected"
                        | "internal" | "open" | "abstract" | "sealed" | "final" | "override"
                        | "external" | "lateinit" | "vararg" => {
                            if let Some(decl) = self.parse_function(start, annotations) {
                                decls.push(Declaration::Function(decl));
                            }
                        }
                        "val" | "var" | "const" => {
                            if let Some(decl) = self.parse_property(start, annotations) {
                                decls.push(Declaration::Property(decl));
                            }
                        }
                        _ => self.unexpected(start, format!("unexpected keyword '{word}'")),
                    }
                }
                Some(_) => self.unexpected(start, format!("unexpected token '{}'", self.peek_text())),
                None => break,
            }
        }

        // Unclosed braces: report one error per brace, using the first.
        if let Some(first) = self.open_braces.first() {
            self.diagnostics.push(Diagnostic {
                span: *first,
                severity: Severity::Error,
                message: "missing closing brace for '{'".to_string(),
                code: Some("kt.missing_brace".to_string()),
                related: Vec::new(),
            });
        }

        KotlinFile {
            package,
            imports,
            decls,
            diagnostics: self.diagnostics.clone(),
        }
    }

    fn unexpected(&mut self, span: Span, message: String) {
        self.diagnostics.push(Diagnostic {
            span,
            severity: Severity::Error,
            message,
            code: Some("kt.unexpected".to_string()),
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
        self.text[token.span.start.min(self.text.len())..token.span.end.min(self.text.len())].to_string()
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

    // ---- package / imports ----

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
        Some(Import {
            name: parts.join("."),
            span: Span::new(start_span.start, self.peek_span().end),
        })
    }

    // ---- type aliases ----

    fn parse_typealias(&mut self, start: Span) -> Option<TypeAliasDecl> {
        self.advance(); // `typealias`
        let (name, name_span) = self.take_identifier()?;
        // `typealias Name = Type`
        while !self.at_eof() && self.peek_text() != "=" {
            self.advance();
        }
        let _ = self.consume_punct("=");
        let target_start = self.peek_span();
        while !self.at_eof() {
            let kind = self.peek_kind();
            let text = self.peek_text();
            if kind == Some(TokenKind::Keyword)
                && matches!(
                    text.as_str(),
                    "package" | "import" | "class" | "interface" | "object" | "enum" | "data"
                        | "fun" | "val" | "var" | "const" | "typealias" | "annotation"
                )
            {
                break;
            }
            self.advance();
        }
        let target = self.text[target_start.start..self.peek_span().end]
            .trim()
            .to_string();
        let span = Span::new(start.start, self.peek_span().end);
        Some(TypeAliasDecl {
            name,
            span,
            name_span,
            target,
        })
    }

    // ---- classes ----

    fn parse_class(&mut self, start: Span, annotations: Vec<Annotation>) -> Option<ClassDecl> {
        let outer_len = self.member_buffer.len();
        let mut kind = DeclarationKind::Class;

        // Leading modifiers: `data` / `annotation` mark the kind, the rest are ignored.
        loop {
            if self.consume_keyword("data") {
                kind = DeclarationKind::DataClass;
            } else if self.consume_keyword("annotation") {
                kind = DeclarationKind::AnnotationClass;
            } else if self.consume_keyword("abstract") {}
            else if self.consume_keyword("open") {}
            else if self.consume_keyword("final") {}
            else if self.consume_keyword("sealed") {}
            else if self.consume_keyword("inner") {}
            else {
                break;
            }
        }

        // Bare `class` / `interface` / `object` / `enum class`.
        if self.consume_keyword("class") {
            // kind already set or default Class.
        } else if self.consume_keyword("interface") {
            kind = DeclarationKind::Interface;
        } else if self.consume_keyword("object") {
            kind = DeclarationKind::Object;
        } else if self.consume_keyword("enum") {
            kind = DeclarationKind::Enum;
            // `enum class Foo`: the `class` is consumed by the branch above.
            let _ = self.consume_keyword("class");
        } else {
            self.diagnostics.push(Diagnostic {
                span: start,
                severity: Severity::Error,
                message: "expected 'class', 'interface', 'object' or 'enum class'".to_string(),
                code: Some("kt.unexpected_class".to_string()),
                related: Vec::new(),
            });
            self.advance();
            return None;
        }

        // Optional `inner` modifier.
        while self.consume_keyword("inner") {}

        let (name, name_span) = match self.take_identifier() {
            Some(found) => found,
            None => {
                self.diagnostics.push(Diagnostic {
                    span: start,
                    severity: Severity::Error,
                    message: "missing class name".to_string(),
                    code: Some("kt.missing_name".to_string()),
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

        // Optional supertypes `: ...` â€” skipped, not modeled.
        if self.consume_punct(":") {
            while !self.at_eof() && !matches!(self.peek_text().as_str(), "{" | ";") {
                self.advance();
            }
        }

        let mut body_span = None;
        if self.peek_text() == "{" {
            body_span = Some(self.parse_class_body());
        }

        let end = body_span.map(|s| s.end).unwrap_or(name_span.end);
        let members = self.member_buffer.split_off(outer_len);
        Some(ClassDecl {
            kind,
            name,
            span: Span::new(start.start, end),
            name_span,
            members,
            annotations,
        })
    }

    /// Parse the body of a class, collecting members. The opening brace is
    /// consumed on entry; the closing brace on success.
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
        let open = self.peek_span();
        debug_assert!(self.peek_text() == "{");
        let open_span = self.advance().span;
        self.open_braces.push(open_span);
        let mut depth = 1usize;
        let mut end = open_span.end;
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

    /// Parse one member declaration, or return None if the token is not
    /// recognized. Consumed on success.
    fn parse_member(&mut self) -> Option<Member> {
        let start = self.peek_span();
        // Capture leading annotations; attach them to whatever follows.
        let annotations = self.take_pending_annotations();
        let text = self.peek_text();
        if text == "companion" {
            self.advance();
            self.skip_to_member_end();
            return Some(Member::Other(start));
        }
        if text == "init" {
            self.advance();
            // Optional constructor parameters.
            if self.peek_text() == "(" {
                self.advance();
                let mut depth = 1usize;
                while !self.at_eof() && depth > 0 {
                    if self.peek_text() == "(" {
                        depth += 1;
                    } else if self.peek_text() == ")" {
                        depth -= 1;
                    }
                    self.advance();
                }
            }
            if self.peek_text() == "{" {
                let _ = self.parse_block_skip();
            }
            return Some(Member::Constructor(start));
        }
        if text == "constructor" {
            self.advance();
            if self.peek_text() == "(" {
                self.advance();
                let mut depth = 1usize;
                while !self.at_eof() && depth > 0 {
                    if self.peek_text() == "(" {
                        depth += 1;
                    } else if self.peek_text() == ")" {
                        depth -= 1;
                    }
                    self.advance();
                }
            }
            if self.peek_text() == "{" {
                let _ = self.parse_block_skip();
            }
            return Some(Member::Constructor(start));
        }
        let kind = self.peek_kind();
        if kind == Some(TokenKind::Keyword) {
            match text.as_str() {
                "inner" | "class" | "interface" | "object" | "enum" | "data" | "annotation" => {
                    if let Some(decl) = self.parse_class(start, annotations) {
                        return Some(Member::NestedClass(decl));
                    }
                    return None;
                }
                "val" | "var" | "const" => {
                    return self.parse_property(start, annotations).map(Member::Property);
                }
                "fun" | "suspend" | "inline" | "private" | "public" | "protected"
                | "internal" | "open" | "abstract" | "sealed" | "final" | "override"
                | "external" | "lateinit" | "vararg" => {
                    return self.parse_function(start, annotations).map(Member::Function);
                }
                _ => {}
            }
        }
        None
    }

    // ---- functions ----

    fn parse_function(&mut self, start: Span, annotations: Vec<Annotation>) -> Option<FunctionDecl> {
        let mut is_suspend = false;
        // Leading modifiers: `suspend`, `inline`, visibility, etc.
        loop {
            if self.peek_kind() == Some(TokenKind::Keyword) {
                let text = self.peek_text();
                match text.as_str() {
                    "suspend" => {
                        is_suspend = true;
                        self.advance();
                    }
                    "inline" | "private" | "public" | "protected" | "internal" | "open" | "abstract"
                    | "sealed" | "final" | "override" | "external" | "lateinit" | "vararg" => {
                        self.advance();
                    }
                    _ => break,
                }
            } else {
                break;
            }
        }
        if !self.consume_keyword("fun") {
            return None;
        }
        // Generic type parameters `fun <T> name(...)`.
        if self.peek_text() == "<" {
            let mut depth = 0usize;
            loop {
                if self.at_eof() {
                    break;
                }
                let text = self.peek_text();
                if text == "<" {
                    depth += 1;
                } else if text == ">" {
                    depth -= 1;
                }
                self.advance();
                if depth == 0 {
                    break;
                }
            }
        }
        // The function name or extension `Receiver.name`.
        let (name, name_span, extension_receiver) = self.take_name_after_fun()?;

        let mut params = Vec::new();
        let mut return_type = None;
        let mut body = None;

        if self.consume_punct("(") {
            loop {
                if self.consume_punct(")") {
                    break;
                }
                if let Some((p_name, p_span)) = self.take_identifier() {
                    params.push(Param {
                        name: p_name,
                        span: p_span,
                    });
                    while !self.at_eof() && !matches!(self.peek_text().as_str(), "," | ")") {
                        self.advance();
                    }
                } else {
                    self.advance();
                }
                if self.consume_punct(",") {
                    continue;
                }
                if self.consume_punct(")") {
                    break;
                }
            }
        }

        let return_start = self.peek_span();
        while !self.at_eof()
            && !matches!(
                self.peek_text().as_str(),
                "{" | ";"
                    | "}"
                    | "fun"
                    | "val"
                    | "var"
                    | "const"
                    | "class"
                    | "interface"
                    | "object"
                    | "enum"
                    | "typealias"
                    | "companion"
                    | "init"
                    | "data"
                    | "annotation"
                    | "package"
                    | "import"
                    | "suspend"
                    | "inline"
                    | "private"
                    | "public"
                    | "protected"
                    | "internal"
                    | "override"
            )
        {
            self.advance();
        }
        if self.peek_text() == "{" {
            let text = self.text[return_start.start..self.peek_span().end].to_string();
            let trimmed = text.trim().trim_start_matches(':').trim().to_string();
            if !trimmed.is_empty() {
                return_type = Some(trimmed);
            }
            body = Some(self.parse_block_skip());
        } else {
            let _ = self.consume_punct(";");
        }

        let end = body.map(|b| b.end).unwrap_or(self.peek_span().end);
        let span = Span::new(start.start, end);
        Some(FunctionDecl {
            name,
            span,
            name_span,
            extension_receiver,
            is_suspend,
            params,
            return_type,
            body,
            annotations: annotations.clone(),
        })
    }

    /// Parse the function name or extension `Receiver.name` after `fun`.
    fn take_name_after_fun(&mut self) -> Option<(String, Span, Option<String>)> {
        let (first, first_span) = self.take_identifier()?;
        if self.consume_punct(".") {
            if let Some((second, second_span)) = self.take_identifier() {
                return Some((second, second_span, Some(first)));
            }
            // `fun Foo.` with nothing after: treat Foo as the receiver.
            return Some((first, first_span, None));
        }
        Some((first, first_span, None))
    }

    // ---- properties ----

    fn parse_property(&mut self, start: Span, annotations: Vec<Annotation>) -> Option<PropertyDecl> {
        let readonly = self.at_keyword("val") || self.at_keyword("const");
        self.advance();
        let (name, name_span) = self.take_identifier()?;

        let type_start = self.peek_span();
        let mut saw_colon = false;
        while !self.at_eof() {
            let text = self.peek_text();
            if text == ":" {
                saw_colon = true;
                self.advance();
                continue;
            }
            if matches!(
                text.as_str(),
                ";" | "}" | "fun" | "val" | "var" | "const" | "class" | "interface"
                    | "object" | "enum" | "typealias" | "companion" | "init" | "data"
                    | "annotation" | "package" | "import"
            ) {
                break;
            }
            if text == "{" {
                break;
            }
            self.advance();
        }
        let mut type_text = None;
        if saw_colon {
            let text = self.text[type_start.start..self.peek_span().end].to_string();
            let trimmed = text.trim().trim_start_matches(':').trim().to_string();
            if !trimmed.is_empty() {
                type_text = Some(trimmed);
            }
        }
        // A property with an `= <expression>` initializer: `val x = 42`.
        if self.peek_text() == "=" {
            self.advance();
            while !self.at_eof() {
                let text = self.peek_text();
                if matches!(
                    text.as_str(),
                    ";" | "}" | "fun" | "val" | "var" | "const" | "class" | "interface"
                        | "object" | "enum" | "typealias" | "companion" | "init" | "data"
                        | "annotation" | "package" | "import"
                ) {
                    break;
                }
                self.advance();
            }
        }
        let span = Span::new(start.start, self.peek_span().end);
        Some(PropertyDecl {
            name,
            span,
            name_span,
            readonly,
            type_text,
            annotations: annotations.clone(),
        })
    }

    // ---- misc ----

    /// Consume to the next member-start keyword or `;`, so a half-parsed
    /// member does not hide the next one.
    fn skip_to_member_end(&mut self) {
        while !self.at_eof() {
            let text = self.peek_text();
            if matches!(text.as_str(), ";" | "}") {
                if text == ";" {
                    self.advance();
                }
                return;
            }
            if matches!(
                text.as_str(),
                "fun" | "val" | "var" | "const" | "class" | "interface" | "object" | "enum"
                    | "typealias" | "companion" | "init" | "data" | "annotation" | "package"
                    | "import" | "constructor"
            ) {
                return;
            }
            self.advance();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn find_class<'a>(file: &'a KotlinFile, name: &str) -> Option<&'a ClassDecl> {
        file.decls.iter().find_map(|decl| match decl {
            Declaration::Class(c) if c.name == name => Some(c),
            _ => None,
        })
    }

    #[test]
    fn parses_package_import_and_class() {
        let text = "package com.example\n\nimport com.example.Foo\n\nclass Foo {\n  val x = 1\n}\n";
        let file = parse(text);
        assert_eq!(file.package.as_deref(), Some("com.example"));
        assert_eq!(file.imports.len(), 1);
        let class = find_class(&file, "Foo").expect("Foo not found");
        assert!(class.members.len() >= 1);
        assert!(file.diagnostics.is_empty(), "{:?}", file.diagnostics);
    }

    #[test]
    fn tolerates_a_missing_brace() {
        let text = "class Foo {\n  fun bar() {}\n";
        let file = parse(text);
        assert!(file.diagnostics.iter().any(|d| d.code.as_deref() == Some("kt.missing_brace")));
        assert!(find_class(&file, "Foo").is_some());
    }

    #[test]
    fn reports_unexpected_tokens() {
        let text = "this is not kotlin\n";
        let file = parse(text);
        assert!(file.diagnostics.iter().any(|d| d.code.as_deref() == Some("kt.unexpected")));
    }

    #[test]
    fn parses_suspend_and_extension_functions() {
        let text = "class Foo {\n  suspend fun bar(x: Int): String = \"\"\n  fun Foo.bar() {}\n}\n";
        let file = parse(text);
        let class = find_class(&file, "Foo").expect("Foo not found");
        let funcs = class
            .members
            .iter()
            .filter_map(|m| match m {
                Member::Function(f) => Some(f),
                _ => None,
            })
            .collect::<Vec<_>>();
        assert_eq!(funcs.len(), 2);
        assert_eq!(funcs[0].name, "bar");
        assert!(funcs[0].is_suspend);
        assert_eq!(funcs[1].name, "bar");
        assert_eq!(funcs[1].extension_receiver.as_deref(), Some("Foo"));
    }

    #[test]
    fn parses_nested_types_and_properties_with_types() {
        let text = "class Outer {\n  inner class Inner {\n    val id: Int = 1\n  }\n  data class Point(val x: Int, val y: Int)\n}\n";
        let file = parse(text);
        let outer = find_class(&file, "Outer").expect("Outer not found");
        assert!(!outer.members.is_empty());
    }
}
