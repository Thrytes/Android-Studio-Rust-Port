//! Incremental Dart semantic analysis (depends only on `dart-syntax`).

pub mod analysis;

pub use analysis::{
    AnalysisDiagnostic, CodeAction, CompletionItem, CompletionKind, DiagnosticSeverity,
    DocumentSymbol, HoverInfo, Location, SignatureInfo, SymbolKind, TextEdit, Workspace,
    WorkspaceEdit, WorkspaceSymbol, MAX_DOC_CACHE, MAX_FILE_BYTES, MAX_INDEXED_FILES,
};
