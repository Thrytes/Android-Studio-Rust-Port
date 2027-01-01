//! Lossless concrete syntax tree (CST) types for Dart source code.
//!
//! Every node and token carries exact UTF-8 byte [`Span`]s so editor features
//! (diagnostics, hover, definition, formatting, folding) map directly back to
//! source text without losing comments or whitespace.

use crate::lexer::TokenKind;

/// Half-open UTF-8 byte range `[start, end)` inside the source text.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct Span {
    pub start: usize,
    pub end: usize,
}

impl Span {
    pub const fn new(start: usize, end: usize) -> Self {
        Self { start, end }
    }

    pub const fn len(&self) -> usize {
        self.end.saturating_sub(self.start)
    }

    pub const fn is_empty(&self) -> bool {
        self.start >= self.end
    }

    pub const fn contains(&self, offset: usize) -> bool {
        offset >= self.start && offset < self.end
    }

    pub fn contains_inclusive(&self, offset: usize) -> bool {
        offset >= self.start && offset <= self.end
    }

    pub fn slice<'a>(&self, source: &'a str) -> &'a str {
        let start = crate::position::clamp_char_boundary(source, self.start);
        let end = crate::position::clamp_char_boundary(source, self.end).max(start);
        &source[start..end]
    }

    pub fn merge(self, other: Span) -> Span {
        Span {
            start: self.start.min(other.start),
            end: self.end.max(other.end),
        }
    }
}

/// A single lexical token with its kind and exact byte span.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Token {
    pub kind: TokenKind,
    pub span: Span,
}

impl Token {
    pub const fn new(kind: TokenKind, span: Span) -> Self {
        Self { kind, span }
    }

    pub fn text<'a>(&self, source: &'a str) -> &'a str {
        self.span.slice(source)
    }
}

/// Severity of a syntax or semantic diagnostic.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum DiagSeverity {
    Error,
    Warning,
    Info,
    Hint,
}

/// A diagnostic emitted during lexing or parsing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParseDiagnostic {
    pub span: Span,
    pub severity: DiagSeverity,
    pub code: &'static str,
    pub message: String,
}

impl ParseDiagnostic {
    pub fn error(span: Span, code: &'static str, message: impl Into<String>) -> Self {
        Self {
            span,
            severity: DiagSeverity::Error,
            code,
            message: message.into(),
        }
    }

    pub fn warning(span: Span, code: &'static str, message: impl Into<String>) -> Self {
        Self {
            span,
            severity: DiagSeverity::Warning,
            code,
            message: message.into(),
        }
    }
}

/// Kinds of interior nodes in the Dart concrete syntax tree.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SyntaxKind {
    // Root
    SourceFile,

    // Directives
    LibraryDirective,
    PartDirective,
    PartOfDirective,
    ImportDirective,
    ExportDirective,
    Combinator,

    // Metadata
    Annotation,

    // Top-level declarations
    ClassDecl,
    MixinDecl,
    EnumDecl,
    EnumConstant,
    ExtensionDecl,
    ExtensionTypeDecl,
    TypedefDecl,
    FunctionDecl,
    VariableDecl,

    // Class/member pieces
    TypeParamList,
    TypeParam,
    TypeRef,
    TypeArgList,
    RecordType,
    FunctionType,
    ParamList,
    Param,
    FieldDecl,
    MethodDecl,
    ConstructorDecl,
    GetterDecl,
    SetterDecl,
    InitializerList,
    SuperClause,
    ImplementsClause,
    WithClause,
    OnClause,
    MemberList,

    // Statements
    Block,
    VarDeclStmt,
    ExprStmt,
    ReturnStmt,
    IfStmt,
    ForStmt,
    WhileStmt,
    DoWhileStmt,
    SwitchStmt,
    SwitchCase,
    TryStmt,
    CatchClause,
    ThrowStmt,
    BreakStmt,
    ContinueStmt,
    AssertStmt,
    YieldStmt,
    LabeledStmt,
    EmptyStmt,

    // Expressions
    BinaryExpr,
    UnaryExpr,
    PostfixExpr,
    CallExpr,
    ArgList,
    NamedArg,
    IndexExpr,
    MemberExpr,
    ConditionalExpr,
    CascadeExpr,
    AssignExpr,
    LiteralExpr,
    StringInterp,
    ListLiteral,
    SetOrMapLiteral,
    RecordLiteral,
    FunctionExpr,
    SwitchExpr,
    ParenExpr,
    IdentExpr,

    // Error recovery wrapper
    Error,
}

/// A child inside a [`SyntaxNode`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SyntaxElement {
    Node(SyntaxNode),
    Token(Token),
}

impl SyntaxElement {
    pub fn span(&self) -> Span {
        match self {
            SyntaxElement::Node(node) => node.span,
            SyntaxElement::Token(tok) => tok.span,
        }
    }

    pub fn as_node(&self) -> Option<&SyntaxNode> {
        match self {
            SyntaxElement::Node(n) => Some(n),
            SyntaxElement::Token(_) => None,
        }
    }

    pub fn as_token(&self) -> Option<&Token> {
        match self {
            SyntaxElement::Token(t) => Some(t),
            SyntaxElement::Node(_) => None,
        }
    }
}

/// An interior node in the Dart CST.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SyntaxNode {
    pub kind: SyntaxKind,
    pub span: Span,
    pub children: Vec<SyntaxElement>,
}

impl SyntaxNode {
    pub fn new(kind: SyntaxKind, span: Span, children: Vec<SyntaxElement>) -> Self {
        Self {
            kind,
            span,
            children,
        }
    }

    /// Iterate direct child nodes.
    pub fn child_nodes(&self) -> impl Iterator<Item = &SyntaxNode> {
        self.children.iter().filter_map(SyntaxElement::as_node)
    }

    /// Iterate direct child tokens.
    pub fn child_tokens(&self) -> impl Iterator<Item = &Token> {
        self.children.iter().filter_map(SyntaxElement::as_token)
    }

    /// Find the first direct child node of a given kind.
    pub fn first_child(&self, kind: SyntaxKind) -> Option<&SyntaxNode> {
        self.child_nodes().find(|n| n.kind == kind)
    }

    /// Find the first direct child token matching `pred`.
    pub fn first_token(&self, pred: impl Fn(&Token) -> bool) -> Option<&Token> {
        self.child_tokens().find(|t| pred(t))
    }

    /// Reconstruct exact source text covered by this node using `source`.
    pub fn text<'a>(&self, source: &'a str) -> &'a str {
        self.span.slice(source)
    }

    /// Count all descendant nodes (including `self`).
    pub fn node_count(&self) -> usize {
        1 + self
            .child_nodes()
            .map(SyntaxNode::node_count)
            .sum::<usize>()
    }

    /// Find the deepest node containing `offset`.
    pub fn node_at_offset(&self, offset: usize) -> &SyntaxNode {
        for child in self.child_nodes() {
            if child.span.contains(offset) {
                return child.node_at_offset(offset);
            }
        }
        self
    }

    /// Collect all tokens across the subtree in source order.
    pub fn collect_tokens(&self, out: &mut Vec<Token>) {
        for el in &self.children {
            match el {
                SyntaxElement::Node(n) => n.collect_tokens(out),
                SyntaxElement::Token(t) => out.push(*t),
            }
        }
    }
}

/// Output of parsing a single Dart source document.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParseResult {
    pub root: SyntaxNode,
    pub tokens: Vec<Token>,
    pub diagnostics: Vec<ParseDiagnostic>,
}

impl ParseResult {
    /// Whether parsing completed with no error-severity diagnostics.
    pub fn is_ok(&self) -> bool {
        !self
            .diagnostics
            .iter()
            .any(|d| d.severity == DiagSeverity::Error)
    }
}
