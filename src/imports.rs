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

/// Bound names that more than one import would provide.
///
/// Removing either import of a shared name could silently change which class a
/// reference resolves to, so Optimize Imports treats every such import as
/// risky. Wildcards are excluded: `*` is not a simple name and is never removed.
pub fn ambiguous_removals(text: &str, extension: &str) -> Vec<String> {
    let imports = parse_imports(text, extension);
    let mut seen: HashSet<&str> = HashSet::new();
    let mut ambiguous = Vec::new();
    for import in &imports {
        if import.name == "*" {
            continue;
        }
        if !seen.insert(import.name.as_str()) {
            push_unique(&mut ambiguous, &import.name);
        }
    }
    ambiguous
}

/// Bound names introduced by an `as` alias.
///
/// An alias binds a name the user chose, so `import x.y.Z as W` is never
/// removed automatically even when `W` looks unused.
pub fn aliased_imports(text: &str, extension: &str) -> Vec<String> {
    if !is_supported(extension) {
        return Vec::new();
    }
    let mut aliases = Vec::new();
    for line in text.lines() {
        if let Some((_, Some(alias))) = import_parts(line) {
            push_unique(&mut aliases, alias);
        }
    }
    aliases
}

/// Whether `import` has an implicit use in `text`.
///
/// True when the simple name appears in code - comments and string or char
/// literals do not count - or when the import is a wildcard, which this module
/// never removes. Import lines themselves are not uses.
pub fn implicit_uses(text: &str, import: &str) -> bool {
    let name = simple_name(import);
    if name == "*" {
        return true;
    }
    if name.is_empty() {
        return false;
    }
    let import_lines: HashSet<usize> = text
        .lines()
        .enumerate()
        .filter(|(index, line)| parse_import_line(line, index + 1).is_some())
        .map(|(index, _)| index + 1)
        .collect();
    let in_code = code_only(text)
        .lines()
        .enumerate()
        .filter(|(index, _)| !import_lines.contains(&(index + 1)))
        .any(|(_, line)| contains_word(line, name));
    // A Kotlin string template is code hiding inside a string literal:
    // `"$name"` really references `name`, so it counts as an implicit use.
    let in_template = text
        .lines()
        .enumerate()
        .filter(|(index, _)| !import_lines.contains(&(index + 1)))
        .any(|(_, line)| template_use(line, name));
    in_code || in_template
}

/// Unused imports that can be removed without changing resolution, with lines.
///
/// Same check as `safe_unused`, but keeps each import's 1-based line so an
/// editor can delete exactly those lines.
pub fn safe_unused_imports(text: &str, extension: &str) -> Vec<Import> {
    let ambiguous = ambiguous_removals(text, extension);
    let aliased = aliased_imports(text, extension);
    let mut safe: Vec<Import> = Vec::new();
    for import in unused_imports(text, extension) {
        if ambiguous.contains(&import.name)
            || aliased.contains(&import.name)
            || implicit_uses(text, &import.name)
        {
            continue;
        }
        if !safe.iter().any(|existing| existing.name == import.name) {
            safe.push(import);
        }
    }
    safe
}

/// Unused imports that can be removed without changing resolution.
///
/// Every import rejected here is ambiguous (another import binds the same
/// name), aliased, or still has an implicit use in code.
pub fn safe_unused(text: &str, extension: &str) -> Vec<String> {
    safe_unused_imports(text, extension)
        .into_iter()
        .map(|import| import.name)
        .collect()
}

/// Apply Optimize Imports to one file: remove only what `safe_unused` allows.
///
/// Ambiguous names, aliases and implicit uses stay because removing them
/// could change which symbol a reference resolves to. Untouched lines are
/// copied verbatim (see `remove_lines`).
pub fn optimize(text: &str, extension: &str) -> String {
    let lines: Vec<usize> = safe_unused_imports(text, extension)
        .iter()
        .map(|import| import.line)
        .collect();
    remove_lines(text, &lines)
}

/// Unused imports whose removal is not safe.
///
/// Together with `safe_unused` this partitions the names reported by
/// `unused_imports`: each name lands in exactly one of the two lists.
pub fn risky_removals(text: &str, extension: &str) -> Vec<String> {
    let safe = safe_unused(text, extension);
    let mut risky = Vec::new();
    for import in unused_imports(text, extension) {
        if !safe.contains(&import.name) {
            push_unique(&mut risky, &import.name);
        }
    }
    risky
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
    let (path, alias) = import_parts(line)?;
    // Kotlin aliasing puts the alias in scope; static imports bind the member.
    let name = alias.unwrap_or_else(|| simple_name(path));
    if name.is_empty() {
        return None;
    }
    Some(Import {
        name: name.to_string(),
        line: line_number,
    })
}

/// Dotted path and optional `as` alias of one import statement.
fn import_parts(line: &str) -> Option<(&str, Option<&str>)> {
    let text = strip_comment(line).trim();
    let text = strip_keyword(text, "import")?;
    // Java static imports bind the member, not the class: `...C.x;` -> `x`.
    let text = strip_keyword(text, "static").unwrap_or(text);
    let text = text.trim_end_matches(';').trim();
    let mut words = text.split_whitespace();
    let path = words.next()?;
    // Kotlin aliasing: `import a.b.C as D` puts `D` in scope, not `C`.
    let alias = match (words.next(), words.next()) {
        (Some("as"), Some(alias)) => Some(alias),
        _ => None,
    };
    Some((path, alias))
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

/// Whether `name` occurs in `lines` as a whole identifier or a `$name` template.
fn appears_in(lines: &[&str], name: &str) -> bool {
    lines
        .iter()
        .any(|line| contains_word(line, name) || template_use(line, name))
}

/// Whether `name` is referenced by a Kotlin string template: `"$name"`.
///
/// `$` in front of a simple name starts a template, so it is a use even though
/// the surrounding string is not code. An escaped `\$name` matches too, which
/// can only keep an import that might be removed - never the reverse.
fn template_use(haystack: &str, name: &str) -> bool {
    if name.is_empty() {
        return false;
    }
    let needle = format!("${name}");
    let simple = haystack.match_indices(needle.as_str()).any(|(index, _)| {
        !continues_identifier(haystack[index + needle.len()..].chars().next())
    });
    simple || braced_template_uses(haystack, name)
}

/// Whether `name` occurs inside a `${...}` template expression.
///
/// The braces are matched with a depth counter so `${map[key]}` and nested
/// lambdas stay in one expression; a missing closing brace scans to the end.
fn braced_template_uses(haystack: &str, name: &str) -> bool {
    let mut rest = haystack;
    while let Some(index) = rest.find("${") {
        let after = &rest[index + 2..];
        let mut depth = 1usize;
        let mut end = after.len();
        for (offset, c) in after.char_indices() {
            match c {
                '{' => depth += 1,
                '}' => {
                    depth -= 1;
                    if depth == 0 {
                        end = offset;
                        break;
                    }
                }
                _ => {}
            }
        }
        if contains_word(&after[..end], name) {
            return true;
        }
        rest = &after[end..];
    }
    false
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

/// Append `name` unless it is already present.
fn push_unique(names: &mut Vec<String>, name: &str) {
    if !names.iter().any(|existing| existing == name) {
        names.push(name.to_string());
    }
}

/// Replace comments and string or char literals with spaces, keeping newlines.
///
/// The result has the same line structure as `text`, so callers can drop
/// import lines by number and then search identifiers in real code only.
fn code_only(text: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    let mut result = String::with_capacity(text.len());
    let mut index = 0;
    while index < chars.len() {
        let c = chars[index];
        if c == '/' && chars.get(index + 1) == Some(&'/') {
            while index < chars.len() && chars[index] != '\n' {
                index += 1;
            }
        } else if c == '/' && chars.get(index + 1) == Some(&'*') {
            index += 2;
            while index < chars.len() {
                if chars[index] == '\n' {
                    result.push('\n');
                }
                if chars[index] == '*' && chars.get(index + 1) == Some(&'/') {
                    index += 2;
                    break;
                }
                index += 1;
            }
        } else if c == '"' {
            // `"""` opens a Java text block or Kotlin raw string, where quotes
            // only end the literal in triples and backslashes are not escapes.
            let triple =
                chars.get(index + 1) == Some(&'"') && chars.get(index + 2) == Some(&'"');
            index += if triple { 3 } else { 1 };
            while index < chars.len() {
                if chars[index] == '\n' {
                    result.push('\n');
                }
                if !triple && chars[index] == '\\' {
                    index += 2;
                    continue;
                }
                if chars[index] == '"' {
                    if !triple {
                        index += 1;
                        break;
                    }
                    if chars.get(index + 1) == Some(&'"') && chars.get(index + 2) == Some(&'"') {
                        index += 3;
                        break;
                    }
                }
                index += 1;
            }
        } else if c == '\'' {
            index += 1;
            while index < chars.len() {
                if chars[index] == '\n' {
                    break;
                }
                if chars[index] == '\\' {
                    index += 2;
                    continue;
                }
                if chars[index] == '\'' {
                    index += 1;
                    break;
                }
                index += 1;
            }
        } else {
            result.push(c);
            index += 1;
        }
    }
    result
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

    #[test]
    fn ambiguous_names_are_never_removed() {
        let source = "import a.b.C;\nimport x.y.C;\nimport z.W;\n\nclass A {}\n";
        assert_eq!(ambiguous_removals(source, "java"), vec!["C"]);

        // An alias binds a name too, so it can collide with a plain import.
        assert_eq!(
            ambiguous_removals("import a.C as D;\nimport b.D;\n", "kt"),
            vec!["D"]
        );

        // A wildcard is not a simple name and never competes by name.
        assert!(ambiguous_removals("import a.*;\nimport b.*;\n", "kt").is_empty());
        assert!(ambiguous_removals(source, "py").is_empty());
    }

    #[test]
    fn aliased_imports_bind_the_alias() {
        let source = "import com.example.Widget as W\nimport a.b.C;\n";
        assert_eq!(aliased_imports(source, "kt"), vec!["W"]);
        assert!(aliased_imports("import a.b.C;\n", "java").is_empty());
        assert!(aliased_imports(source, "txt").is_empty());
    }

    #[test]
    fn implicit_uses_ignore_comments_and_strings() {
        let used = "import a.b.List;\n\nList x;\n";
        assert!(implicit_uses(used, "List"));
        assert!(implicit_uses(used, "a.b.List"));

        assert!(!implicit_uses(
            "import a.b.List;\n\n// List in a comment\n",
            "List"
        ));
        assert!(!implicit_uses(
            "import a.b.List;\n/*\nList\n*/\n",
            "List"
        ));
        assert!(!implicit_uses(
            "import a.b.List;\n\nString s = \"List\";\n",
            "List"
        ));
        // An escaped quote must not end the string early.
        assert!(!implicit_uses(
            "import a.b.List;\nString s = \"a\\\"List\";\n",
            "List"
        ));

        // The import line itself is not a use.
        assert!(!implicit_uses("import a.b.List;\n", "List"));
        // Wildcards are always implicit.
        assert!(implicit_uses("", "a.b.*"));
        assert!(implicit_uses("", "*"));
    }

    #[test]
    fn safe_and_risky_partition_unused_imports() {
        let source = "\
import java.util.List;
import java.util.Map;
import a.b.C;
import x.y.C;
import com.example.Widget as W;

class Main {
    List<String> names;
}
";
        assert_eq!(safe_unused(source, "java"), vec!["Map"]);
        assert_eq!(risky_removals(source, "java"), vec!["C", "W"]);
        assert!(safe_unused("import a.b.C;\n", "py").is_empty());
    }

    #[test]
    fn string_template_counts_as_an_implicit_use() {
        let source = "import a.b.name\nimport a.b.unused\n\nval s = \"$name\"\n";
        assert_eq!(names(&unused_imports(source, "kt")), vec!["unused"]);
        assert!(implicit_uses(source, "name"));

        // The template name must end there: `$names` is a different reference.
        assert!(!implicit_uses("val s = \"$names\"\n", "name"));
        // Braced templates are ordinary code inside the braces.
        assert!(implicit_uses("val s = \"${name}\"\n", "name"));
    }

    #[test]
    fn safe_unused_imports_keeps_lines_and_optimize_applies_them() {
        let source = "\
import java.util.List;\r
import java.util.Map;\r
import a.b.C;\r
import x.y.C;\r
import com.example.Widget as W;\r
\r
class Main {\r
    List<String> names;\r
}\r
";
        let safe = safe_unused_imports(source, "java");
        assert_eq!(safe.len(), 1);
        assert_eq!(safe[0].name, "Map");
        assert_eq!(safe[0].line, 2);

        let cleaned = optimize(source, "java");
        assert!(cleaned.contains("import java.util.List;"));
        assert!(!cleaned.contains("import java.util.Map;"));
        // Ambiguous and aliased imports must survive an optimize.
        assert!(cleaned.contains("import a.b.C;"));
        assert!(cleaned.contains("import x.y.C;"));
        assert!(cleaned.contains("import com.example.Widget as W;"));
        // Only the safe line goes; every other byte, CRLF included, stays.
        assert_eq!(cleaned, source.replace("import java.util.Map;\r\n", ""));
        assert_eq!(optimize(source, "py"), source);
    }

    #[test]
    fn optimize_never_removes_wildcards_and_handles_duplicates() {
        let source = "import a.b.*;\nimport a.b.C;\n\nclass A {}\n";
        assert_eq!(optimize(source, "java"), "import a.b.*;\n\nclass A {}\n");

        // Two imports of the same name are ambiguous, so neither is removed.
        let duplicate = "import a.b.C;\nimport a.b.C;\n\nclass A {}\n";
        assert_eq!(optimize(duplicate, "java"), duplicate);
    }
}
