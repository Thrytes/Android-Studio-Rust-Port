//! Rust-native C/C++ analysis: lexer, parser, symbols.
//!
//! This is the shared, self-contained C/C++ subset used by the C++/NDK LSP
//! server and by the studio's local analysis panels. It never touches a real
//! compiler; it is a best-effort reader of source text.

pub mod lexer;
pub mod parser;

pub use parser::{CppFile, parse};

use super::Symbol;

/// Build a symbol list from a parsed C++ file.
///
/// The parser already produces a flat, scope-annotated list (namespaces,
/// classes, functions, enums, typedefs, imports and `#define` constants), so
/// this is a thin convenience wrapper that re-exports the canonical shape.
pub fn symbols(file: &CppFile) -> Vec<Symbol> {
    file.symbols.clone()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(text: &str) -> CppFile {
        parser::parse(text)
    }

    #[test]
    fn symbols_include_top_level_and_members() {
        let file = parse("class Foo {\n  void bar() {}\n}\n\nvoid baz() {}\n");
        let symbols = symbols(&file);
        let names: Vec<&str> = symbols.iter().map(|s| s.name.as_str()).collect();
        assert!(names.contains(&"Foo"));
        assert!(names.contains(&"bar"));
        assert!(names.contains(&"baz"));
        let member = symbols.iter().find(|s| s.name == "bar").unwrap();
        assert_eq!(member.scope.as_deref(), Some("Foo"));
    }
}
