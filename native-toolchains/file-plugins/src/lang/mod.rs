//! Shared language operations use Unicode scalar offsets.

use crate::types::{CompletionItem, Diagnostic, Range, Symbol, Token};

pub mod csv;
pub mod json;
pub mod toml;
pub mod xml;
pub mod yaml;

pub trait LangOps: Send + Sync {
    /// Highlight `text` into tokens.
    fn tokenize(&self, text: &str) -> Vec<Token>;
    /// Document symbols for `textDocument/documentSymbol`.
    fn symbols(&self, text: &str) -> Vec<Symbol>;
    /// Completion candidates at a character offset.
    fn completions(&self, text: &str, char_offset: usize) -> Vec<CompletionItem>;
    /// Contextual hover text at a character offset.
    fn hover(&self, text: &str, char_offset: usize) -> Option<String>;
    /// Syntax diagnostics for `textDocument/publishDiagnostics`.
    fn diagnostics(&self, text: &str) -> Vec<Diagnostic>;
    /// Local definition of the symbol at `char_offset`, if any.
    fn definition(&self, text: &str, char_offset: usize) -> Option<Range>;
    /// Local references to the symbol at `char_offset`.
    fn references(&self, text: &str, char_offset: usize) -> Vec<Range>;
    /// Whole-document formatting for `textDocument/formatting`.
    fn formatting(&self, text: &str) -> Result<String, String>;
}
