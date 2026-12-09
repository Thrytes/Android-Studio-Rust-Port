//! Import parsing and cleanup for the editor's Optimize Imports command.
//!
//! Java and Kotlin import syntax is close enough to share one parser: the only
//! differences that matter here are the optional trailing semicolon (Java), the
//! `static` member import (Java) and `as` aliases (Kotlin).
//!
//! Everything is string/char based. No function here indexes bytes it did not
//! get from `str` itself, so non-ASCII identifiers cannot split a UTF-8 code
//! point and no input makes this module panic.

use std::collections::HashSet;

/// One import statement: the name bound in code and its 1-based source line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Import {
    pub name: String,
    pub line: usize,
}

/// Parse every import statement in `text`.
///
/// `extension` is the bare file suffix (`java`, `kt`, `kts`); any other value
/// yields no imports so callers can pass every open document without checking.
pub fn parse_imports(text: &str, extension: &str) -> Vec<Import> {
    if !is_supported(extension) {
        return Vec::new();
    }
    text.lines()
        .enumerate()
        .filter_map(|(index, line)| parse_import_line(line, index + 1))
        .collect()
}

/// Imports whose bound name never appears in the code.
///
/// Wildcards are kept: removing `import a.b.*` would need to know every symbol
/// the package provides, which this module deliberately does not try to do.
pub fn unused_imports(text: &str, extension: &str) -> Vec<Import> {
    let imports = parse_imports(text, extension);
    if imports.is_empty() {
        return Vec::new();
    }
    // Names mentioned only by another import line are not uses, so drop every
    // line that parsed as an import before searching for identifiers.
    let import_lines: HashSet<usize> = imports.iter().map(|import| import.line).collect();
    let code_lines: Vec<&str> = text
        .lines()
        .enumerate()
        .filter(|(index, _)| !import_lines.contains(&(index + 1)))
        .map(|(_, line)| line)
        .collect();
    imports
        .into_iter()
        .filter(|import| import.name != "*" && !appears_in(&code_lines, &import.name))
        .collect()
}

/// Remove the given 1-based `lines`, keeping every other byte of `text`.
///
/// `split_inclusive` keeps each line's own terminator (including CRLF), so the
/// untouched lines are copied verbatim and a missing final newline stays missing.
pub fn remove_lines(text: &str, lines: &[usize]) -> String {
    if lines.is_empty() {
        return text.to_string();
    }
    let removed: HashSet<usize> = lines.iter().copied().collect();
    let mut result = String::with_capacity(text.len());
    for (index, line) in text.split_inclusive('\n').enumerate() {
        if !removed.contains(&(index + 1)) {
            result.push_str(line);
        }
    }
    result
}

/// Whether Optimize Imports knows this file type.
fn is_supported(extension: &str) -> bool {
    matches!(extension, "java" | "kt" | "kts")
}

/// Parse one line, or `None` when it is not an import statement.
fn parse_import_line(line: &str, line_number: usize) -> Option<Import> {
    let text = strip_comment(line).trim();
    let text = strip_keyword(text, "import")?;
    // Java static imports bind the member, not the class: `...C.x;` -> `x`.
    let text = strip_keyword(text, "static").unwrap_or(text);
    let text = text.trim_end_matches(';').trim();
    let mut words = text.split_whitespace();
    let path = words.next()?;
    // Kotlin aliasing: `import a.b.C as D` puts `D` in scope, not `C`.
    let name = match (words.next(), words.next()) {
        (Some("as"), Some(alias)) => alias,
        _ => simple_name(path),
    };
    if name.is_empty() {
        return None;
    }
    Some(Import {
        name: name.to_string(),
        line: line_number,
    })
}

/// Strip `keyword` only when it is a whole word, so `importantValue` is code.
fn strip_keyword<'a>(text: &'a str, keyword: &str) -> Option<&'a str> {
    let tail = text.strip_prefix(keyword)?;
    match tail.chars().next() {
        Some(c) if c.is_whitespace() => Some(tail.trim_start()),
        _ => None,
    }
}

/// Drop `//` and `/*` comments so a trailing note cannot become part of a path.
fn strip_comment(line: &str) -> &str {
    let line = match line.find("//") {
        Some(index) => &line[..index],
        None => line,
    };
    match line.find("/*") {
        Some(index) => &line[..index],
        None => line,
    }
}

/// Last dotted segment: `a.b.C` -> `C`, `a.b.*` -> `*`.
fn simple_name(path: &str) -> &str {
    path.rsplit('.').next().unwrap_or(path)
}

/// Whether `name` occurs in `lines` as a whole identifier.
fn appears_in(lines: &[&str], name: &str) -> bool {
    lines.iter().any(|line| contains_word(line, name))
}

/// Whole-word search, so `List` is not satisfied by `ArrayList`.
fn contains_word(haystack: &str, needle: &str) -> bool {
    if needle.is_empty() {
        return false;
    }
    haystack.match_indices(needle).any(|(index, _)| {
        let before = haystack[..index].chars().next_back();
        let after = haystack[index + needle.len()..].chars().next();
        !continues_identifier(before) && !continues_identifier(after)
    })
}

/// Whether the adjacent character (if any) continues an identifier.
fn continues_identifier(c: Option<char>) -> bool {
    matches!(c, Some(c) if c.is_alphanumeric() || c == '_' || c == '$')
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(imports: &[Import]) -> Vec<&str> {
        imports.iter().map(|import| import.name.as_str()).collect()
    }

    #[test]
    fn java_keeps_used_imports_and_reports_unused_ones() {
        let source = "\
import java.util.List;
import java.util.Map;

class Main {
    List<String> names;
}
";
        let unused = unused_imports(source, "java");
        assert_eq!(names(&unused), vec!["Map"]);
        assert_eq!(unused[0].line, 2);
    }

    #[test]
    fn kotlin_alias_binds_the_alias_name() {
        let source = "import com.example.Widget as W\n\nfun build(): W = W()\n";
        assert_eq!(names(&parse_imports(source, "kt")), vec!["W"]);
        assert!(unused_imports(source, "kt").is_empty());

        let unused = unused_imports("import com.example.Widget as W\n", "kts");
        assert_eq!(names(&unused), vec!["W"]);
    }

    #[test]
    fn static_import_binds_the_member_name() {
        let source = "\
import static java.util.Collections.emptyList;

class A {
    Object value = emptyList();
}
";
        assert_eq!(names(&parse_imports(source, "java")), vec!["emptyList"]);
        assert!(unused_imports(source, "java").is_empty());

        let unused = unused_imports("import static java.util.Collections.emptyList;\n", "java");
        assert_eq!(names(&unused), vec!["emptyList"]);
    }

    #[test]
    fn wildcard_imports_are_never_unused() {
        let source = "import java.util.*;\n\nclass A {}\n";
        assert_eq!(names(&parse_imports(source, "java")), vec!["*"]);
        assert!(unused_imports(source, "java").is_empty());
    }

    #[test]
    fn a_name_seen_only_in_another_import_is_still_unused() {
        let source = "import a.b.C;\nimport x.y.C;\n\nclass A {}\n";
        assert_eq!(names(&unused_imports(source, "java")), vec!["C", "C"]);
    }

    #[test]
    fn remove_lines_keeps_the_rest_exact() {
        let source = "one\r\ntwo\r\nthree\r\nfour";
        assert_eq!(remove_lines(source, &[2, 4]), "one\r\nthree\r\n");

        // A file without a final newline must not gain one when earlier lines go.
        assert_eq!(remove_lines("one\ntwo\nthree", &[1, 2]), "three");
        assert_eq!(remove_lines(source, &[]), source);
    }

    #[test]
    fn unsupported_extensions_have_no_imports() {
        assert!(parse_imports("import a.b.C;\n", "py").is_empty());
        assert!(unused_imports("import a.b.C;\n", "txt").is_empty());
    }
}
