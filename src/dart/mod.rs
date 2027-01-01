//! Compatibility facade re-exporting the standalone `dart-syntax`,
//! `dart-analysis`, `dart-rust-lsp`, `flutter-render`, and `flutter-tools`
//! workspace crates under `rstudio::dart`.
//!
//! Keeping the core parser, incremental analyzer, LSP server, VM, DAP adapter,
//! renderer, and Flutter tooling in independent crates lets `dart-rust-lsp`,
//! `dart-rust`, and `dart-rust-dap` build and test in seconds without linking
//! `egui` or `eframe`.

pub use dart_analysis::analysis;
pub use dart_rust_lsp::lsp_server;
pub use dart_syntax::{cst, formatter, lexer, parser, position};
pub use flutter_render;
pub use flutter_tools;

pub use dart_analysis::{
    AnalysisDiagnostic, CodeAction, CompletionItem, CompletionKind, DiagnosticSeverity,
    DocumentSymbol, HoverInfo, Location, SignatureInfo, SymbolKind, TextEdit, Workspace,
    WorkspaceEdit,
};
pub use dart_syntax::{
    lex, lex_with_diagnostics, parse, LineIndex, LexResult, ParseDiagnostic, ParseResult, Position,
    Span, SyntaxElement, SyntaxKind, SyntaxNode, Token, TokenKind,
};
