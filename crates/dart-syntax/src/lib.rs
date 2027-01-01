//! Original Rust-native Dart 3 syntax layer (zero external dependencies).

pub mod cst;
pub mod formatter;
pub mod lexer;
pub mod parser;
pub mod position;

pub use cst::{
    DiagSeverity, ParseDiagnostic, ParseResult, Span, SyntaxElement, SyntaxKind, SyntaxNode, Token,
};
pub use formatter::{format_dart, format_dart_with_options, FormatOptions};
pub use lexer::{
    is_any_keyword, is_reserved_word, lex, lex_with_diagnostics, LexResult, TokenKind,
    BUILTIN_AND_CONTEXTUAL_KEYWORDS, RESERVED_WORDS,
};
pub use parser::parse;
pub use position::{clamp_char_boundary, LineIndex, Position};
