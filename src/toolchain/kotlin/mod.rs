//! Rust-native Kotlin analysis: lexer, parser, symbols.
//!
//! This is the shared, self-contained Kotlin subset used by the Kotlin LSP
//! server and by the studio's local analysis panels. It never touches a real
//! Kotlin compiler; it is a best-effort reader of source text.

pub mod lexer;
pub mod parser;

pub use parser::{Declaration, DeclarationKind, KotlinFile, Member, PropertyDecl, FunctionDecl, ClassDecl};

use super::{Symbol, SymbolKind};

/// Build a symbol list from a parsed Kotlin file.
pub fn symbols(file: &KotlinFile) -> Vec<Symbol> {
    let mut symbols = Vec::new();
    for import in &file.imports {
        symbols.push(Symbol {
            name: import.name.clone(),
            kind: SymbolKind::Import,
            span: import.span,
            name_span: import.span,
            scope: None,
        });
    }
    for decl in &file.decls {
        match decl {
            Declaration::Class(c) => {
                let kind = match c.kind {
                    DeclarationKind::Interface => SymbolKind::Interface,
                    DeclarationKind::Object => SymbolKind::Object,
                    DeclarationKind::Enum => SymbolKind::Enum,
                    DeclarationKind::DataClass => SymbolKind::DataClass,
                    DeclarationKind::AnnotationClass => SymbolKind::Annotation,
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
            Declaration::Function(f) => {
                symbols.push(Symbol {
                    name: f.name.clone(),
                    kind: SymbolKind::Function,
                    span: f.span,
                    name_span: f.name_span,
                    scope: None,
                });
            }
            Declaration::Property(p) => {
                symbols.push(Symbol {
                    name: p.name.clone(),
                    kind: SymbolKind::Property,
                    span: p.span,
                    name_span: p.name_span,
                    scope: None,
                });
            }
            Declaration::TypeAlias(t) => {
                symbols.push(Symbol {
                    name: t.name.clone(),
                    kind: SymbolKind::TypeAlias,
                    span: t.span,
                    name_span: t.name_span,
                    scope: None,
                });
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
        Member::Property(p) => vec![Symbol {
            name: p.name.clone(),
            kind: SymbolKind::Property,
            span: p.span,
            name_span: p.name_span,
            scope: scope.map(|s| s.to_string()),
        }],
        Member::Constructor(span) => vec![Symbol {
            name: "<init>".to_string(),
            kind: SymbolKind::Constructor,
            span: *span,
            name_span: *span,
            scope: scope.map(|s| s.to_string()),
        }],
        Member::NestedClass(c) => class_symbols(c, scope),
        Member::Other(_) => Vec::new(),
    }
}

/// Symbols for a nested class and its members, scoped to the parent class.
fn class_symbols(c: &ClassDecl, scope: Option<&str>) -> Vec<Symbol> {
    let kind = match c.kind {
        DeclarationKind::Interface => SymbolKind::Interface,
        DeclarationKind::Object => SymbolKind::Object,
        DeclarationKind::Enum => SymbolKind::Enum,
        DeclarationKind::DataClass => SymbolKind::DataClass,
        DeclarationKind::AnnotationClass => SymbolKind::Annotation,
        DeclarationKind::Class => SymbolKind::Class,
    };
    let mut symbols = vec![Symbol {
        name: c.name.clone(),
        kind,
        span: c.span,
        name_span: c.name_span,
        scope: scope.map(|s| s.to_string()),
    }];
    let nested_scope = Some(c.name.clone());
    for member in &c.members {
        symbols.extend(member_symbols(member, nested_scope.as_deref()));
    }
    symbols
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(text: &str) -> KotlinFile {
        parser::parse(text)
    }

    #[test]
    fn symbols_include_top_level_and_members() {
        let file = parse("class Foo {\n  val x = 1\n  fun bar() {}\n}\n\nfun top() {}\n");
        let symbols = symbols(&file);
        let names: Vec<&str> = symbols.iter().map(|s| s.name.as_str()).collect();
        assert!(names.contains(&"Foo"));
        assert!(names.contains(&"x"));
        assert!(names.contains(&"bar"));
        assert!(names.contains(&"top"));
        let member = symbols.iter().find(|s| s.name == "bar").unwrap();
        assert_eq!(member.scope.as_deref(), Some("Foo"));
    }

    #[test]
    fn nested_classes_and_imports_are_symbols() {
        let text = "package com.example\n\nimport com.example.Foo\n\nclass Outer {\n  inner class Inner {\n    val id: Int = 1\n  }\n}\n";
        let file = parse(text);
        let symbols = symbols(&file);
        let names: Vec<&str> = symbols.iter().map(|s| s.name.as_str()).collect();
        assert!(names.contains(&"Inner"), "missing Inner in {names:?}");
        assert!(names.contains(&"com.example.Foo"), "missing import in {names:?}");
        let inner = symbols.iter().find(|s| s.name == "Inner").unwrap();
        assert_eq!(inner.scope.as_deref(), Some("Outer"));
        let inner_member = symbols.iter().find(|s| s.name == "id").unwrap();
        assert_eq!(inner_member.scope.as_deref(), Some("Inner"));
    }

    #[test]
    fn annotations_are_captured() {
        let file = parse("@Composable\nfun Greeting() {}\n");
        let decl = file
            .decls
            .iter()
            .find_map(|d| match d {
                Declaration::Function(f) => Some(f),
                _ => None,
            })
            .unwrap();
        assert_eq!(decl.annotations.len(), 1);
        assert_eq!(decl.annotations[0].name, "Composable");
    }
}
