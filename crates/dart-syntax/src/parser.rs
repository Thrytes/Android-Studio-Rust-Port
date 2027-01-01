//! Error-recovering recursive-descent parser for Dart 3 source code.
//!
//! Produces a [`ParseResult`] containing:
//! - A [`SyntaxNode`] tree (`SyntaxKind::SourceFile`) with exact UTF-8 byte spans
//! - The complete lossless token stream (including trivia)
//! - Structured [`ParseDiagnostic`]s for syntax errors and incomplete code
//!
//! Every loop enforces forward progress against unexpected tokens or EOF so
//! arbitrary incomplete editor buffers never hang or panic.

use crate::cst::{ParseDiagnostic, ParseResult, Span, SyntaxElement, SyntaxKind, SyntaxNode, Token};
use crate::lexer::{lex_with_diagnostics, TokenKind};

/// Parse Dart source text into a concrete syntax tree and diagnostics.
pub fn parse(source: &str) -> ParseResult {
    let lexed = lex_with_diagnostics(source);
    let sig: Vec<Token> = lexed
        .tokens
        .iter()
        .copied()
        .filter(|t| !t.kind.is_trivia())
        .collect();
    let mut parser = Parser {
        src: source,
        tokens: sig,
        pos: 0,
        diagnostics: lexed.diagnostics,
        depth: 0,
    };
    let root = parser.parse_source_file();
    ParseResult {
        root,
        tokens: lexed.tokens,
        diagnostics: parser.diagnostics,
    }
}

const MAX_NESTING_DEPTH: usize = 256;

struct Parser<'a> {
    src: &'a str,
    tokens: Vec<Token>,
    pos: usize,
    diagnostics: Vec<ParseDiagnostic>,
    depth: usize,
}

impl<'a> Parser<'a> {
    fn current(&self) -> Token {
        self.tokens
            .get(self.pos)
            .copied()
            .unwrap_or_else(|| Token::new(TokenKind::Eof, Span::new(self.src.len(), self.src.len())))
    }

    fn peek(&self, offset: usize) -> Token {
        self.tokens
            .get(self.pos + offset)
            .copied()
            .unwrap_or_else(|| Token::new(TokenKind::Eof, Span::new(self.src.len(), self.src.len())))
    }

    fn kind(&self) -> TokenKind {
        self.current().kind
    }

    fn text(&self, tok: Token) -> &'a str {
        tok.text(self.src)
    }

    fn is_kw(&self, kw: &str) -> bool {
        let tok = self.current();
        tok.kind == TokenKind::Ident && self.text(tok) == kw
    }

    fn peek_kw(&self, offset: usize, kw: &str) -> bool {
        let tok = self.peek(offset);
        tok.kind == TokenKind::Ident && self.text(tok) == kw
    }

    fn at_eof(&self) -> bool {
        self.kind() == TokenKind::Eof
    }

    fn bump(&mut self) -> Token {
        let tok = self.current();
        if self.pos < self.tokens.len() && tok.kind != TokenKind::Eof {
            self.pos += 1;
        }
        tok
    }

    fn eat(&mut self, kind: TokenKind) -> Option<Token> {
        if self.kind() == kind {
            Some(self.bump())
        } else {
            None
        }
    }

    fn eat_kw(&mut self, kw: &str) -> Option<Token> {
        if self.is_kw(kw) {
            Some(self.bump())
        } else {
            None
        }
    }

    fn expect(&mut self, kind: TokenKind, code: &'static str, message: &str) -> Option<Token> {
        if self.kind() == kind {
            Some(self.bump())
        } else {
            let span = self.prev_end_span();
            self.diagnostics.push(ParseDiagnostic::error(span, code, message));
            None
        }
    }

    fn expect_semicolon(&mut self) {
        if self.eat(TokenKind::Semicolon).is_none() {
            let span = self.prev_end_span();
            self.diagnostics.push(ParseDiagnostic::error(
                span,
                "DART_MISSING_SEMI",
                "Expected ';'",
            ));
        }
    }

    fn prev_end_span(&self) -> Span {
        if self.pos > 0 {
            let prev = self.tokens[self.pos - 1];
            Span::new(prev.span.end, prev.span.end)
        } else {
            self.current().span
        }
    }

    fn make_node(&self, kind: SyntaxKind, start: usize, children: Vec<SyntaxElement>) -> SyntaxNode {
        let end = children
            .last()
            .map(SyntaxElement::span)
            .map(|s| s.end)
            .unwrap_or(start);
        SyntaxNode::new(kind, Span::new(start, end.max(start)), children)
    }

    fn guard_depth(&mut self) -> bool {
        if self.depth >= MAX_NESTING_DEPTH {
            self.diagnostics.push(ParseDiagnostic::error(
                self.current().span,
                "DART_NESTING_LIMIT",
                "Maximum nesting depth exceeded",
            ));
            return false;
        }
        self.depth += 1;
        true
    }

    // ------------------------------------------------------------------ Root

    fn parse_source_file(&mut self) -> SyntaxNode {
        let mut children = Vec::new();
        while !self.at_eof() {
            let before = self.pos;
            let node = self.parse_top_level_item();
            children.push(SyntaxElement::Node(node));
            if self.pos == before {
                let bad = self.bump();
                self.diagnostics.push(ParseDiagnostic::error(
                    bad.span,
                    "DART_UNEXPECTED_TOKEN",
                    format!("Unexpected token '{}'", self.text(bad)),
                ));
                children.push(SyntaxElement::Node(SyntaxNode::new(
                    SyntaxKind::Error,
                    bad.span,
                    vec![SyntaxElement::Token(bad)],
                )));
            }
        }
        SyntaxNode::new(SyntaxKind::SourceFile, Span::new(0, self.src.len()), children)
    }

    fn parse_annotations(&mut self) -> Vec<SyntaxElement> {
        let mut out = Vec::new();
        while self.kind() == TokenKind::At {
            out.push(SyntaxElement::Node(self.parse_annotation()));
        }
        out
    }

    fn parse_annotation(&mut self) -> SyntaxNode {
        let start = self.current().span.start;
        let mut ch = Vec::new();
        ch.push(SyntaxElement::Token(self.bump())); // @
        if self.kind() == TokenKind::Ident {
            ch.push(SyntaxElement::Token(self.bump()));
            while self.kind() == TokenKind::Dot {
                ch.push(SyntaxElement::Token(self.bump()));
                if self.kind() == TokenKind::Ident {
                    ch.push(SyntaxElement::Token(self.bump()));
                } else {
                    break;
                }
            }
        } else {
            self.diagnostics.push(ParseDiagnostic::error(
                self.prev_end_span(),
                "DART_EXPECTED_IDENT",
                "Expected annotation name after '@'",
            ));
        }
        if self.kind() == TokenKind::Lt && self.looks_like_type_args() {
            ch.push(SyntaxElement::Node(self.parse_type_arg_list()));
        }
        if self.kind() == TokenKind::LParen {
            ch.push(SyntaxElement::Node(self.parse_arg_list()));
        }
        self.make_node(SyntaxKind::Annotation, start, ch)
    }

    fn parse_top_level_item(&mut self) -> SyntaxNode {
        let start = self.current().span.start;
        let mut meta = self.parse_annotations();

        if self.is_kw("library") && !meta.is_empty() || self.is_kw("library") {
            return self.parse_library_directive(start, meta);
        }
        if self.is_kw("import") {
            return self.parse_import_export(SyntaxKind::ImportDirective, start, meta);
        }
        if self.is_kw("export") {
            return self.parse_import_export(SyntaxKind::ExportDirective, start, meta);
        }
        if self.is_kw("part") {
            return self.parse_part_directive(start, meta);
        }

        // Consume class/declaration modifiers.
        let mut mod_tokens = Vec::new();
        while self.is_decl_modifier() {
            // Stop if `final`/`const`/`late`/`external` starts a variable/function without a class/mixin keyword ahead.
            let tok = self.current();
            let w = self.text(tok);
            if matches!(w, "abstract" | "base" | "interface" | "sealed" | "mixin") {
                if w == "mixin" && !self.peek_kw(1, "class") {
                    break;
                }
                mod_tokens.push(SyntaxElement::Token(self.bump()));
            } else if w == "final" && self.is_class_keyword_ahead() {
                mod_tokens.push(SyntaxElement::Token(self.bump()));
            } else {
                break;
            }
        }
        meta.extend(mod_tokens);

        if self.is_kw("class") {
            return self.parse_class_decl(start, meta);
        }
        if self.is_kw("mixin") {
            return self.parse_mixin_decl(start, meta);
        }
        if self.is_kw("enum") {
            return self.parse_enum_decl(start, meta);
        }
        if self.is_kw("extension") {
            if self.peek_kw(1, "type") {
                return self.parse_extension_type_decl(start, meta);
            }
            return self.parse_extension_decl(start, meta);
        }
        if self.is_kw("typedef") {
            return self.parse_typedef_decl(start, meta);
        }

        // Otherwise top-level function or variable declaration.
        self.parse_function_or_var_decl(start, meta, false)
    }

    fn is_decl_modifier(&self) -> bool {
        self.current().kind == TokenKind::Ident
            && matches!(
                self.text(self.current()),
                "abstract" | "base" | "interface" | "final" | "sealed" | "mixin"
            )
    }

    fn is_class_keyword_ahead(&self) -> bool {
        let mut i = 1;
        while i < 5 {
            let t = self.peek(i);
            if t.kind != TokenKind::Ident {
                return false;
            }
            let w = self.text(t);
            if w == "class" {
                return true;
            }
            if !matches!(w, "base" | "interface" | "final" | "sealed" | "mixin" | "abstract") {
                return false;
            }
            i += 1;
        }
        false
    }

    // ------------------------------------------------------------ Directives

    fn parse_library_directive(&mut self, start: usize, mut ch: Vec<SyntaxElement>) -> SyntaxNode {
        ch.push(SyntaxElement::Token(self.bump())); // library
        if self.kind() == TokenKind::Ident {
            ch.push(SyntaxElement::Token(self.bump()));
            while self.eat(TokenKind::Dot).is_some() {
                if self.kind() == TokenKind::Ident {
                    ch.push(SyntaxElement::Token(self.bump()));
                }
            }
        }
        self.expect_semicolon();
        self.make_node(SyntaxKind::LibraryDirective, start, ch)
    }

    fn parse_part_directive(&mut self, start: usize, mut ch: Vec<SyntaxElement>) -> SyntaxNode {
        ch.push(SyntaxElement::Token(self.bump())); // part
        let is_part_of = self.eat_kw("of").is_some();
        if let Some(tok) = self.eat(TokenKind::StringLit) {
            ch.push(SyntaxElement::Token(tok));
        } else if is_part_of && self.kind() == TokenKind::Ident {
            ch.push(SyntaxElement::Token(self.bump()));
            while self.eat(TokenKind::Dot).is_some() {
                if self.kind() == TokenKind::Ident {
                    ch.push(SyntaxElement::Token(self.bump()));
                }
            }
        } else {
            self.diagnostics.push(ParseDiagnostic::error(
                self.current().span,
                "DART_EXPECTED_URI",
                "Expected URI string in part directive",
            ));
        }
        self.expect_semicolon();
        let kind = if is_part_of {
            SyntaxKind::PartOfDirective
        } else {
            SyntaxKind::PartDirective
        };
        self.make_node(kind, start, ch)
    }

    fn parse_import_export(
        &mut self,
        kind: SyntaxKind,
        start: usize,
        mut ch: Vec<SyntaxElement>,
    ) -> SyntaxNode {
        ch.push(SyntaxElement::Token(self.bump())); // import / export
        if matches!(self.kind(), TokenKind::StringLit | TokenKind::StringStart) {
            ch.push(SyntaxElement::Token(self.bump()));
        } else {
            self.diagnostics.push(ParseDiagnostic::error(
                self.prev_end_span(),
                "DART_EXPECTED_URI",
                "Expected URI string after import/export",
            ));
        }

        // Conditional imports: if (a.b == 'c') 'alt.dart'
        while self.is_kw("if") {
            ch.push(SyntaxElement::Token(self.bump()));
            if self.kind() == TokenKind::LParen {
                ch.push(SyntaxElement::Node(self.parse_balanced_parens()));
            }
            if matches!(self.kind(), TokenKind::StringLit | TokenKind::StringStart) {
                ch.push(SyntaxElement::Token(self.bump()));
            }
        }

        if let Some(def) = self.eat_kw("deferred") {
            ch.push(SyntaxElement::Token(def));
        }
        if let Some(as_tok) = self.eat_kw("as") {
            ch.push(SyntaxElement::Token(as_tok));
            if self.kind() == TokenKind::Ident {
                ch.push(SyntaxElement::Token(self.bump()));
            } else {
                self.diagnostics.push(ParseDiagnostic::error(
                    self.prev_end_span(),
                    "DART_EXPECTED_IDENT",
                    "Expected import prefix after 'as'",
                ));
            }
        }

        while self.is_kw("show") || self.is_kw("hide") {
            let cstart = self.current().span.start;
            let mut cch = vec![SyntaxElement::Token(self.bump())];
            loop {
                if self.kind() == TokenKind::Ident {
                    cch.push(SyntaxElement::Token(self.bump()));
                } else {
                    break;
                }
                if let Some(comma) = self.eat(TokenKind::Comma) {
                    cch.push(SyntaxElement::Token(comma));
                } else {
                    break;
                }
            }
            ch.push(SyntaxElement::Node(
                self.make_node(SyntaxKind::Combinator, cstart, cch),
            ));
        }

        if let Some(semi) = self.eat(TokenKind::Semicolon) {
            ch.push(SyntaxElement::Token(semi));
        } else {
            self.diagnostics.push(ParseDiagnostic::error(
                self.prev_end_span(),
                "DART_MISSING_SEMI",
                "Expected ';'",
            ));
        }
        self.make_node(kind, start, ch)
    }

    // --------------------------------------------------- Type declarations

    fn parse_class_decl(&mut self, start: usize, mut ch: Vec<SyntaxElement>) -> SyntaxNode {
        ch.push(SyntaxElement::Token(self.bump())); // class
        let owner_name = if self.kind() == TokenKind::Ident {
            let tok = self.bump();
            ch.push(SyntaxElement::Token(tok));
            Some(self.text(tok))
        } else {
            self.diagnostics.push(ParseDiagnostic::error(
                self.prev_end_span(),
                "DART_EXPECTED_IDENT",
                "Expected class name",
            ));
            None
        };
        if self.kind() == TokenKind::Lt {
            ch.push(SyntaxElement::Node(self.parse_type_param_list()));
        }
        if self.is_kw("extends") {
            ch.push(SyntaxElement::Node(self.parse_super_clause()));
        }
        if self.is_kw("with") {
            ch.push(SyntaxElement::Node(self.parse_type_list_clause("with", SyntaxKind::WithClause)));
        }
        if self.is_kw("implements") {
            ch.push(SyntaxElement::Node(
                self.parse_type_list_clause("implements", SyntaxKind::ImplementsClause),
            ));
        }
        if self.eat(TokenKind::Eq).is_some() {
            // Mixin application class: `class C = A with B implements D;`
            ch.push(SyntaxElement::Node(self.parse_type_ref()));
            if self.is_kw("with") {
                ch.push(SyntaxElement::Node(
                    self.parse_type_list_clause("with", SyntaxKind::WithClause),
                ));
            }
            if self.is_kw("implements") {
                ch.push(SyntaxElement::Node(
                    self.parse_type_list_clause("implements", SyntaxKind::ImplementsClause),
                ));
            }
            self.expect_semicolon();
        } else if self.kind() == TokenKind::LBrace {
            ch.push(SyntaxElement::Node(self.parse_member_list(owner_name)));
        } else {
            self.diagnostics.push(ParseDiagnostic::error(
                self.prev_end_span(),
                "DART_EXPECTED_BODY",
                "Expected '{' for class body",
            ));
        }
        self.make_node(SyntaxKind::ClassDecl, start, ch)
    }

    fn parse_mixin_decl(&mut self, start: usize, mut ch: Vec<SyntaxElement>) -> SyntaxNode {
        ch.push(SyntaxElement::Token(self.bump())); // mixin
        let owner_name = if self.kind() == TokenKind::Ident {
            let tok = self.bump();
            ch.push(SyntaxElement::Token(tok));
            Some(self.text(tok))
        } else {
            self.diagnostics.push(ParseDiagnostic::error(
                self.prev_end_span(),
                "DART_EXPECTED_IDENT",
                "Expected mixin name",
            ));
            None
        };
        if self.kind() == TokenKind::Lt {
            ch.push(SyntaxElement::Node(self.parse_type_param_list()));
        }
        if self.is_kw("on") {
            ch.push(SyntaxElement::Node(self.parse_type_list_clause("on", SyntaxKind::OnClause)));
        }
        if self.is_kw("implements") {
            ch.push(SyntaxElement::Node(
                self.parse_type_list_clause("implements", SyntaxKind::ImplementsClause),
            ));
        }
        if self.kind() == TokenKind::LBrace {
            ch.push(SyntaxElement::Node(self.parse_member_list(owner_name)));
        } else {
            self.diagnostics.push(ParseDiagnostic::error(
                self.prev_end_span(),
                "DART_EXPECTED_BODY",
                "Expected '{' for mixin body",
            ));
        }
        self.make_node(SyntaxKind::MixinDecl, start, ch)
    }

    fn parse_enum_decl(&mut self, start: usize, mut ch: Vec<SyntaxElement>) -> SyntaxNode {
        ch.push(SyntaxElement::Token(self.bump())); // enum
        let owner_name = if self.kind() == TokenKind::Ident {
            let tok = self.bump();
            ch.push(SyntaxElement::Token(tok));
            Some(self.text(tok))
        } else {
            self.diagnostics.push(ParseDiagnostic::error(
                self.prev_end_span(),
                "DART_EXPECTED_IDENT",
                "Expected enum name",
            ));
            None
        };
        if self.kind() == TokenKind::Lt {
            ch.push(SyntaxElement::Node(self.parse_type_param_list()));
        }
        if self.is_kw("with") {
            ch.push(SyntaxElement::Node(self.parse_type_list_clause("with", SyntaxKind::WithClause)));
        }
        if self.is_kw("implements") {
            ch.push(SyntaxElement::Node(
                self.parse_type_list_clause("implements", SyntaxKind::ImplementsClause),
            ));
        }
        if let Some(lb) = self.eat(TokenKind::LBrace) {
            ch.push(SyntaxElement::Token(lb));
            // Enum constants until ';' or '}'
            while !self.at_eof() && !matches!(self.kind(), TokenKind::RBrace | TokenKind::Semicolon) {
                let before = self.pos;
                let estart = self.current().span.start;
                let mut ech = self.parse_annotations();
                if self.kind() == TokenKind::Ident {
                    ech.push(SyntaxElement::Token(self.bump()));
                }
                if self.kind() == TokenKind::Lt && self.looks_like_type_args() {
                    ech.push(SyntaxElement::Node(self.parse_type_arg_list()));
                }
                if self.kind() == TokenKind::Dot {
                    ech.push(SyntaxElement::Token(self.bump()));
                    if self.kind() == TokenKind::Ident {
                        ech.push(SyntaxElement::Token(self.bump()));
                    }
                }
                if self.kind() == TokenKind::LParen {
                    ech.push(SyntaxElement::Node(self.parse_arg_list()));
                }
                if !ech.is_empty() {
                    ch.push(SyntaxElement::Node(
                        self.make_node(SyntaxKind::EnumConstant, estart, ech),
                    ));
                }
                if self.eat(TokenKind::Comma).is_none() {
                    break;
                }
                if self.pos == before {
                    self.bump();
                }
            }
            if let Some(semi) = self.eat(TokenKind::Semicolon) {
                ch.push(SyntaxElement::Token(semi));
                while !self.at_eof() && self.kind() != TokenKind::RBrace {
                    let before = self.pos;
                    ch.push(SyntaxElement::Node(self.parse_class_member(owner_name)));
                    if self.pos == before {
                        ch.push(SyntaxElement::Token(self.bump()));
                    }
                }
            }
            if let Some(rb) = self.expect(TokenKind::RBrace, "DART_MISSING_BRACE", "Expected '}'") {
                ch.push(SyntaxElement::Token(rb));
            }
        } else {
            self.diagnostics.push(ParseDiagnostic::error(
                self.prev_end_span(),
                "DART_EXPECTED_BODY",
                "Expected '{' for enum body",
            ));
        }
        self.make_node(SyntaxKind::EnumDecl, start, ch)
    }

    fn parse_extension_decl(&mut self, start: usize, mut ch: Vec<SyntaxElement>) -> SyntaxNode {
        ch.push(SyntaxElement::Token(self.bump())); // extension
        let owner_name = if self.kind() == TokenKind::Ident && !self.is_kw("on") {
            let tok = self.bump();
            ch.push(SyntaxElement::Token(tok));
            Some(self.text(tok))
        } else {
            None
        };
        if self.kind() == TokenKind::Lt {
            ch.push(SyntaxElement::Node(self.parse_type_param_list()));
        }
        if self.is_kw("on") {
            ch.push(SyntaxElement::Token(self.bump()));
            ch.push(SyntaxElement::Node(self.parse_type_ref()));
        }
        if self.kind() == TokenKind::LBrace {
            ch.push(SyntaxElement::Node(self.parse_member_list(owner_name)));
        } else {
            self.diagnostics.push(ParseDiagnostic::error(
                self.prev_end_span(),
                "DART_EXPECTED_BODY",
                "Expected '{' for extension body",
            ));
        }
        self.make_node(SyntaxKind::ExtensionDecl, start, ch)
    }

    fn parse_extension_type_decl(&mut self, start: usize, mut ch: Vec<SyntaxElement>) -> SyntaxNode {
        ch.push(SyntaxElement::Token(self.bump())); // extension
        if let Some(t) = self.eat_kw("type") {
            ch.push(SyntaxElement::Token(t));
        }
        if let Some(c) = self.eat_kw("const") {
            ch.push(SyntaxElement::Token(c));
        }
        let owner_name = if self.kind() == TokenKind::Ident {
            let tok = self.bump();
            ch.push(SyntaxElement::Token(tok));
            Some(self.text(tok))
        } else {
            None
        };
        if self.kind() == TokenKind::Lt {
            ch.push(SyntaxElement::Node(self.parse_type_param_list()));
        }
        if self.kind() == TokenKind::Dot {
            ch.push(SyntaxElement::Token(self.bump()));
            if self.kind() == TokenKind::Ident {
                ch.push(SyntaxElement::Token(self.bump()));
            }
        }
        if self.kind() == TokenKind::LParen {
            ch.push(SyntaxElement::Node(self.parse_param_list()));
        }
        if self.is_kw("implements") {
            ch.push(SyntaxElement::Node(
                self.parse_type_list_clause("implements", SyntaxKind::ImplementsClause),
            ));
        }
        if self.kind() == TokenKind::LBrace {
            ch.push(SyntaxElement::Node(self.parse_member_list(owner_name)));
        } else {
            let _ = self.eat(TokenKind::Semicolon);
        }
        self.make_node(SyntaxKind::ExtensionTypeDecl, start, ch)
    }

    fn parse_typedef_decl(&mut self, start: usize, mut ch: Vec<SyntaxElement>) -> SyntaxNode {
        ch.push(SyntaxElement::Token(self.bump())); // typedef
        // Legacy function typedef: `typedef int Comparator<T>(T a, T b);`
        if self.peek(1).kind != TokenKind::Eq
            && self.peek(1).kind != TokenKind::Lt
            && self.starts_type_then_name()
        {
            ch.push(SyntaxElement::Node(self.parse_type_ref()));
        }
        if self.kind() == TokenKind::Ident {
            ch.push(SyntaxElement::Token(self.bump()));
        }
        if self.kind() == TokenKind::Lt {
            ch.push(SyntaxElement::Node(self.parse_type_param_list()));
        }
        if let Some(eq) = self.eat(TokenKind::Eq) {
            ch.push(SyntaxElement::Token(eq));
            ch.push(SyntaxElement::Node(self.parse_type_ref()));
        } else if self.kind() == TokenKind::LParen {
            ch.push(SyntaxElement::Node(self.parse_param_list()));
        }
        self.expect_semicolon();
        self.make_node(SyntaxKind::TypedefDecl, start, ch)
    }

    fn parse_super_clause(&mut self) -> SyntaxNode {
        let start = self.current().span.start;
        let ch = vec![
            SyntaxElement::Token(self.bump()), // extends
            SyntaxElement::Node(self.parse_type_ref()),
        ];
        self.make_node(SyntaxKind::SuperClause, start, ch)
    }

    fn parse_type_list_clause(&mut self, _kw: &str, kind: SyntaxKind) -> SyntaxNode {
        let start = self.current().span.start;
        let mut ch = vec![SyntaxElement::Token(self.bump())];
        loop {
            ch.push(SyntaxElement::Node(self.parse_type_ref()));
            if let Some(comma) = self.eat(TokenKind::Comma) {
                ch.push(SyntaxElement::Token(comma));
            } else {
                break;
            }
        }
        self.make_node(kind, start, ch)
    }

    fn parse_member_list(&mut self, owner_name: Option<&'a str>) -> SyntaxNode {
        let start = self.current().span.start;
        let mut ch = Vec::new();
        if let Some(lb) = self.eat(TokenKind::LBrace) {
            ch.push(SyntaxElement::Token(lb));
        }
        while !self.at_eof() && self.kind() != TokenKind::RBrace {
            let before = self.pos;
            ch.push(SyntaxElement::Node(self.parse_class_member(owner_name)));
            if self.pos == before {
                let bad = self.bump();
                self.diagnostics.push(ParseDiagnostic::error(
                    bad.span,
                    "DART_UNEXPECTED_MEMBER",
                    format!("Unexpected token '{}' in class body", self.text(bad)),
                ));
                ch.push(SyntaxElement::Node(SyntaxNode::new(
                    SyntaxKind::Error,
                    bad.span,
                    vec![SyntaxElement::Token(bad)],
                )));
            }
        }
        if let Some(rb) = self.expect(TokenKind::RBrace, "DART_MISSING_BRACE", "Expected '}'") {
            ch.push(SyntaxElement::Token(rb));
        }
        self.make_node(SyntaxKind::MemberList, start, ch)
    }

    fn parse_class_member(&mut self, owner_name: Option<&'a str>) -> SyntaxNode {
        let start = self.current().span.start;
        let mut ch = self.parse_annotations();

        // Member modifiers
        let mut is_factory = false;
        let mut is_const = false;
        while self.current().kind == TokenKind::Ident {
            let w = self.text(self.current());
            match w {
                "static" | "external" | "covariant" | "late" | "abstract" => {
                    ch.push(SyntaxElement::Token(self.bump()));
                }
                "factory" => {
                    is_factory = true;
                    ch.push(SyntaxElement::Token(self.bump()));
                }
                "const" => {
                    is_const = true;
                    ch.push(SyntaxElement::Token(self.bump()));
                    if !self.is_kw("factory") {
                        break;
                    }
                }
                "final" | "var" => break,
                _ => break,
            }
        }

        // Constructor: `ClassName(...)` or `ClassName.named(...)` or `factory ...`
        let is_ctor = is_factory
            || (owner_name.is_some()
                && self.kind() == TokenKind::Ident
                && Some(self.text(self.current())) == owner_name
                && matches!(self.peek(1).kind, TokenKind::LParen | TokenKind::Dot));
        if is_ctor && (!is_const || matches!(self.peek(1).kind, TokenKind::LParen | TokenKind::Dot)) {
            return self.parse_constructor_decl(start, ch);
        }

        self.parse_function_or_var_decl(start, ch, true)
    }

    fn parse_constructor_decl(&mut self, start: usize, mut ch: Vec<SyntaxElement>) -> SyntaxNode {
        if self.kind() == TokenKind::Ident {
            ch.push(SyntaxElement::Token(self.bump()));
        }
        if let Some(dot) = self.eat(TokenKind::Dot) {
            ch.push(SyntaxElement::Token(dot));
            if self.kind() == TokenKind::Ident || self.is_kw("new") {
                ch.push(SyntaxElement::Token(self.bump()));
            }
        }
        if self.kind() == TokenKind::LParen {
            ch.push(SyntaxElement::Node(self.parse_param_list()));
        }
        if self.eat(TokenKind::Colon).is_some() {
            ch.push(SyntaxElement::Node(self.parse_initializer_list()));
        }
        if let Some(eq) = self.eat(TokenKind::Eq) {
            // Redirecting factory constructor: `factory A() = B;`
            ch.push(SyntaxElement::Token(eq));
            ch.push(SyntaxElement::Node(self.parse_type_ref()));
            if let Some(dot) = self.eat(TokenKind::Dot) {
                ch.push(SyntaxElement::Token(dot));
                if self.kind() == TokenKind::Ident {
                    ch.push(SyntaxElement::Token(self.bump()));
                }
            }
            self.expect_semicolon();
        } else {
            self.parse_function_body(&mut ch);
        }
        self.make_node(SyntaxKind::ConstructorDecl, start, ch)
    }

    fn parse_initializer_list(&mut self) -> SyntaxNode {
        let start = self.current().span.start;
        let mut ch = Vec::new();
        loop {
            let before = self.pos;
            ch.push(SyntaxElement::Node(self.parse_expr()));
            if let Some(comma) = self.eat(TokenKind::Comma) {
                ch.push(SyntaxElement::Token(comma));
            } else {
                break;
            }
            if self.pos == before {
                break;
            }
        }
        self.make_node(SyntaxKind::InitializerList, start, ch)
    }

    fn parse_function_or_var_decl(
        &mut self,
        start: usize,
        mut ch: Vec<SyntaxElement>,
        is_member: bool,
    ) -> SyntaxNode {
        // Optional qualifiers (`external`, `late`, `final`, `const`, `var`, `covariant`)
        while self.current().kind == TokenKind::Ident {
            let w = self.text(self.current());
            if matches!(w, "external" | "late" | "final" | "const" | "var" | "covariant" | "static") {
                ch.push(SyntaxElement::Token(self.bump()));
            } else {
                break;
            }
        }

        // Getter / setter / operator
        if self.is_kw("get") && self.peek(1).kind == TokenKind::Ident {
            ch.push(SyntaxElement::Token(self.bump()));
            ch.push(SyntaxElement::Token(self.bump()));
            self.parse_function_body(&mut ch);
            return self.make_node(SyntaxKind::GetterDecl, start, ch);
        }
        if self.is_kw("set") && self.peek(1).kind == TokenKind::Ident {
            ch.push(SyntaxElement::Token(self.bump()));
            ch.push(SyntaxElement::Token(self.bump()));
            if self.kind() == TokenKind::LParen {
                ch.push(SyntaxElement::Node(self.parse_param_list()));
            }
            self.parse_function_body(&mut ch);
            return self.make_node(SyntaxKind::SetterDecl, start, ch);
        }
        if self.is_kw("operator") {
            return self.parse_operator_method(start, ch);
        }

        // Handle bare incomplete member like `final String name =` cleanly.
        if self.starts_type_then_name() {
            ch.push(SyntaxElement::Node(self.parse_type_ref()));
            // Check getter/setter/operator after return type
            if self.is_kw("get") && self.peek(1).kind == TokenKind::Ident {
                ch.push(SyntaxElement::Token(self.bump()));
                ch.push(SyntaxElement::Token(self.bump()));
                self.parse_function_body(&mut ch);
                return self.make_node(SyntaxKind::GetterDecl, start, ch);
            }
            if self.is_kw("set") && self.peek(1).kind == TokenKind::Ident {
                ch.push(SyntaxElement::Token(self.bump()));
                ch.push(SyntaxElement::Token(self.bump()));
                if self.kind() == TokenKind::LParen {
                    ch.push(SyntaxElement::Node(self.parse_param_list()));
                }
                self.parse_function_body(&mut ch);
                return self.make_node(SyntaxKind::SetterDecl, start, ch);
            }
            if self.is_kw("operator") {
                return self.parse_operator_method(start, ch);
            }
        }

        if self.kind() == TokenKind::Ident {
            ch.push(SyntaxElement::Token(self.bump()));
        } else {
            self.diagnostics.push(ParseDiagnostic::error(
                self.current().span,
                "DART_EXPECTED_DECL",
                "Expected declaration name",
            ));
            let bad = self.bump();
            ch.push(SyntaxElement::Token(bad));
            return self.make_node(SyntaxKind::Error, start, ch);
        }

        // Generic function/method type params
        if self.kind() == TokenKind::Lt {
            ch.push(SyntaxElement::Node(self.parse_type_param_list()));
        }

        // Function / method parameter list
        if self.kind() == TokenKind::LParen {
            ch.push(SyntaxElement::Node(self.parse_param_list()));
            self.parse_function_body(&mut ch);
            let kind = if is_member {
                SyntaxKind::MethodDecl
            } else {
                SyntaxKind::FunctionDecl
            };
            return self.make_node(kind, start, ch);
        }

        // Variable / field declaration (supports comma-separated declarators)
        loop {
            if let Some(eq) = self.eat(TokenKind::Eq) {
                ch.push(SyntaxElement::Token(eq));
                if self.at_eof() || self.kind() == TokenKind::Semicolon || self.kind() == TokenKind::RBrace {
                    self.diagnostics.push(ParseDiagnostic::error(
                        self.prev_end_span(),
                        "DART_EXPECTED_EXPR",
                        "Expected initializer expression after '='",
                    ));
                } else {
                    ch.push(SyntaxElement::Node(self.parse_expr()));
                }
            }
            if let Some(comma) = self.eat(TokenKind::Comma) {
                ch.push(SyntaxElement::Token(comma));
                if self.kind() == TokenKind::Ident {
                    ch.push(SyntaxElement::Token(self.bump()));
                } else {
                    break;
                }
            } else {
                break;
            }
        }
        self.expect_semicolon();
        let kind = if is_member {
            SyntaxKind::FieldDecl
        } else {
            SyntaxKind::VariableDecl
        };
        self.make_node(kind, start, ch)
    }

    fn parse_operator_method(&mut self, start: usize, mut ch: Vec<SyntaxElement>) -> SyntaxNode {
        ch.push(SyntaxElement::Token(self.bump())); // operator
        if self.kind() == TokenKind::LBracket {
            ch.push(SyntaxElement::Token(self.bump()));
            if let Some(rb) = self.eat(TokenKind::RBracket) {
                ch.push(SyntaxElement::Token(rb));
            }
            if let Some(eq) = self.eat(TokenKind::Eq) {
                ch.push(SyntaxElement::Token(eq));
            }
        } else if let Some(len) = self.adjacent_shift_op_len() {
            for _ in 0..len {
                ch.push(SyntaxElement::Token(self.bump()));
            }
        } else if !self.at_eof() {
            ch.push(SyntaxElement::Token(self.bump()));
        }
        if self.kind() == TokenKind::LParen {
            ch.push(SyntaxElement::Node(self.parse_param_list()));
        }
        self.parse_function_body(&mut ch);
        self.make_node(SyntaxKind::MethodDecl, start, ch)
    }

    fn parse_function_body(&mut self, ch: &mut Vec<SyntaxElement>) {
        // Optional async / async* / sync*
        if self.is_kw("async") || self.is_kw("sync") {
            ch.push(SyntaxElement::Token(self.bump()));
            if let Some(star) = self.eat(TokenKind::Star) {
                ch.push(SyntaxElement::Token(star));
            }
        }
        if let Some(arrow) = self.eat(TokenKind::Arrow) {
            ch.push(SyntaxElement::Token(arrow));
            if self.at_eof() || self.kind() == TokenKind::Semicolon {
                self.diagnostics.push(ParseDiagnostic::error(
                    self.prev_end_span(),
                    "DART_EXPECTED_EXPR",
                    "Expected expression after '=>'",
                ));
            } else {
                ch.push(SyntaxElement::Node(self.parse_expr()));
            }
            self.expect_semicolon();
        } else if self.kind() == TokenKind::LBrace {
            ch.push(SyntaxElement::Node(self.parse_block()));
        } else if let Some(semi) = self.eat(TokenKind::Semicolon) {
            ch.push(SyntaxElement::Token(semi));
        } else {
            self.diagnostics.push(ParseDiagnostic::error(
                self.prev_end_span(),
                "DART_EXPECTED_BODY",
                "Expected function body ('{', '=>', or ';')",
            ));
        }
    }

    // ------------------------------------------------------------ Types

    /// Heuristic: does the current position begin with a type reference followed
    /// by a declaration identifier / `get` / `set` / `operator`?
    fn starts_type_then_name(&self) -> bool {
        if self.current().kind == TokenKind::Ident
            && matches!(
                self.text(self.current()),
                "await"
                    | "yield"
                    | "return"
                    | "throw"
                    | "rethrow"
                    | "new"
                    | "this"
                    | "super"
                    | "true"
                    | "false"
                    | "null"
            )
        {
            return false;
        }
        let save = self.pos;
        if let Some(after) = self.skip_type_ref(save) {
            let next = self.tokens.get(after).copied();
            if let Some(t) = next {
                if t.kind == TokenKind::Ident {
                    let w = self.text(t);
                    return !matches!(w, "if" | "for" | "while" | "return");
                }
            }
        }
        false
    }

    fn skip_type_ref(&self, mut i: usize) -> Option<usize> {
        let tok = *self.tokens.get(i)?;
        match tok.kind {
            TokenKind::Ident => {
                i += 1;
                // Qualified type: `pkg.Type` (never cross a newline into a keyword).
                while self.tokens.get(i).map(|t| t.kind) == Some(TokenKind::Dot) {
                    let dot = self.tokens[i];
                    if let Some(next) = self.tokens.get(i + 1) {
                        if next.kind == TokenKind::Ident
                            && !matches!(
                                self.text(*next),
                                "final" | "var" | "const" | "late" | "return" | "if" | "for" | "while" | "switch" | "try" | "class" | "void"
                            )
                            && !self.src[dot.span.end..next.span.start.min(self.src.len())].contains('\n')
                        {
                            i += 2;
                            continue;
                        }
                    }
                    break;
                }
                // Optional type args `<...>`
                if self.tokens.get(i).map(|t| t.kind) == Some(TokenKind::Lt) {
                    i = self.skip_balanced_angles(i)?;
                }
                // Optional nullability `?`
                if self.tokens.get(i).map(|t| t.kind) == Some(TokenKind::Question) {
                    i += 1;
                }
                // Optional `Function(...)` suffix
                while self
                    .tokens
                    .get(i)
                    .is_some_and(|t| t.kind == TokenKind::Ident && self.text(*t) == "Function")
                {
                    i += 1;
                    if self.tokens.get(i).map(|t| t.kind) == Some(TokenKind::Lt) {
                        i = self.skip_balanced_angles(i)?;
                    }
                    if self.tokens.get(i).map(|t| t.kind) == Some(TokenKind::LParen) {
                        i = self.skip_balanced_group(i, TokenKind::LParen, TokenKind::RParen)?;
                    }
                    if self.tokens.get(i).map(|t| t.kind) == Some(TokenKind::Question) {
                        i += 1;
                    }
                }
                Some(i)
            }
            TokenKind::LParen => {
                // Record type: `(int, {String name})?`
                let mut j = self.skip_balanced_group(i, TokenKind::LParen, TokenKind::RParen)?;
                if self.tokens.get(j).map(|t| t.kind) == Some(TokenKind::Question) {
                    j += 1;
                }
                Some(j)
            }
            _ => None,
        }
    }

    fn skip_balanced_angles(&self, start: usize) -> Option<usize> {
        let mut i = start;
        let mut angle_depth = 0usize;
        let mut paren_depth = 0usize;
        while let Some(tok) = self.tokens.get(i) {
            match tok.kind {
                TokenKind::Lt => angle_depth += 1,
                TokenKind::Gt => {
                    angle_depth = angle_depth.checked_sub(1)?;
                    if angle_depth == 0 {
                        return Some(i + 1);
                    }
                }
                TokenKind::LParen => paren_depth += 1,
                TokenKind::RParen => {
                    paren_depth = paren_depth.checked_sub(1)?;
                }
                // Allow `{...}` inside `(...)` for named record types like `Future<({int a, String b})>`.
                TokenKind::LBrace | TokenKind::RBrace if paren_depth > 0 => {}
                TokenKind::Ident
                | TokenKind::Dot
                | TokenKind::Comma
                | TokenKind::Question
                | TokenKind::Colon => {}
                _ => return None,
            }
            i += 1;
        }
        None
    }

    fn skip_balanced_group(&self, start: usize, open: TokenKind, close: TokenKind) -> Option<usize> {
        let mut i = start;
        let mut depth = 0usize;
        while let Some(tok) = self.tokens.get(i) {
            if tok.kind == open {
                depth += 1;
            } else if tok.kind == close {
                depth = depth.checked_sub(1)?;
                if depth == 0 {
                    return Some(i + 1);
                }
            } else if tok.kind == TokenKind::Eof {
                return None;
            }
            i += 1;
        }
        None
    }

    fn looks_like_type_args(&self) -> bool {
        if self.kind() != TokenKind::Lt {
            return false;
        }
        let Some(end) = self.skip_balanced_angles(self.pos) else {
            return false;
        };
        let next = self.tokens.get(end);
        matches!(
            next.map(|t| t.kind),
            Some(
                TokenKind::LParen
                    | TokenKind::LBracket
                    | TokenKind::LBrace
                    | TokenKind::Dot
                    | TokenKind::Semicolon
                    | TokenKind::Comma
                    | TokenKind::RParen
                    | TokenKind::RBracket
                    | TokenKind::RBrace
                    | TokenKind::Gt
                    | TokenKind::Question
                    | TokenKind::Eq
                    | TokenKind::EqEq
                    | TokenKind::BangEq
                    | TokenKind::Colon
            )
        ) || next.is_some_and(|t| {
            t.kind == TokenKind::Ident && matches!(self.text(*t), "is" | "as")
        })
    }

    fn parse_type_param_list(&mut self) -> SyntaxNode {
        let start = self.current().span.start;
        let mut ch = Vec::new();
        if let Some(lt) = self.eat(TokenKind::Lt) {
            ch.push(SyntaxElement::Token(lt));
        }
        while !self.at_eof() && self.kind() != TokenKind::Gt {
            let before = self.pos;
            let pstart = self.current().span.start;
            let mut pch = self.parse_annotations();
            if self.kind() == TokenKind::Ident {
                pch.push(SyntaxElement::Token(self.bump()));
            }
            if let Some(ext) = self.eat_kw("extends") {
                pch.push(SyntaxElement::Token(ext));
                pch.push(SyntaxElement::Node(self.parse_type_ref()));
            }
            ch.push(SyntaxElement::Node(
                self.make_node(SyntaxKind::TypeParam, pstart, pch),
            ));
            if self.eat(TokenKind::Comma).is_none() {
                break;
            }
            if self.pos == before {
                break;
            }
        }
        if let Some(gt) = self.expect(TokenKind::Gt, "DART_MISSING_ANGLE", "Expected '>'") {
            ch.push(SyntaxElement::Token(gt));
        }
        self.make_node(SyntaxKind::TypeParamList, start, ch)
    }

    fn parse_type_arg_list(&mut self) -> SyntaxNode {
        let start = self.current().span.start;
        let mut ch = Vec::new();
        if let Some(lt) = self.eat(TokenKind::Lt) {
            ch.push(SyntaxElement::Token(lt));
        }
        while !self.at_eof() && self.kind() != TokenKind::Gt {
            let before = self.pos;
            ch.push(SyntaxElement::Node(self.parse_type_ref()));
            if let Some(comma) = self.eat(TokenKind::Comma) {
                ch.push(SyntaxElement::Token(comma));
            } else {
                break;
            }
            if self.pos == before {
                break;
            }
        }
        if let Some(gt) = self.expect(TokenKind::Gt, "DART_MISSING_ANGLE", "Expected '>'") {
            ch.push(SyntaxElement::Token(gt));
        }
        self.make_node(SyntaxKind::TypeArgList, start, ch)
    }

    fn parse_type_ref(&mut self) -> SyntaxNode {
        let start = self.current().span.start;
        if !self.guard_depth() {
            let tok = self.bump();
            return self.make_node(SyntaxKind::Error, start, vec![SyntaxElement::Token(tok)]);
        }
        let mut ch = Vec::new();
        if self.kind() == TokenKind::LParen {
            ch.push(SyntaxElement::Node(self.parse_balanced_parens()));
            if let Some(q) = self.eat(TokenKind::Question) {
                ch.push(SyntaxElement::Token(q));
            }
            self.depth -= 1;
            return self.make_node(SyntaxKind::RecordType, start, ch);
        }
        if self.kind() == TokenKind::Ident {
            ch.push(SyntaxElement::Token(self.bump()));
            while self.kind() == TokenKind::Dot {
                ch.push(SyntaxElement::Token(self.bump()));
                if self.kind() == TokenKind::Ident {
                    ch.push(SyntaxElement::Token(self.bump()));
                } else {
                    break;
                }
            }
        } else {
            self.diagnostics.push(ParseDiagnostic::error(
                self.current().span,
                "DART_EXPECTED_TYPE",
                "Expected type name",
            ));
        }
        if self.kind() == TokenKind::Lt {
            ch.push(SyntaxElement::Node(self.parse_type_arg_list()));
        }
        if let Some(q) = self.eat(TokenKind::Question) {
            ch.push(SyntaxElement::Token(q));
        }
        // Untyped `Function<T>(...)` type (e.g. `typedef Fn = Function(int x);`).
        let base_is_function = ch
            .first()
            .and_then(SyntaxElement::as_token)
            .is_some_and(|t| t.kind == TokenKind::Ident && self.text(*t) == "Function");
        if base_is_function && matches!(self.kind(), TokenKind::Lt | TokenKind::LParen) {
            if self.kind() == TokenKind::Lt {
                ch.push(SyntaxElement::Node(self.parse_type_param_list()));
            }
            if self.kind() == TokenKind::LParen {
                ch.push(SyntaxElement::Node(self.parse_param_list()));
            }
            if let Some(q) = self.eat(TokenKind::Question) {
                ch.push(SyntaxElement::Token(q));
            }
        }
        while self.is_kw("Function") {
            ch.push(SyntaxElement::Token(self.bump()));
            if self.kind() == TokenKind::Lt {
                ch.push(SyntaxElement::Node(self.parse_type_param_list()));
            }
            if self.kind() == TokenKind::LParen {
                ch.push(SyntaxElement::Node(self.parse_param_list()));
            }
            if let Some(q) = self.eat(TokenKind::Question) {
                ch.push(SyntaxElement::Token(q));
            }
        }
        self.depth -= 1;
        self.make_node(SyntaxKind::TypeRef, start, ch)
    }

    // ------------------------------------------------------------ Parameters

    fn parse_param_list(&mut self) -> SyntaxNode {
        let start = self.current().span.start;
        if !self.guard_depth() {
            let tok = self.bump();
            return self.make_node(SyntaxKind::Error, start, vec![SyntaxElement::Token(tok)]);
        }
        let mut ch = Vec::new();
        if let Some(lp) = self.eat(TokenKind::LParen) {
            ch.push(SyntaxElement::Token(lp));
        }
        while !self.at_eof() && self.kind() != TokenKind::RParen {
            let before = self.pos;
            if matches!(self.kind(), TokenKind::LBrace | TokenKind::LBracket) {
                let open = self.bump();
                let close_kind = if open.kind == TokenKind::LBrace {
                    TokenKind::RBrace
                } else {
                    TokenKind::RBracket
                };
                ch.push(SyntaxElement::Token(open));
                while !self.at_eof() && self.kind() != close_kind && self.kind() != TokenKind::RParen {
                    let ibefore = self.pos;
                    ch.push(SyntaxElement::Node(self.parse_param()));
                    if self.eat(TokenKind::Comma).is_none() {
                        break;
                    }
                    if self.pos == ibefore {
                        self.bump();
                    }
                }
                if let Some(cl) = self.expect(
                    close_kind,
                    "DART_MISSING_DELIM",
                    if close_kind == TokenKind::RBrace {
                        "Expected '}'"
                    } else {
                        "Expected ']'"
                    },
                ) {
                    ch.push(SyntaxElement::Token(cl));
                }
                break;
            }
            ch.push(SyntaxElement::Node(self.parse_param()));
            if let Some(comma) = self.eat(TokenKind::Comma) {
                ch.push(SyntaxElement::Token(comma));
            } else {
                break;
            }
            if self.pos == before {
                break;
            }
        }
        if let Some(rp) = self.expect(TokenKind::RParen, "DART_MISSING_PAREN", "Expected ')'") {
            ch.push(SyntaxElement::Token(rp));
        }
        self.depth -= 1;
        self.make_node(SyntaxKind::ParamList, start, ch)
    }

    fn parse_param(&mut self) -> SyntaxNode {
        let start = self.current().span.start;
        let mut ch = self.parse_annotations();
        while self.current().kind == TokenKind::Ident
            && matches!(
                self.text(self.current()),
                "required" | "covariant" | "final" | "const" | "var"
            )
        {
            ch.push(SyntaxElement::Token(self.bump()));
        }
        // `this.x` / `super.x` initializing formal
        if (self.is_kw("this") || self.is_kw("super")) && self.peek(1).kind == TokenKind::Dot {
            ch.push(SyntaxElement::Token(self.bump()));
            ch.push(SyntaxElement::Token(self.bump()));
            if self.kind() == TokenKind::Ident {
                ch.push(SyntaxElement::Token(self.bump()));
            }
        } else if self.starts_type_then_name() {
            ch.push(SyntaxElement::Node(self.parse_type_ref()));
            if self.kind() == TokenKind::Ident {
                ch.push(SyntaxElement::Token(self.bump()));
            }
        } else if self.kind() == TokenKind::Ident {
            ch.push(SyntaxElement::Token(self.bump()));
        }
        // Optional generic type params + function-typed parameter suffix: `void cb<T>(T x)`
        if self.kind() == TokenKind::Lt && self.looks_like_type_args() {
            ch.push(SyntaxElement::Node(self.parse_type_param_list()));
        }
        if self.kind() == TokenKind::LParen {
            ch.push(SyntaxElement::Node(self.parse_param_list()));
        }
        // Optional default value `= expr` or `: expr`
        if matches!(self.kind(), TokenKind::Eq | TokenKind::Colon) {
            ch.push(SyntaxElement::Token(self.bump()));
            ch.push(SyntaxElement::Node(self.parse_expr()));
        }
        self.make_node(SyntaxKind::Param, start, ch)
    }

    // ------------------------------------------------------------ Statements

    fn parse_block(&mut self) -> SyntaxNode {
        let start = self.current().span.start;
        if !self.guard_depth() {
            let tok = self.bump();
            return self.make_node(SyntaxKind::Error, start, vec![SyntaxElement::Token(tok)]);
        }
        let mut ch = Vec::new();
        if let Some(lb) = self.eat(TokenKind::LBrace) {
            ch.push(SyntaxElement::Token(lb));
        }
        while !self.at_eof() && self.kind() != TokenKind::RBrace {
            let before = self.pos;
            ch.push(SyntaxElement::Node(self.parse_statement()));
            if self.pos == before {
                let bad = self.bump();
                ch.push(SyntaxElement::Node(SyntaxNode::new(
                    SyntaxKind::Error,
                    bad.span,
                    vec![SyntaxElement::Token(bad)],
                )));
            }
        }
        if let Some(rb) = self.expect(TokenKind::RBrace, "DART_MISSING_BRACE", "Expected '}'") {
            ch.push(SyntaxElement::Token(rb));
        }
        self.depth -= 1;
        self.make_node(SyntaxKind::Block, start, ch)
    }

    fn parse_statement(&mut self) -> SyntaxNode {
        let start = self.current().span.start;
        if !self.guard_depth() {
            let tok = self.bump();
            return self.make_node(SyntaxKind::Error, start, vec![SyntaxElement::Token(tok)]);
        }
        let node = self.parse_statement_inner(start);
        self.depth -= 1;
        node
    }

    fn parse_statement_inner(&mut self, start: usize) -> SyntaxNode {
        match self.kind() {
            TokenKind::LBrace => return self.parse_block(),
            TokenKind::Semicolon => {
                let s = self.bump();
                return self.make_node(SyntaxKind::EmptyStmt, start, vec![SyntaxElement::Token(s)]);
            }
            TokenKind::LParen if self.starts_type_then_name() => {
                return self.parse_local_var_decl();
            }
            TokenKind::Ident => match self.text(self.current()) {
                "if" => return self.parse_if_stmt(),
                "for" => return self.parse_for_stmt(),
                "await" if self.peek_kw(1, "for") => return self.parse_for_stmt(),
                "while" => return self.parse_while_stmt(),
                "do" => return self.parse_do_while_stmt(),
                "switch" => return self.parse_switch_stmt(),
                "try" => return self.parse_try_stmt(),
                "return" => return self.parse_return_stmt(),
                "throw" | "rethrow" => {
                    let mut ch = vec![SyntaxElement::Token(self.bump())];
                    if self.kind() != TokenKind::Semicolon && !self.at_eof() {
                        ch.push(SyntaxElement::Node(self.parse_expr()));
                    }
                    self.expect_semicolon();
                    return self.make_node(SyntaxKind::ThrowStmt, start, ch);
                }
                "break" | "continue" => {
                    let kind = if self.is_kw("break") {
                        SyntaxKind::BreakStmt
                    } else {
                        SyntaxKind::ContinueStmt
                    };
                    let mut ch = vec![SyntaxElement::Token(self.bump())];
                    if self.kind() == TokenKind::Ident {
                        ch.push(SyntaxElement::Token(self.bump()));
                    }
                    self.expect_semicolon();
                    return self.make_node(kind, start, ch);
                }
                "assert" => {
                    let mut ch = vec![SyntaxElement::Token(self.bump())];
                    if self.kind() == TokenKind::LParen {
                        ch.push(SyntaxElement::Node(self.parse_arg_list()));
                    }
                    self.expect_semicolon();
                    return self.make_node(SyntaxKind::AssertStmt, start, ch);
                }
                "yield" => {
                    let mut ch = vec![SyntaxElement::Token(self.bump())];
                    if let Some(star) = self.eat(TokenKind::Star) {
                        ch.push(SyntaxElement::Token(star));
                    }
                    ch.push(SyntaxElement::Node(self.parse_expr()));
                    self.expect_semicolon();
                    return self.make_node(SyntaxKind::YieldStmt, start, ch);
                }
                "late" | "final" | "const" | "var" => {
                    return self.parse_local_var_decl();
                }
                _ => {
                    // Labeled statement `label: stmt`
                    if self.peek(1).kind == TokenKind::Colon {
                        let ch = vec![
                            SyntaxElement::Token(self.bump()),
                            SyntaxElement::Token(self.bump()),
                            SyntaxElement::Node(self.parse_statement()),
                        ];
                        return self.make_node(SyntaxKind::LabeledStmt, start, ch);
                    }
                    if self.starts_type_then_name() {
                        // Local function declaration vs local variable declaration.
                        if let Some(after_ty) = self.skip_type_ref(self.pos) {
                            let mut probe = after_ty + 1;
                            if self.tokens.get(probe).map(|t| t.kind) == Some(TokenKind::Lt) {
                                if let Some(after_tp) = self.skip_balanced_angles(probe) {
                                    probe = after_tp;
                                }
                            }
                            if self.tokens.get(probe).map(|t| t.kind) == Some(TokenKind::LParen) {
                                return self.parse_function_or_var_decl(start, Vec::new(), false);
                            }
                        }
                        return self.parse_local_var_decl();
                    }
                }
            },
            _ => {}
        }
        let expr = self.parse_expr();
        self.expect_semicolon();
        self.make_node(SyntaxKind::ExprStmt, start, vec![SyntaxElement::Node(expr)])
    }

    fn parse_local_var_decl(&mut self) -> SyntaxNode {
        let start = self.current().span.start;
        let mut ch = Vec::new();
        while self.current().kind == TokenKind::Ident
            && matches!(self.text(self.current()), "late" | "final" | "const" | "var")
        {
            ch.push(SyntaxElement::Token(self.bump()));
        }
        if self.starts_type_then_name() {
            ch.push(SyntaxElement::Node(self.parse_type_ref()));
        }
        loop {
            if self.kind() == TokenKind::Ident {
                ch.push(SyntaxElement::Token(self.bump()));
                // Dart 3 object pattern variable declaration: `final Point<int>(:x, :y) = p;`
                if self.kind() == TokenKind::Lt && self.looks_like_type_args() {
                    ch.push(SyntaxElement::Node(self.parse_type_arg_list()));
                }
                if self.kind() == TokenKind::LParen {
                    ch.push(SyntaxElement::Node(self.parse_balanced_parens()));
                }
            } else {
                // Pattern destructuring like `final (a, b) = pair;`
                if matches!(self.kind(), TokenKind::LParen | TokenKind::LBracket | TokenKind::LBrace) {
                    ch.push(SyntaxElement::Node(self.parse_balanced_any()));
                } else {
                    break;
                }
            }
            if let Some(eq) = self.eat(TokenKind::Eq) {
                ch.push(SyntaxElement::Token(eq));
                if self.at_eof() || self.kind() == TokenKind::Semicolon || self.kind() == TokenKind::RBrace {
                    self.diagnostics.push(ParseDiagnostic::error(
                        self.prev_end_span(),
                        "DART_EXPECTED_EXPR",
                        "Expected initializer expression after '='",
                    ));
                } else {
                    ch.push(SyntaxElement::Node(self.parse_expr()));
                }
            }
            if let Some(comma) = self.eat(TokenKind::Comma) {
                ch.push(SyntaxElement::Token(comma));
            } else {
                break;
            }
        }
        self.expect_semicolon();
        self.make_node(SyntaxKind::VarDeclStmt, start, ch)
    }

    fn parse_if_stmt(&mut self) -> SyntaxNode {
        let start = self.current().span.start;
        let mut ch = vec![SyntaxElement::Token(self.bump())]; // if
        if self.kind() == TokenKind::LParen {
            ch.push(SyntaxElement::Node(self.parse_balanced_parens()));
        } else {
            self.diagnostics.push(ParseDiagnostic::error(
                self.prev_end_span(),
                "DART_EXPECTED_PAREN",
                "Expected '(' after 'if'",
            ));
        }
        ch.push(SyntaxElement::Node(self.parse_statement()));
        if let Some(el) = self.eat_kw("else") {
            ch.push(SyntaxElement::Token(el));
            ch.push(SyntaxElement::Node(self.parse_statement()));
        }
        self.make_node(SyntaxKind::IfStmt, start, ch)
    }

    fn parse_for_stmt(&mut self) -> SyntaxNode {
        let start = self.current().span.start;
        let mut ch = Vec::new();
        if let Some(aw) = self.eat_kw("await") {
            ch.push(SyntaxElement::Token(aw));
        }
        ch.push(SyntaxElement::Token(self.bump())); // for
        if self.kind() == TokenKind::LParen {
            ch.push(SyntaxElement::Node(self.parse_balanced_parens()));
        }
        ch.push(SyntaxElement::Node(self.parse_statement()));
        self.make_node(SyntaxKind::ForStmt, start, ch)
    }

    fn parse_while_stmt(&mut self) -> SyntaxNode {
        let start = self.current().span.start;
        let mut ch = vec![SyntaxElement::Token(self.bump())]; // while
        if self.kind() == TokenKind::LParen {
            ch.push(SyntaxElement::Node(self.parse_balanced_parens()));
        }
        ch.push(SyntaxElement::Node(self.parse_statement()));
        self.make_node(SyntaxKind::WhileStmt, start, ch)
    }

    fn parse_do_while_stmt(&mut self) -> SyntaxNode {
        let start = self.current().span.start;
        let mut ch = vec![SyntaxElement::Token(self.bump())]; // do
        ch.push(SyntaxElement::Node(self.parse_statement()));
        if let Some(w) = self.eat_kw("while") {
            ch.push(SyntaxElement::Token(w));
            if self.kind() == TokenKind::LParen {
                ch.push(SyntaxElement::Node(self.parse_balanced_parens()));
            }
        }
        self.expect_semicolon();
        self.make_node(SyntaxKind::DoWhileStmt, start, ch)
    }

    fn parse_switch_stmt(&mut self) -> SyntaxNode {
        let start = self.current().span.start;
        let mut ch = vec![SyntaxElement::Token(self.bump())]; // switch
        if self.kind() == TokenKind::LParen {
            ch.push(SyntaxElement::Node(self.parse_balanced_parens()));
        }
        if let Some(lb) = self.eat(TokenKind::LBrace) {
            ch.push(SyntaxElement::Token(lb));
            while !self.at_eof() && self.kind() != TokenKind::RBrace {
                let before = self.pos;
                let cstart = self.current().span.start;
                let mut cch = Vec::new();
                if self.is_kw("case") {
                    cch.push(SyntaxElement::Token(self.bump()));
                    let mut p_depth = 0usize;
                    let mut q_depth = 0usize;
                    let mut saw_colon = false;
                    while !self.at_eof() {
                        match self.kind() {
                            TokenKind::LParen | TokenKind::LBracket | TokenKind::LBrace => {
                                p_depth += 1;
                                cch.push(SyntaxElement::Token(self.bump()));
                            }
                            TokenKind::RParen | TokenKind::RBracket => {
                                p_depth = p_depth.saturating_sub(1);
                                cch.push(SyntaxElement::Token(self.bump()));
                            }
                            TokenKind::RBrace if p_depth > 0 => {
                                p_depth -= 1;
                                cch.push(SyntaxElement::Token(self.bump()));
                            }
                            TokenKind::Question if p_depth == 0 => {
                                q_depth += 1;
                                cch.push(SyntaxElement::Token(self.bump()));
                            }
                            TokenKind::Colon if p_depth == 0 && q_depth > 0 => {
                                q_depth -= 1;
                                cch.push(SyntaxElement::Token(self.bump()));
                            }
                            TokenKind::Colon if p_depth == 0 => {
                                saw_colon = true;
                                break;
                            }
                            TokenKind::Semicolon if p_depth == 0 => break,
                            TokenKind::Ident
                                if p_depth == 0 && (self.is_kw("case") || self.is_kw("default")) =>
                            {
                                break;
                            }
                            TokenKind::RBrace if p_depth == 0 => break,
                            _ => cch.push(SyntaxElement::Token(self.bump())),
                        }
                    }
                    if saw_colon {
                        cch.push(SyntaxElement::Token(self.bump()));
                    } else {
                        self.diagnostics.push(ParseDiagnostic::error(
                            self.prev_end_span(),
                            "DART_EXPECTED_COLON",
                            "Expected ':' after case pattern",
                        ));
                    }
                } else if self.is_kw("default") {
                    cch.push(SyntaxElement::Token(self.bump()));
                    if let Some(col) = self.eat(TokenKind::Colon) {
                        cch.push(SyntaxElement::Token(col));
                    }
                }
                while !self.at_eof()
                    && self.kind() != TokenKind::RBrace
                    && !self.is_kw("case")
                    && !self.is_kw("default")
                {
                    let sbefore = self.pos;
                    cch.push(SyntaxElement::Node(self.parse_statement()));
                    if self.pos == sbefore {
                        cch.push(SyntaxElement::Token(self.bump()));
                    }
                }
                ch.push(SyntaxElement::Node(
                    self.make_node(SyntaxKind::SwitchCase, cstart, cch),
                ));
                if self.pos == before {
                    self.bump();
                }
            }
            if let Some(rb) = self.expect(TokenKind::RBrace, "DART_MISSING_BRACE", "Expected '}'") {
                ch.push(SyntaxElement::Token(rb));
            }
        }
        self.make_node(SyntaxKind::SwitchStmt, start, ch)
    }

    fn parse_try_stmt(&mut self) -> SyntaxNode {
        let start = self.current().span.start;
        let mut ch = vec![SyntaxElement::Token(self.bump())]; // try
        ch.push(SyntaxElement::Node(self.parse_block()));
        while self.is_kw("on") || self.is_kw("catch") {
            let cstart = self.current().span.start;
            let mut cch = Vec::new();
            if let Some(on_tok) = self.eat_kw("on") {
                cch.push(SyntaxElement::Token(on_tok));
                cch.push(SyntaxElement::Node(self.parse_type_ref()));
            }
            if let Some(catch_tok) = self.eat_kw("catch") {
                cch.push(SyntaxElement::Token(catch_tok));
                if self.kind() == TokenKind::LParen {
                    cch.push(SyntaxElement::Node(self.parse_balanced_parens()));
                }
            }
            cch.push(SyntaxElement::Node(self.parse_block()));
            ch.push(SyntaxElement::Node(
                self.make_node(SyntaxKind::CatchClause, cstart, cch),
            ));
        }
        if let Some(fin) = self.eat_kw("finally") {
            ch.push(SyntaxElement::Token(fin));
            ch.push(SyntaxElement::Node(self.parse_block()));
        }
        self.make_node(SyntaxKind::TryStmt, start, ch)
    }

    fn parse_return_stmt(&mut self) -> SyntaxNode {
        let start = self.current().span.start;
        let mut ch = vec![SyntaxElement::Token(self.bump())]; // return
        if self.kind() != TokenKind::Semicolon
            && self.kind() != TokenKind::RBrace
            && !self.at_eof()
        {
            ch.push(SyntaxElement::Node(self.parse_expr()));
        }
        self.expect_semicolon();
        self.make_node(SyntaxKind::ReturnStmt, start, ch)
    }

    // ------------------------------------------------------------ Expressions

    fn parse_expr(&mut self) -> SyntaxNode {
        if !self.guard_depth() {
            let tok = self.bump();
            return self.make_node(SyntaxKind::Error, tok.span.start, vec![SyntaxElement::Token(tok)]);
        }
        let node = self.parse_assign();
        self.depth -= 1;
        node
    }

    fn parse_assign(&mut self) -> SyntaxNode {
        let start = self.current().span.start;
        if !self.guard_depth() {
            let tok = self.bump();
            return self.make_node(SyntaxKind::Error, start, vec![SyntaxElement::Token(tok)]);
        }
        let left = self.parse_cascade();
        // Adjacent compound shift assignment: `>>=` or `>>>=`
        if let Some(len) = self.adjacent_shift_assign_len() {
            let mut ch = vec![SyntaxElement::Node(left)];
            for _ in 0..len {
                ch.push(SyntaxElement::Token(self.bump()));
            }
            ch.push(SyntaxElement::Node(self.parse_assign()));
            self.depth -= 1;
            return self.make_node(SyntaxKind::AssignExpr, start, ch);
        }
        if is_assign_op(self.kind()) {
            let op = self.bump();
            let right = self.parse_assign();
            self.depth -= 1;
            return self.make_node(
                SyntaxKind::AssignExpr,
                start,
                vec![
                    SyntaxElement::Node(left),
                    SyntaxElement::Token(op),
                    SyntaxElement::Node(right),
                ],
            );
        }
        self.depth -= 1;
        left
    }

    /// Returns 2 for adjacent `>>=` (`[Gt, GtEq]`), 3 for adjacent `>>>=` (`[Gt, Gt, GtEq]`), else `None`.
    fn adjacent_shift_assign_len(&self) -> Option<usize> {
        let t0 = self.current();
        let t1 = self.peek(1);
        if t0.kind != TokenKind::Gt || t0.span.end != t1.span.start {
            return None;
        }
        if t1.kind == TokenKind::GtEq {
            return Some(2);
        }
        let t2 = self.peek(2);
        if t1.kind == TokenKind::Gt && t2.kind == TokenKind::GtEq && t1.span.end == t2.span.start {
            return Some(3);
        }
        None
    }

    /// Returns 2 for adjacent `>>`, 3 for adjacent `>>>`, else `None`.
    fn adjacent_shift_op_len(&self) -> Option<usize> {
        let t0 = self.current();
        let t1 = self.peek(1);
        if t0.kind != TokenKind::Gt || t1.kind != TokenKind::Gt || t0.span.end != t1.span.start {
            return None;
        }
        let t2 = self.peek(2);
        if t2.kind == TokenKind::Gt && t1.span.end == t2.span.start {
            return Some(3);
        }
        if t2.kind == TokenKind::GtEq && t1.span.end == t2.span.start {
            // Leave `[Gt, Gt, GtEq]` for `>>>=` assignment parsing.
            return None;
        }
        Some(2)
    }

    fn parse_cascade(&mut self) -> SyntaxNode {
        let start = self.current().span.start;
        let mut node = self.parse_conditional();
        while matches!(self.kind(), TokenKind::DotDot | TokenKind::QuestionDotDot) {
            let op = self.bump();
            let mut ch = vec![SyntaxElement::Node(node), SyntaxElement::Token(op)];
            // Allow `list..[0] = 1` as well as `obj..x = 1..y()`.
            if self.kind() == TokenKind::LBracket {
                ch.push(SyntaxElement::Node(self.parse_balanced_any()));
            } else {
                ch.push(SyntaxElement::Node(self.parse_postfix()));
            }
            if let Some(len) = self.adjacent_shift_assign_len() {
                for _ in 0..len {
                    ch.push(SyntaxElement::Token(self.bump()));
                }
                ch.push(SyntaxElement::Node(self.parse_conditional()));
            } else if is_assign_op(self.kind()) {
                ch.push(SyntaxElement::Token(self.bump()));
                ch.push(SyntaxElement::Node(self.parse_conditional()));
            }
            node = self.make_node(SyntaxKind::CascadeExpr, start, ch);
        }
        node
    }

    fn parse_conditional(&mut self) -> SyntaxNode {
        let start = self.current().span.start;
        let cond = self.parse_binary(1);
        if let Some(q) = self.eat(TokenKind::Question) {
            let then_expr = self.parse_expr();
            let mut ch = vec![
                SyntaxElement::Node(cond),
                SyntaxElement::Token(q),
                SyntaxElement::Node(then_expr),
            ];
            if let Some(col) = self.expect(TokenKind::Colon, "DART_EXPECTED_COLON", "Expected ':'") {
                ch.push(SyntaxElement::Token(col));
            }
            ch.push(SyntaxElement::Node(self.parse_expr()));
            return self.make_node(SyntaxKind::ConditionalExpr, start, ch);
        }
        cond
    }

    fn parse_binary(&mut self, min_prec: u8) -> SyntaxNode {
        let start = self.current().span.start;
        let mut left = self.parse_unary();
        loop {
            // `as`, `is`, `is!` (relational precedence 5)
            if (self.is_kw("as") || self.is_kw("is")) && min_prec <= 5 {
                let mut ch = vec![
                    SyntaxElement::Node(left),
                    SyntaxElement::Token(self.bump()),
                ];
                if let Some(b) = self.eat(TokenKind::Bang) {
                    ch.push(SyntaxElement::Token(b));
                }
                ch.push(SyntaxElement::Node(self.parse_type_ref()));
                left = self.make_node(SyntaxKind::BinaryExpr, start, ch);
                continue;
            }
            // Leave adjacent `>>=` / `>>>=` for `parse_assign()`.
            if self.adjacent_shift_assign_len().is_some() {
                break;
            }
            // Adjacent right-shift operators `>>` and `>>>` (precedence 9).
            if let Some(len) = self.adjacent_shift_op_len() {
                if 9 < min_prec {
                    break;
                }
                let mut ch = vec![SyntaxElement::Node(left)];
                for _ in 0..len {
                    ch.push(SyntaxElement::Token(self.bump()));
                }
                ch.push(SyntaxElement::Node(self.parse_binary(10)));
                left = self.make_node(SyntaxKind::BinaryExpr, start, ch);
                continue;
            }
            let Some(prec) = binary_prec(self.kind()) else {
                break;
            };
            if prec < min_prec {
                break;
            }
            let op = self.bump();
            let right = self.parse_binary(prec + 1);
            left = self.make_node(
                SyntaxKind::BinaryExpr,
                start,
                vec![
                    SyntaxElement::Node(left),
                    SyntaxElement::Token(op),
                    SyntaxElement::Node(right),
                ],
            );
        }
        left
    }

    fn parse_unary(&mut self) -> SyntaxNode {
        let start = self.current().span.start;
        if !self.guard_depth() {
            let tok = self.bump();
            return self.make_node(SyntaxKind::Error, start, vec![SyntaxElement::Token(tok)]);
        }
        if self.is_kw("throw") {
            let op = self.bump();
            let operand = self.parse_expr();
            self.depth -= 1;
            return self.make_node(
                SyntaxKind::UnaryExpr,
                start,
                vec![SyntaxElement::Token(op), SyntaxElement::Node(operand)],
            );
        }
        if matches!(
            self.kind(),
            TokenKind::Bang
                | TokenKind::Minus
                | TokenKind::Tilde
                | TokenKind::PlusPlus
                | TokenKind::MinusMinus
        ) || self.is_kw("await")
        {
            let op = self.bump();
            let operand = self.parse_unary();
            self.depth -= 1;
            return self.make_node(
                SyntaxKind::UnaryExpr,
                start,
                vec![SyntaxElement::Token(op), SyntaxElement::Node(operand)],
            );
        }
        let node = self.parse_postfix();
        self.depth -= 1;
        node
    }

    fn parse_postfix(&mut self) -> SyntaxNode {
        let start = self.current().span.start;
        let mut node = self.parse_primary();
        loop {
            match self.kind() {
                TokenKind::Dot | TokenKind::QuestionDot => {
                    let op = self.bump();
                    let mut ch = vec![SyntaxElement::Node(node), SyntaxElement::Token(op)];
                    let next = self.current();
                    let next_is_stmt_kw = next.kind == TokenKind::Ident
                        && matches!(
                            self.text(next),
                            "final"
                                | "var"
                                | "const"
                                | "late"
                                | "return"
                                | "if"
                                | "for"
                                | "while"
                                | "do"
                                | "switch"
                                | "try"
                                | "throw"
                                | "break"
                                | "continue"
                                | "assert"
                                | "class"
                                | "void"
                        )
                        && self.src[op.span.end..next.span.start.min(self.src.len())].contains('\n');
                    if next.kind == TokenKind::Ident && !next_is_stmt_kw {
                        ch.push(SyntaxElement::Token(self.bump()));
                    } else {
                        self.diagnostics.push(ParseDiagnostic::error(
                            self.prev_end_span(),
                            "DART_EXPECTED_IDENT",
                            "Expected member name after '.'",
                        ));
                    }
                    node = self.make_node(SyntaxKind::MemberExpr, start, ch);
                }
                TokenKind::Lt if self.looks_like_type_args() => {
                    let targs = self.parse_type_arg_list();
                    let mut ch = vec![SyntaxElement::Node(node), SyntaxElement::Node(targs)];
                    if self.kind() == TokenKind::LParen {
                        ch.push(SyntaxElement::Node(self.parse_arg_list()));
                    }
                    node = self.make_node(SyntaxKind::CallExpr, start, ch);
                }
                TokenKind::LParen => {
                    let args = self.parse_arg_list();
                    node = self.make_node(
                        SyntaxKind::CallExpr,
                        start,
                        vec![SyntaxElement::Node(node), SyntaxElement::Node(args)],
                    );
                }
                TokenKind::LBracket => {
                    let lb = self.bump();
                    let idx = self.parse_expr();
                    let mut ch = vec![
                        SyntaxElement::Node(node),
                        SyntaxElement::Token(lb),
                        SyntaxElement::Node(idx),
                    ];
                    if let Some(rb) =
                        self.expect(TokenKind::RBracket, "DART_MISSING_BRACKET", "Expected ']'")
                    {
                        ch.push(SyntaxElement::Token(rb));
                    }
                    node = self.make_node(SyntaxKind::IndexExpr, start, ch);
                }
                TokenKind::Bang | TokenKind::PlusPlus | TokenKind::MinusMinus => {
                    let op = self.bump();
                    node = self.make_node(
                        SyntaxKind::PostfixExpr,
                        start,
                        vec![SyntaxElement::Node(node), SyntaxElement::Token(op)],
                    );
                }
                _ => break,
            }
        }
        node
    }

    fn parse_primary(&mut self) -> SyntaxNode {
        let start = self.current().span.start;
        match self.kind() {
            TokenKind::Number | TokenKind::StringLit => {
                let tok = self.bump();
                self.make_node(SyntaxKind::LiteralExpr, start, vec![SyntaxElement::Token(tok)])
            }
            TokenKind::StringStart => self.parse_string_interp(),
            TokenKind::Ident => {
                // `const [...]` / `const {...}` / `new Foo(...)`
                if self.is_kw("const") || self.is_kw("new") {
                    if !self.guard_depth() {
                        let tok = self.bump();
                        return self.make_node(SyntaxKind::Error, start, vec![SyntaxElement::Token(tok)]);
                    }
                    let kw = self.bump();
                    let mut ch = vec![SyntaxElement::Token(kw)];
                    if matches!(self.kind(), TokenKind::LBracket | TokenKind::LBrace) {
                        ch.push(SyntaxElement::Node(self.parse_balanced_any()));
                    } else if self.kind() == TokenKind::Lt && self.looks_like_type_args() {
                        ch.push(SyntaxElement::Node(self.parse_type_arg_list()));
                        ch.push(SyntaxElement::Node(self.parse_balanced_any()));
                    } else if !self.at_eof() {
                        ch.push(SyntaxElement::Node(self.parse_postfix()));
                    }
                    self.depth -= 1;
                    return self.make_node(SyntaxKind::LiteralExpr, start, ch);
                }
                if self.is_kw("switch") && self.peek(1).kind == TokenKind::LParen {
                    let mut ch = vec![
                        SyntaxElement::Token(self.bump()),
                        SyntaxElement::Node(self.parse_balanced_parens()),
                    ];
                    if self.kind() == TokenKind::LBrace {
                        ch.push(SyntaxElement::Node(self.parse_balanced_any()));
                    }
                    return self.make_node(SyntaxKind::SwitchExpr, start, ch);
                }
                // Anonymous function `(a, b) { ... }` handled in LParen; handle `async () => ...` here.
                if (self.is_kw("async") || self.is_kw("sync")) && self.peek(1).kind == TokenKind::LParen {
                    let mut ch = vec![SyntaxElement::Token(self.bump())];
                    if let Some(star) = self.eat(TokenKind::Star) {
                        ch.push(SyntaxElement::Token(star));
                    }
                    ch.push(SyntaxElement::Node(self.parse_param_list()));
                    self.parse_function_body(&mut ch);
                    return self.make_node(SyntaxKind::FunctionExpr, start, ch);
                }
                let tok = self.bump();
                let kind = if matches!(self.text(tok), "true" | "false" | "null") {
                    SyntaxKind::LiteralExpr
                } else {
                    SyntaxKind::IdentExpr
                };
                self.make_node(kind, start, vec![SyntaxElement::Token(tok)])
            }
            TokenKind::LParen => {
                if self.looks_like_closure() {
                    let mut ch = vec![SyntaxElement::Node(self.parse_param_list())];
                    if self.is_kw("async") || self.is_kw("sync") {
                        ch.push(SyntaxElement::Token(self.bump()));
                        if let Some(star) = self.eat(TokenKind::Star) {
                            ch.push(SyntaxElement::Token(star));
                        }
                    }
                    if let Some(arrow) = self.eat(TokenKind::Arrow) {
                        ch.push(SyntaxElement::Token(arrow));
                        ch.push(SyntaxElement::Node(self.parse_expr()));
                    } else if self.kind() == TokenKind::LBrace {
                        ch.push(SyntaxElement::Node(self.parse_block()));
                    }
                    return self.make_node(SyntaxKind::FunctionExpr, start, ch);
                }
                let lp = self.bump();
                let mut ch = vec![SyntaxElement::Token(lp)];
                if self.kind() != TokenKind::RParen {
                    let first = self.parse_arg();
                    ch.push(SyntaxElement::Node(first));
                    let mut is_record = false;
                    while let Some(comma) = self.eat(TokenKind::Comma) {
                        is_record = true;
                        ch.push(SyntaxElement::Token(comma));
                        if self.kind() == TokenKind::RParen {
                            break;
                        }
                        ch.push(SyntaxElement::Node(self.parse_arg()));
                    }
                    if let Some(rp) =
                        self.expect(TokenKind::RParen, "DART_MISSING_PAREN", "Expected ')'")
                    {
                        ch.push(SyntaxElement::Token(rp));
                    }
                    let kind = if is_record {
                        SyntaxKind::RecordLiteral
                    } else {
                        SyntaxKind::ParenExpr
                    };
                    return self.make_node(kind, start, ch);
                }
                if let Some(rp) =
                    self.expect(TokenKind::RParen, "DART_MISSING_PAREN", "Expected ')'")
                {
                    ch.push(SyntaxElement::Token(rp));
                }
                self.make_node(SyntaxKind::RecordLiteral, start, ch)
            }
            TokenKind::LBracket => {
                let node = self.parse_balanced_any();
                SyntaxNode::new(SyntaxKind::ListLiteral, node.span, node.children)
            }
            TokenKind::LBrace => {
                let node = self.parse_balanced_any();
                SyntaxNode::new(SyntaxKind::SetOrMapLiteral, node.span, node.children)
            }
            TokenKind::Lt if self.looks_like_type_args() => {
                let targs = self.parse_type_arg_list();
                if self.kind() == TokenKind::LParen {
                    // Generic closure: `<T>(T x) => x` or `<T>(T x) { return x; }`
                    let mut ch = vec![
                        SyntaxElement::Node(targs),
                        SyntaxElement::Node(self.parse_param_list()),
                    ];
                    if self.is_kw("async") || self.is_kw("sync") {
                        ch.push(SyntaxElement::Token(self.bump()));
                        if let Some(star) = self.eat(TokenKind::Star) {
                            ch.push(SyntaxElement::Token(star));
                        }
                    }
                    if let Some(arrow) = self.eat(TokenKind::Arrow) {
                        ch.push(SyntaxElement::Token(arrow));
                        ch.push(SyntaxElement::Node(self.parse_expr()));
                    } else if self.kind() == TokenKind::LBrace {
                        ch.push(SyntaxElement::Node(self.parse_block()));
                    }
                    return self.make_node(SyntaxKind::FunctionExpr, start, ch);
                }
                let lit_kind = if self.kind() == TokenKind::LBrace {
                    SyntaxKind::SetOrMapLiteral
                } else {
                    SyntaxKind::ListLiteral
                };
                let body = self.parse_balanced_any();
                self.make_node(
                    lit_kind,
                    start,
                    vec![SyntaxElement::Node(targs), SyntaxElement::Node(body)],
                )
            }
            TokenKind::DotDotDot | TokenKind::DotDotDotQuestion => {
                let sp = self.bump();
                let expr = self.parse_expr();
                self.make_node(
                    SyntaxKind::UnaryExpr,
                    start,
                    vec![SyntaxElement::Token(sp), SyntaxElement::Node(expr)],
                )
            }
            TokenKind::Hash => {
                let h = self.bump();
                let mut ch = vec![SyntaxElement::Token(h)];
                if self.kind() == TokenKind::Ident {
                    ch.push(SyntaxElement::Token(self.bump()));
                }
                self.make_node(SyntaxKind::LiteralExpr, start, ch)
            }
            _ => {
                self.diagnostics.push(ParseDiagnostic::error(
                    self.current().span,
                    "DART_EXPECTED_EXPR",
                    "Expected expression",
                ));
                if !self.at_eof()
                    && !matches!(
                        self.kind(),
                        TokenKind::Semicolon | TokenKind::RBrace | TokenKind::RParen | TokenKind::RBracket
                    )
                {
                    let bad = self.bump();
                    self.make_node(SyntaxKind::Error, start, vec![SyntaxElement::Token(bad)])
                } else {
                    SyntaxNode::new(SyntaxKind::Error, self.current().span, Vec::new())
                }
            }
        }
    }

    fn looks_like_closure(&self) -> bool {
        let Some(end) = self.skip_balanced_group(self.pos, TokenKind::LParen, TokenKind::RParen) else {
            return false;
        };
        let mut i = end;
        if self
            .tokens
            .get(i)
            .is_some_and(|t| t.kind == TokenKind::Ident && matches!(self.text(*t), "async" | "sync"))
        {
            i += 1;
            if self.tokens.get(i).map(|t| t.kind) == Some(TokenKind::Star) {
                i += 1;
            }
        }
        matches!(
            self.tokens.get(i).map(|t| t.kind),
            Some(TokenKind::Arrow | TokenKind::LBrace)
        )
    }

    fn parse_string_interp(&mut self) -> SyntaxNode {
        let start = self.current().span.start;
        let mut ch = vec![SyntaxElement::Token(self.bump())]; // StringStart
        while !self.at_eof() {
            match self.kind() {
                TokenKind::InterpSimple => {
                    ch.push(SyntaxElement::Token(self.bump()));
                    if self.kind() == TokenKind::Ident {
                        ch.push(SyntaxElement::Token(self.bump()));
                    }
                }
                TokenKind::InterpStart => {
                    ch.push(SyntaxElement::Token(self.bump()));
                    if self.kind() != TokenKind::InterpEnd {
                        ch.push(SyntaxElement::Node(self.parse_expr()));
                    }
                    if let Some(end) = self.eat(TokenKind::InterpEnd) {
                        ch.push(SyntaxElement::Token(end));
                    }
                }
                TokenKind::StringMid => {
                    ch.push(SyntaxElement::Token(self.bump()));
                }
                TokenKind::StringEnd => {
                    ch.push(SyntaxElement::Token(self.bump()));
                    break;
                }
                _ => break,
            }
        }
        self.make_node(SyntaxKind::StringInterp, start, ch)
    }

    fn parse_arg_list(&mut self) -> SyntaxNode {
        let start = self.current().span.start;
        let mut ch = Vec::new();
        if let Some(lp) = self.eat(TokenKind::LParen) {
            ch.push(SyntaxElement::Token(lp));
        }
        while !self.at_eof() && self.kind() != TokenKind::RParen {
            let before = self.pos;
            ch.push(SyntaxElement::Node(self.parse_arg()));
            if let Some(comma) = self.eat(TokenKind::Comma) {
                ch.push(SyntaxElement::Token(comma));
            } else {
                break;
            }
            if self.pos == before {
                break;
            }
        }
        if let Some(rp) = self.expect(TokenKind::RParen, "DART_MISSING_PAREN", "Expected ')'") {
            ch.push(SyntaxElement::Token(rp));
        }
        self.make_node(SyntaxKind::ArgList, start, ch)
    }

    fn parse_arg(&mut self) -> SyntaxNode {
        let start = self.current().span.start;
        if self.kind() == TokenKind::Ident && self.peek(1).kind == TokenKind::Colon {
            let name = self.bump();
            let colon = self.bump();
            let expr = self.parse_expr();
            return self.make_node(
                SyntaxKind::NamedArg,
                start,
                vec![
                    SyntaxElement::Token(name),
                    SyntaxElement::Token(colon),
                    SyntaxElement::Node(expr),
                ],
            );
        }
        self.parse_expr()
    }

    fn parse_balanced_parens(&mut self) -> SyntaxNode {
        self.parse_balanced_any()
    }

    /// Consumes a matched `(...)`, `[...]`, or `{...}` group faithfully.
    fn parse_balanced_any(&mut self) -> SyntaxNode {
        let start = self.current().span.start;
        let open = self.current();
        let (close_kind, msg) = match open.kind {
            TokenKind::LParen => (TokenKind::RParen, "Expected ')'"),
            TokenKind::LBracket => (TokenKind::RBracket, "Expected ']'"),
            TokenKind::LBrace => (TokenKind::RBrace, "Expected '}'"),
            _ => {
                let t = self.bump();
                return self.make_node(SyntaxKind::Error, start, vec![SyntaxElement::Token(t)]);
            }
        };
        let mut ch = vec![SyntaxElement::Token(self.bump())];
        while !self.at_eof() && self.kind() != close_kind {
            let before = self.pos;
            match self.kind() {
                TokenKind::LParen | TokenKind::LBracket | TokenKind::LBrace => {
                    if self.guard_depth() {
                        ch.push(SyntaxElement::Node(self.parse_balanced_any()));
                        self.depth -= 1;
                    } else {
                        ch.push(SyntaxElement::Token(self.bump()));
                    }
                }
                _ => ch.push(SyntaxElement::Token(self.bump())),
            }
            if self.pos == before {
                break;
            }
        }
        if let Some(cl) = self.expect(close_kind, "DART_MISSING_DELIM", msg) {
            ch.push(SyntaxElement::Token(cl));
        }
        self.make_node(SyntaxKind::ParenExpr, start, ch)
    }
}

fn is_assign_op(kind: TokenKind) -> bool {
    matches!(
        kind,
        TokenKind::Eq
            | TokenKind::PlusEq
            | TokenKind::MinusEq
            | TokenKind::StarEq
            | TokenKind::SlashEq
            | TokenKind::TildeSlashEq
            | TokenKind::PercentEq
            | TokenKind::AmpEq
            | TokenKind::PipeEq
            | TokenKind::CaretEq
            | TokenKind::LtLtEq
            | TokenKind::QuestionQuestionEq
    )
}

fn binary_prec(kind: TokenKind) -> Option<u8> {
    Some(match kind {
        TokenKind::QuestionQuestion => 1,
        TokenKind::PipePipe => 2,
        TokenKind::AmpAmp => 3,
        TokenKind::EqEq | TokenKind::BangEq => 4,
        TokenKind::Lt | TokenKind::LtEq | TokenKind::Gt | TokenKind::GtEq => 5,
        TokenKind::Pipe => 6,
        TokenKind::Caret => 7,
        TokenKind::Amp => 8,
        TokenKind::LtLt => 9,
        TokenKind::Plus | TokenKind::Minus => 10,
        TokenKind::Star | TokenKind::Slash | TokenKind::TildeSlash | TokenKind::Percent => 11,
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_complete_flutter_widget_and_dart3_features() {
        let src = r#"
import 'package:flutter/material.dart';

/// A greeting widget.
sealed class Animal {}

final class Dog extends Animal {
  const Dog(this.name);
  final String name;
}

class CounterPage extends StatefulWidget {
  const CounterPage({super.key, required this.title});
  final String title;

  @override
  State<CounterPage> createState() => _CounterPageState();
}

extension StringExt on String {
  String get shouted => '${toUpperCase()}!';
}

(int, String) pair(int n) => (n, 'item $n');

void main() async {
  final list = <int>[1, 2, 3];
  for (final x in list) {
    print(pair(x));
  }
}
"#;
        let res = parse(src);
        assert!(res.is_ok(), "unexpected diagnostics: {:?}", res.diagnostics);
        assert!(res.root.child_nodes().any(|n| n.kind == SyntaxKind::ImportDirective));
        assert!(res.root.child_nodes().any(|n| n.kind == SyntaxKind::ClassDecl));
        assert!(res.root.child_nodes().any(|n| n.kind == SyntaxKind::ExtensionDecl));
        assert!(res.root.child_nodes().any(|n| n.kind == SyntaxKind::FunctionDecl));
    }

    #[test]
    fn recovers_from_incomplete_editor_buffers() {
        let cases = [
            "class Example {\n  final String name =",
            "void main() {\n  print('Hello",
            "List<Widget> buildItems(",
            "final x = foo(bar(1, 2",
            "class A { void f() { if (x) { return; ",
            "import 'package:foo/bar.dart'",
        ];
        for src in cases {
            let res = parse(src);
            assert!(!res.is_ok(), "expected diagnostic for incomplete: {src:?}");
            assert_eq!(res.root.kind, SyntaxKind::SourceFile);
            assert_eq!(res.root.span, Span::new(0, src.len()));
        }
    }

    #[test]
    fn parses_enums_mixins_extension_types_and_generics() {
        let src = r#"
mixin Logger {
  void log(String msg) => print(msg);
}

enum Color with Logger {
  red('#f00'),
  blue('#00f');

  const Color(this.hex);
  final String hex;
}

extension type UserId(int value) implements Object {
  bool get isValid => value > 0;
}

typedef Handler<T> = void Function(T value);

Map<String, List<Map<String, int>>> deep() => <String, List<Map<String, int>>>{};
"#;
        let res = parse(src);
        assert!(res.is_ok(), "unexpected diagnostics: {:?}", res.diagnostics);
        let kinds: Vec<_> = res.root.child_nodes().map(|n| n.kind).collect();
        assert!(kinds.contains(&SyntaxKind::MixinDecl));
        assert!(kinds.contains(&SyntaxKind::EnumDecl));
        assert!(kinds.contains(&SyntaxKind::ExtensionTypeDecl));
        assert!(kinds.contains(&SyntaxKind::TypedefDecl));
        assert!(kinds.contains(&SyntaxKind::FunctionDecl));
    }

    #[test]
    fn handles_unicode_and_large_files_without_panicking() {
        let mut src = String::with_capacity(64_000);
        for i in 0..800 {
            src.push_str(&format!(
                "/// Doc comment {i} — café 😀\nclass C{i} {{\n  final String label = 'value {i}';\n  int compute(int a) => a + {i};\n}}\n"
            ));
        }
        let res = parse(&src);
        assert!(res.is_ok(), "unexpected diagnostics: {:?}", res.diagnostics.first());
        assert_eq!(res.root.child_nodes().count(), 800);
    }

    #[test]
    fn adversarial_garbage_inputs_always_terminate() {
        let inputs = [
            "",
            "{{{{{",
            "}}}}}",
            "<<<<<<>>>>>>",
            "((((()))))",
            "@@@@@",
            "\"${\"${\"${",
            "class class class class",
            "import import ; ; ;",
            "return => = ; : , . .. ...",
            "/* /* /* unclosed",
            "r'''unclosed",
            "void f() { } } } class B { final = ; }",
        ];
        for src in inputs {
            let res = parse(src);
            assert_eq!(res.root.kind, SyntaxKind::SourceFile);
        }
    }

    #[test]
    fn parses_shift_operators_and_dart3_patterns() {
        let src = r#"
class Point {
  const Point(this.x, this.y);
  final int x;
  final int y;
}

int shifts(int n) {
  n >>= 1;
  n >>>= 2;
  final a = n >> 1;
  final b = n >>> 2;
  return a + b;
}

String describe(Object obj) {
  switch (obj) {
    case Point(:var x, :var y) when x == y:
      return 'diagonal $x';
    case {'name': var name}:
      return 'map $name';
    default:
      return switch (obj) {
        int i when i > 0 => 'pos $i',
        _ => 'other',
      };
  }
}
"#;
        let res = parse(src);
        assert!(res.is_ok(), "unexpected diagnostics: {:?}", res.diagnostics);
        assert!(res.root.child_nodes().any(|n| n.kind == SyntaxKind::FunctionDecl));
    }

    #[test]
    fn regression_deep_recursion_and_dart3_constructs() {
        // Deep recursion must terminate safely via MAX_NESTING_DEPTH without stack overflow.
        let deep_if = format!("void f() {{ {} x(); }}", "if (a) ".repeat(1_000));
        assert_eq!(parse(&deep_if).root.kind, SyntaxKind::SourceFile);
        let deep_unary = format!("void f() {{ final x = {} 1; }}", "!".repeat(1_000));
        assert_eq!(parse(&deep_unary).root.kind, SyntaxKind::SourceFile);
        let deep_assign = format!("void f() {{ {} 1; }}", "a = ".repeat(1_000));
        assert_eq!(parse(&deep_assign).root.kind, SyntaxKind::SourceFile);

        let src = r#"
typedef int LegacyCmp<T>(T a, T b);
typedef UntypedFn = Function(int x);

class A {
  const factory A() = B;
  int operator >>(int n) => n;
  int operator >>>(int n) => n;
}
class B implements A {
  const B();
  int operator >>(int n) => n;
  int operator >>>(int n) => n;
}

extension type UserId(int value) {
  UserId.from(int v) : value = v;
}

enum Color {
  red('#f00'),
  blue.fromHex('#00f');
  const Color(this.hex);
  const Color.fromHex(String raw) : hex = raw;
  final String hex;
}

Future<({int a, String b})> fetch() async => (a: 1, b: 'x');

void main() {
  final ok = a < b && b > (c);
  final id = <T>(T x) => x;
  final m = <String, int>{'a': 1};
  int helper(int x) => x + 1;
  (int, String) p = (1, 'a');
  final Point(:x, :y) = p;
}
"#;
        let res = parse(src);
        assert!(res.is_ok(), "unexpected diagnostics: {:?}", res.diagnostics);
    }

    #[test]
    fn regression_cascade_assign_throw_prec_and_generic_fn_param() {
        let src = r#"
void apply(void cb<T>(T value)) {
  final list = [0];
  list..[0] = 1..add(2);
  final obj = Object();
  final x = null ?? throw 'err ' + obj.toString();
}
"#;
        let res = parse(src);
        assert!(res.is_ok(), "unexpected diagnostics: {:?}", res.diagnostics);
    }
}
