//! Rust-native toolchain foundations: shared source model, diagnostics,
//! language analysis and the per-language analysis server.
//!
//! This is the shared infrastructure for the native Rust ecosystems. It is
//! deliberately small and std-only.
//!
//! - [`source`] - source text, spans and zero-based line/column positions.
//! - [`diag`] - shared diagnostics (severities, related info, LSP shape).
//! - [kotlin] - lexer, error-tolerant parser and symbol index.
//! - [java] - lexer, error-tolerant parser and symbol index.
//! - [cpp] - C/C++ lexer, error-tolerant parser and symbol index.
//! - [server] - the headless LSP server shared by all three languages.

pub mod diag;
pub mod java;
pub mod kotlin;
pub mod cpp;
pub mod server;
pub mod source;

pub use diag::{Diagnostic, RelatedInfo, Severity};
pub use source::{Position, Span, SourceText};

/// A symbol recorded during analysis, used for navigation and hover.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Symbol {
    /// Id of the symbol: `Foo`.
    pub name: String,
    /// What kind of symbol this is, e.g. `class`, `function`.
    pub kind: SymbolKind,
    /// Span covering the whole declaration.
    pub span: Span,
    /// Span of the symbol's name, used for go-to-definition.
    pub name_span: Span,
    /// Name of the enclosing class, if any.
    pub scope: Option<String>,
}

/// Symbol kind, small and language-neutral.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SymbolKind {
    Class,
    Interface,
    Object,
    Enum,
    DataClass,
    Annotation,
    Function,
    Property,
    Constructor,
    TypeAlias,
    Import,
    Package,
    Namespace,
    Constant,
}

impl SymbolKind {
    pub fn label(&self) -> &'static str {
        match self {
            Self::Class => "class",
            Self::Interface => "interface",
            Self::Object => "object",
            Self::Enum => "enum class",
            Self::DataClass => "data class",
            Self::Annotation => "annotation class",
            Self::Function => "function",
            Self::Property => "property",
            Self::Constructor => "constructor",
            Self::TypeAlias => "typealias",
            Self::Import => "import",
            Self::Package => "package",
            Self::Namespace => "namespace",
            Self::Constant => "constant",
        }
    }
}

/// Find the smallest symbol whose span covers `offset`.
pub fn enclosing_symbol<'a>(symbols: &'a [Symbol], offset: usize) -> Option<&'a Symbol> {
    symbols
        .iter()
        .filter(|s| s.span.contains(offset))
        .min_by_key(|s| s.span.len())
}

/// Find the symbol whose name span covers `offset`, or the smallest enclosing
/// symbol, for go-to-definition. Returns the name span of that symbol.
pub fn definition_at(symbols: &[Symbol], offset: usize) -> Option<(Symbol, Span)> {
    symbols
        .iter()
        .find(|s| s.name_span.contains(offset))
        .map(|s| {
            let span = s.name_span;
            (s.clone(), span)
        })
        .or_else(|| {
            enclosing_symbol(symbols, offset).map(|s| {
                let span = s.name_span;
                (s.clone(), span)
            })
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn symbol(name: &str, start: usize, end: usize) -> Symbol {
        Symbol {
            name: name.to_string(),
            kind: SymbolKind::Class,
            span: Span::new(start, end),
            name_span: Span::new(start, start + name.len()),
            scope: None,
        }
    }

    #[test]
    fn enclosing_is_the_smallest_containing() {
        let symbols = vec![symbol("Outer", 0, 10), symbol("Inner", 3, 7)];
        let enclosing = enclosing_symbol(&symbols, 5).unwrap();
        assert_eq!(enclosing.name, "Inner");
    }

    #[test]
    fn definition_prefers_name_span() {
        let symbols = vec![symbol("Foo", 0, 3)];
        let (s, span) = definition_at(&symbols, 1).unwrap();
        assert_eq!(s.name, "Foo");
        assert_eq!(span, Span::new(0, 3));
    }

    #[test]
    fn definition_falls_back_to_enclosing() {
        let symbols = vec![symbol("Foo", 0, 3), symbol("Bar", 4, 10)];
        let (s, _) = definition_at(&symbols, 7).unwrap();
        assert_eq!(s.name, "Bar");
    }
}
