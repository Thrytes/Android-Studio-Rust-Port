//! Auto-import support for types that share one short name.
//!
//! When several packages declare a class with the same simple name, the editor
//! must either import the only candidate or ask the user which one to import.
//! This module collects candidates from open files, decides whether an import
//! is missing, formats the chooser labels and inserts the chosen import.
//!
//! Everything is line oriented and string based; lines are 1-based. It uses
//! only `std` so it can be compiled and tested as its own crate root.

/// One declaration of the requested short name, with its 1-based source line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Candidate {
    pub package: String,
    pub fq_name: String,
    pub path: String,
    pub line: usize,
}

/// Every declaration of `short_name` in `files`, deduplicated and sorted.
///
/// One candidate is produced per declaration, so a file may contribute several
/// before deduplication. Entries are sorted by package then path (line breaks
/// ties) and only the first path for a fully qualified name is kept.
pub fn candidates(files: &[(String, &str)], short_name: &str) -> Vec<Candidate> {
    if short_name.is_empty() {
        return Vec::new();
    }
    let mut found = Vec::new();
    for (path, content) in files {
        let package = package_of(content).unwrap_or_default();
        let fq_name = qualify(&package, short_name);
        for (index, line) in content.lines().enumerate() {
            if declaration_name(line) == Some(short_name) {
                found.push(Candidate {
                    package: package.clone(),
                    fq_name: fq_name.clone(),
                    path: path.clone(),
                    line: index + 1,
                });
            }
        }
    }
    // Sort before deduplicating so the surviving path is deterministic instead
    // of depending on the order the caller passed the files in.
    found.sort_by(|a, b| {
        a.package
            .cmp(&b.package)
            .then_with(|| a.path.cmp(&b.path))
            .then_with(|| a.line.cmp(&b.line))
    });
    found.dedup_by(|a, b| a.fq_name == b.fq_name);
    found
}

/// Whether `text` uses `short_name` but does not import it.
///
/// A wildcard import binds no short name, and an aliased import binds the alias,
/// so neither satisfies a use of `short_name`.
pub fn needs_import(text: &str, short_name: &str) -> bool {
    if short_name.is_empty() {
        return false;
    }
    let mut used = false;
    for line in text.lines() {
        match import_parts(line) {
            Some((_, bound)) => {
                if bound == short_name {
                    return false;
                }
            }
            None => {
                if contains_word(line, short_name) {
                    used = true;
                }
            }
        }
    }
    used
}

/// Display labels for the import chooser: `fq_name  (path:line)`.
pub fn prompt(candidates: &[Candidate]) -> Vec<String> {
    candidates
        .iter()
        .map(|candidate| {
            format!(
                "{}  ({}:{})",
                candidate.fq_name, candidate.path, candidate.line
            )
        })
        .collect()
}

/// Insert `import <fq_name>` into `text`, keeping the import block sorted.
///
/// Without an import block the line goes right after the package declaration,
/// or at the top of the file. An import of the same fully qualified name (with
/// or without a semicolon or alias) makes this a no-op. Line endings and a
/// missing final newline are preserved.
pub fn insert_import(text: &str, candidate: &Candidate) -> String {
    let ending = if text.contains("\r\n") { "\r\n" } else { "\n" };
    let import_line = format!("import {}", candidate.fq_name);
    let pieces: Vec<&str> = text.split_inclusive('\n').collect();

    if pieces
        .iter()
        .any(|piece| import_parts(piece).map_or(false, |(path, _)| path == candidate.fq_name))
    {
        return text.to_string();
    }

    let import_indices: Vec<usize> = pieces
        .iter()
        .enumerate()
        .filter(|(_, piece)| import_parts(piece).is_some())
        .map(|(index, _)| index)
        .collect();

    let insert_at = if let Some(&last) = import_indices.last() {
        // First existing import that sorts after the new one; otherwise append
        // to the end of the block.
        import_indices
            .iter()
            .copied()
            .find(|&index| import_path(pieces[index]) > candidate.fq_name.as_str())
            .unwrap_or(last + 1)
    } else if let Some(package_index) = pieces.iter().position(|piece| is_package_line(piece)) {
        package_index + 1
    } else {
        0
    };

    let mut result = String::with_capacity(text.len() + import_line.len() + ending.len());
    for (index, piece) in pieces.iter().enumerate() {
        if index == insert_at {
            // Never glue the new import onto a line that had no terminator.
            if !result.is_empty() && !result.ends_with('\n') {
                result.push_str(ending);
            }
            result.push_str(&import_line);
            result.push_str(ending);
        }
        result.push_str(piece);
    }
    if insert_at == pieces.len() {
        if !result.is_empty() && !result.ends_with('\n') {
            result.push_str(ending);
        }
        result.push_str(&import_line);
        // Keep a file's habit: a final newline stays, its absence stays absent.
        if text.ends_with('\n') || text.is_empty() {
            result.push_str(ending);
        }
    }
    result
}

/// The only candidate when there is exactly one; `None` when the caller must
/// prompt or when there is nothing to do.
///
/// An already imported short name resolves to `None` even if several types
/// share it: the file already compiles against one of them.
pub fn resolve(files: &[(String, &str)], text: &str, short_name: &str) -> Option<Candidate> {
    if !needs_import(text, short_name) {
        return None;
    }
    let mut found = candidates(files, short_name);
    if found.len() == 1 {
        found.pop()
    } else {
        None
    }
}

/// Fully qualified name for `short_name`; the default package stays bare.
fn qualify(package: &str, short_name: &str) -> String {
    if package.is_empty() {
        short_name.to_string()
    } else {
        format!("{}.{}", package, short_name)
    }
}

/// Package declared by `text`, or `None` for the default package.
fn package_of(text: &str) -> Option<String> {
    text.lines().find_map(|line| {
        let code = code_part(line).trim();
        let rest = code.strip_prefix("package")?;
        if !rest.starts_with(|c: char| c.is_whitespace()) {
            return None;
        }
        let name = rest
            .trim_start()
            .split(|c: char| c == ';' || c.is_whitespace())
            .next()
            .unwrap_or("");
        if name.is_empty() {
            None
        } else {
            Some(name.to_string())
        }
    })
}

/// Whether this line is a `package` declaration (not a mention in code).
fn is_package_line(line: &str) -> bool {
    let code = code_part(line).trim();
    code.strip_prefix("package")
        .map_or(false, |rest| rest.starts_with(|c: char| c.is_whitespace()))
}

/// Name declared by a `class`/`interface`/`object`/`enum`/`record` keyword.
fn declaration_name(line: &str) -> Option<&str> {
    let code = code_part(line);
    let mut tokens = code
        .split(|c: char| !is_ident_char(c))
        .filter(|token| !token.is_empty());
    while let Some(token) = tokens.next() {
        if !is_type_keyword(token) {
            continue;
        }
        // `enum class Foo` puts a second keyword between the first and the name.
        for next in tokens.by_ref() {
            if is_type_keyword(next) {
                continue;
            }
            return Some(next);
        }
    }
    None
}

/// Declaration keywords that can introduce a type name.
fn is_type_keyword(token: &str) -> bool {
    matches!(token, "class" | "interface" | "object" | "enum" | "record")
}

/// `(dotted path, bound name)` for an import line; a wildcard binds `*`.
fn import_parts(line: &str) -> Option<(&str, &str)> {
    let text = line.trim();
    let rest = text.strip_prefix("import")?;
    if !rest.starts_with(|c: char| c.is_whitespace()) {
        return None;
    }
    let rest = rest.trim_start();
    // Java member imports bind the member name after `static`.
    let rest = match rest.strip_prefix("static") {
        Some(tail) if tail.starts_with(|c: char| c.is_whitespace()) => tail.trim_start(),
        _ => rest,
    };
    let rest = rest.trim_end_matches(';').trim();
    let mut words = rest.split_whitespace();
    let path = words.next()?;
    let bound = match (words.next(), words.next()) {
        // Kotlin aliasing: `import a.B as C` puts `C` in scope.
        (Some("as"), Some(alias)) => alias,
        _ => path.rsplit('.').next().unwrap_or(path),
    };
    Some((path, bound))
}

/// Dotted path of an import line, or `""` when the line is not an import.
fn import_path(line: &str) -> &str {
    import_parts(line).map_or("", |(path, _)| path)
}

/// Code before any line comment; block-comment lines are dropped entirely.
fn code_part(line: &str) -> &str {
    let line = match line.find("//") {
        Some(index) => &line[..index],
        None => line,
    };
    let trimmed = line.trim_start();
    if trimmed.starts_with('*') || trimmed.starts_with("/*") {
        return "";
    }
    line
}

/// Whole-word search, so `Foo` is not satisfied by `FooBar`.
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

/// Characters that can continue a Java/Kotlin identifier.
fn is_ident_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_' || c == '$'
}

/// Whether the adjacent character (if any) continues an identifier.
fn continues_identifier(c: Option<char>) -> bool {
    c.map_or(false, is_ident_char)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn candidate(fq_name: &str, path: &str, line: usize) -> Candidate {
        let package = fq_name
            .rsplit_once('.')
            .map_or(String::new(), |(package, _)| package.to_string());
        Candidate {
            package,
            fq_name: fq_name.to_string(),
            path: path.to_string(),
            line,
        }
    }

    #[test]
    fn candidates_come_from_every_file_with_package_and_line() {
        let files = vec![
            (
                "app/src/A.java".to_string(),
                "package com.one;\n\npublic class Foo {}\n",
            ),
            (
                "lib/B.kt".to_string(),
                "package com.two\n\ninternal object Foo\n",
            ),
        ];
        let found = candidates(&files, "Foo");
        assert_eq!(found.len(), 2);
        assert_eq!(found[0], candidate("com.one.Foo", "app/src/A.java", 3));
        assert_eq!(found[1], candidate("com.two.Foo", "lib/B.kt", 3));
    }

    #[test]
    fn duplicate_fully_qualified_names_keep_one_candidate() {
        let files = vec![
            (
                "b/Foo.java".to_string(),
                "package com.one;\nclass Foo {}\n",
            ),
            (
                "a/Foo.java".to_string(),
                "package com.one;\ninterface Foo {}\n",
            ),
        ];
        let found = candidates(&files, "Foo");
        assert_eq!(found.len(), 1);
        // Sorted by package then path, so the first path wins the dedupe.
        assert_eq!(found[0].path, "a/Foo.java");
    }

    #[test]
    fn every_declaration_keyword_is_recognized() {
        for line in [
            "class Foo",
            "interface Foo",
            "object Foo",
            "enum Foo",
            "enum class Foo",
            "public record Foo(int value)",
        ] {
            assert_eq!(declaration_name(line), Some("Foo"), "line: {}", line);
        }
        assert_eq!(declaration_name("class FooBar"), Some("FooBar"));
        assert_eq!(declaration_name("// class Foo"), None);
    }

    #[test]
    fn needs_import_tracks_whole_word_use_and_missing_import() {
        assert!(needs_import("class A { Foo value; }", "Foo"));
        assert!(!needs_import("class A { FooBar value; }", "Foo"));
        assert!(!needs_import("class A { Bar value; }", "Foo"));
        assert!(!needs_import(
            "import com.one.Foo;\nclass A { Foo value; }",
            "Foo"
        ));
    }

    #[test]
    fn wildcard_import_does_not_count_as_importing_the_name() {
        assert!(needs_import(
            "import com.one.*;\nclass A { Foo value; }",
            "Foo"
        ));
    }

    #[test]
    fn insert_keeps_the_import_block_sorted() {
        let text = "package app;\n\nimport b.C;\nimport d.E;\n\nclass X {}\n";
        let out = insert_import(text, &candidate("c.D", "D.java", 1));
        assert_eq!(
            out,
            "package app;\n\nimport b.C;\nimport c.D\nimport d.E;\n\nclass X {}\n"
        );
        // The same import twice is a no-op.
        assert_eq!(insert_import(&out, &candidate("c.D", "D.java", 1)), out);
        // A path after the whole block goes last.
        assert_eq!(
            insert_import(text, &candidate("z.Z", "Z.java", 1)),
            "package app;\n\nimport b.C;\nimport d.E;\nimport z.Z\n\nclass X {}\n"
        );
    }

    #[test]
    fn insert_goes_after_the_package_when_there_is_no_import_block() {
        let text = "package app;\n\nclass X {}\n";
        let out = insert_import(text, &candidate("app.Foo", "Foo.java", 1));
        assert_eq!(out, "package app;\nimport app.Foo\n\nclass X {}\n");
    }

    #[test]
    fn insert_at_the_top_without_package_or_imports() {
        assert_eq!(
            insert_import("class X {}\n", &candidate("a.Foo", "Foo.java", 1)),
            "import a.Foo\nclass X {}\n"
        );
    }

    #[test]
    fn an_existing_import_with_a_semicolon_is_left_alone() {
        let text = "package app;\nimport a.Foo;\n";
        assert_eq!(insert_import(text, &candidate("a.Foo", "Foo.java", 1)), text);
    }

    #[test]
    fn insert_preserves_crlf_and_a_missing_final_newline() {
        let text = "package app;\r\n\r\nclass X {}";
        let out = insert_import(text, &candidate("app.Foo", "Foo.java", 1));
        assert_eq!(out, "package app;\r\nimport app.Foo\r\n\r\nclass X {}");
    }

    #[test]
    fn resolve_returns_the_only_candidate() {
        let files = vec![(
            "Foo.java".to_string(),
            "package com.one;\nclass Foo {}\n",
        )];
        let found = resolve(&files, "class A { Foo value; }", "Foo");
        assert_eq!(found.map(|candidate| candidate.fq_name), Some("com.one.Foo".to_string()));
    }

    #[test]
    fn resolve_is_none_when_several_candidates_need_a_prompt() {
        let files = vec![
            (
                "A.java".to_string(),
                "package com.one;\nclass Foo {}\n",
            ),
            (
                "B.java".to_string(),
                "package com.two;\nclass Foo {}\n",
            ),
        ];
        assert!(resolve(&files, "class A { Foo value; }", "Foo").is_none());
    }

    #[test]
    fn resolve_is_none_when_already_imported() {
        let files = vec![(
            "Foo.java".to_string(),
            "package com.one;\nclass Foo {}\n",
        )];
        assert!(resolve(&files, "import com.one.Foo;\nFoo value;", "Foo").is_none());
    }

    #[test]
    fn prompt_labels_show_qualified_name_and_location() {
        let found = vec![candidate("com.one.Foo", "src/Foo.java", 7)];
        assert_eq!(prompt(&found), vec!["com.one.Foo  (src/Foo.java:7)"]);
    }
}
