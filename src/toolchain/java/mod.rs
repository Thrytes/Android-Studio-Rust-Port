//! Rust-native Java analysis: lexer, parser, symbols.
//!
//! Mirrors the Kotlin toolchain module so the LSP server and studio panels
//! can treat both languages through one shared analysis interface.

pub mod lexer;
pub mod parser;

pub use parser::{ClassDecl, Declaration, DeclarationKind, FieldDecl, FunctionDecl, JavaFile, Member, Param};

use crate::native_toolchain::{Symbol, SymbolKind};

/// Build a symbol list from a parsed Java file.
pub fn symbols(file: &JavaFile) -> Vec<Symbol> {
    let mut symbols = Vec::new();
    for decl in &file.declarations {
        match decl {
            Declaration::Class(c) => {
                let kind = match c.kind {
                    DeclarationKind::Interface => SymbolKind::Interface,
                    DeclarationKind::Enum => SymbolKind::Enum,
                    DeclarationKind::Record => SymbolKind::Class,
                    DeclarationKind::Class => SymbolKind::Class,
                };
                symbols.push(Symbol {
                    name: c.name.clone(),
                    kind,
                    span: c.span,
                    name_span: c.name_span,
                    scope: None,
                });
                let class_scope = Some(c.name.clone());
                for member in &c.members {
                    symbols.extend(member_symbols(member, class_scope.as_deref()));
                }
            }
        }
    }
    symbols
}

fn member_symbols(member: &Member, scope: Option<&str>) -> Vec<Symbol> {
    match member {
        Member::Function(f) => vec![Symbol {
            name: f.name.clone(),
            kind: SymbolKind::Function,
            span: f.span,
            name_span: f.name_span,
            scope: scope.map(|s| s.to_string()),
        }],
        Member::Field(f) => vec![Symbol {
            name: f.name.clone(),
            kind: SymbolKind::Property,
            span: f.span,
            name_span: f.name_span,
            scope: scope.map(|s| s.to_string()),
        }],
        Member::Constructor(span) => vec![Symbol {
            name: "<init>".to_string(),
            kind: SymbolKind::Constructor,
            span: *span,
            name_span: *span,
            scope: scope.map(|s| s.to_string()),
        }],
        Member::Other(_) => Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(text: &str) -> JavaFile {
        parser::parse(text)
    }

    #[test]
    fn symbols_include_top_level_and_members() {
        let file = parse("class Foo {\n  private int id;\n  public void run() {}\n}\n");
        let symbols = symbols(&file);
        let names: Vec<&str> = symbols.iter().map(|s| s.name.as_str()).collect();
        assert!(names.contains(&"Foo"));
        assert!(names.contains(&"id"));
        assert!(names.contains(&"run"));
        let member = symbols.iter().find(|s| s.name == "run").unwrap();
        assert_eq!(member.scope.as_deref(), Some("Foo"));
    }
}
