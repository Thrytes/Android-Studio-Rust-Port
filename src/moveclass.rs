//! Move Class / Move Package refactoring (parity item RS-067).
//!
//! [`plan`] finds the file that declares a type, works out its package, and
//! produces the line edits that move the type to a new package: the package
//! declaration in the moved file plus every import that named the old
//! location.
//!
//! Only explicit imports are repaired. A reference in the same package that
//! needs no import stays untouched - it remains valid only if that file moves
//! too, which this planner does not do.
//!
//! Everything is string/char based: paths are split on `/` or `\`, no byte
//! index is used that did not come from `str` itself, so non-ASCII identifiers
//! cannot split a UTF-8 code point.

/// A completed move: where the type came from, where it goes, and the edits.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MovePlan {
    pub source: String,
    pub target: String,
    pub edits: Vec<Edit>,
}

/// One line replacement, addressed by file and 1-based line number.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Edit {
    pub path: String,
    pub line: usize,
    pub before: String,
    pub after: String,
}

/// The package of `path`: its `package ...` declaration, or the directory
/// after a `src/main/kotlin` / `src/main/java` source root when it has none.
pub fn package_of(path: &str, text: &str) -> Option<String> {
    if let Some((_, _, name)) = package_declaration(text) {
        return Some(name);
    }
    package_from_path(path)
}

/// Plan moving `type_name` to `target_package`.
///
/// The first file that declares the type wins. Returns `None` when no file
/// declares it.
pub fn plan(files: &[(String, &str)], type_name: &str, target_package: &str) -> Option<MovePlan> {
    let declaring = files.iter().find(|file| declares_type(file.1, type_name))?;
    let source_path = declaring.0.as_str();
    let source_text = declaring.1;
    // A file outside a source root without a package line is in the default
    // package; only the path move is meaningful for it.
    let source = package_of(source_path, source_text).unwrap_or_default();
    let target = target_package.to_string();
    let mut edits = Vec::new();
    if source != target {
        if let Some((line, before, _)) = package_declaration(source_text) {
            edits.push(Edit {
                path: source_path.to_string(),
                line,
                before: before.to_string(),
                after: rewrite_package_line(before, &target),
            });
        }
        // Only explicit imports are repaired: a same-package reference without
        // an import stays valid only if its file moves too.
        for (path, text) in files.iter().map(|(path, text)| (path.as_str(), *text)) {
            if path == source_path {
                continue;
            }
            collect_import_edits(path, text, &source, type_name, &target, &mut edits);
        }
    }
    Some(MovePlan { source, target, edits })
}

/// Every file that declares `type_name`, in input order.
///
/// [`plan`] takes the first declaration; a caller that needs a reliable
/// identity (a move that must not touch an unrelated same-named type) refuses
/// when this returns more than one path.
pub fn declaring_files(files: &[(String, &str)], type_name: &str) -> Vec<String> {
    files
        .iter()
        .filter(|(_, text)| declares_type(text, type_name))
        .map(|(path, _)| path.clone())
        .collect()
}

/// The moved file's new path: target package as directories, file name kept.
pub fn moved_path(path: &str, target_package: &str) -> String {
    let name = path
        .rsplit(|c: char| c == '/' || c == '\\')
        .next()
        .unwrap_or(path);
    // Follow the input's separator style so Windows paths stay Windows paths.
    let separator = if path.contains('\\') { '\\' } else { '/' };
    let directory = target_package.replace('.', &separator.to_string());
    if directory.is_empty() {
        name.to_string()
    } else {
        format!("{directory}{separator}{name}")
    }
}

/// Apply `edits` to `text`, matching `before` lines by exact trimmed text.
///
/// One pass over the lines: each edit is used at most once and an edit never
/// sees the output of another, so overlapping edits cannot cascade. Every
/// unrelated line - and each line's own `\n` / `\r\n` terminator - is copied
/// verbatim.
pub fn apply_edits(text: &str, edits: &[Edit]) -> String {
    let mut used = vec![false; edits.len()];
    let mut result = String::with_capacity(text.len());
    for line in text.split_inclusive('\n') {
        let (content, ending) = split_line_ending(line);
        let mut replaced = false;
        for (index, edit) in edits.iter().enumerate() {
            if used[index] || content.trim() != edit.before.trim() {
                continue;
            }
            result.push_str(&edit.after);
            result.push_str(ending);
            used[index] = true;
            replaced = true;
            break;
        }
        if !replaced {
            result.push_str(line);
        }
    }
    result
}

/// Split a line (with its terminator) into content and the exact terminator.
fn split_line_ending(line: &str) -> (&str, &str) {
    if let Some(content) = line.strip_suffix("\r\n") {
        (content, "\r\n")
    } else if let Some(content) = line.strip_suffix('\n') {
        (content, "\n")
    } else {
        (line, "")
    }
}

/// The first `package ...` line: 1-based number, full line, parsed name.
fn package_declaration(text: &str) -> Option<(usize, &str, String)> {
    text.lines()
        .enumerate()
        .find_map(|(index, line)| parse_package_line(line).map(|name| (index + 1, line, name)))
}

/// Parse `package a.b` / `package a.b;` / `package a.b // note`.
fn parse_package_line(line: &str) -> Option<String> {
    let code = strip_line_comment(line).trim();
    let rest = code.strip_prefix("package")?;
    // `packageName` is an identifier, not the keyword.
    if !rest.starts_with(char::is_whitespace) {
        return None;
    }
    let name: String = rest
        .trim_start()
        .chars()
        .take_while(|c| !c.is_whitespace() && *c != ';')
        .collect();
    if name.is_empty() {
        None
    } else {
        Some(name)
    }
}

/// Package implied by a source-rooted path, e.g. `src/main/kotlin/a/b/F.kt`.
fn package_from_path(path: &str) -> Option<String> {
    let segments: Vec<&str> = path.split(|c: char| c == '/' || c == '\\').collect();
    // The last segment is the file name; a package only covers directories.
    let dirs = &segments[..segments.len().saturating_sub(1)];
    for start in 0..dirs.len() {
        if dirs[start] != "src" || dirs.get(start + 1) != Some(&"main") {
            continue;
        }
        if !matches!(dirs.get(start + 2), Some(&"kotlin") | Some(&"java")) {
            continue;
        }
        return Some(dirs[start + 3..].join("."));
    }
    None
}

/// Replace the name token on a package line, keeping indentation, semicolon
/// and any trailing comment.
fn rewrite_package_line(line: &str, target: &str) -> String {
    let keyword = match line.find("package") {
        Some(index) => index,
        None => return line.to_string(),
    };
    let rest = &line[keyword + "package".len()..];
    let name = rest.trim_start();
    let start = line.len() - name.len();
    let end = start
        + name
            .find(|c: char| c.is_whitespace() || c == ';')
            .unwrap_or(name.len());
    let mut result = String::with_capacity(line.len() + target.len());
    result.push_str(&line[..start]);
    result.push_str(target);
    result.push_str(&line[end..]);
    result
}

/// Whether `text` declares `type_name` with one of the type keywords.
fn declares_type(text: &str, type_name: &str) -> bool {
    text.lines()
        .any(|line| line_declares_type(line, type_name))
}

/// One line, tokenized on identifier boundaries so `FooBar` is not `Foo`.
fn line_declares_type(line: &str, type_name: &str) -> bool {
    let code = strip_line_comment(line);
    let mut words = code
        .split(|c: char| !(c.is_alphanumeric() || c == '_' || c == '$'))
        .filter(|word| !word.is_empty())
        .peekable();
    while let Some(word) = words.next() {
        if !is_type_keyword(word) {
            continue;
        }
        // Kotlin writes `enum class Foo`; the extra `class` is not the name.
        if word == "enum" && words.peek().copied() == Some("class") {
            words.next();
        }
        if words.peek().copied() == Some(type_name) {
            return true;
        }
    }
    false
}

/// Keywords that introduce a named type declaration.
fn is_type_keyword(word: &str) -> bool {
    matches!(word, "class" | "interface" | "object" | "enum" | "record")
}

/// Queue edits for imports of the moved type in one file.
fn collect_import_edits(
    path: &str,
    text: &str,
    source: &str,
    type_name: &str,
    target: &str,
    edits: &mut Vec<Edit>,
) {
    // A type in the default package has no qualified name to import.
    if source.is_empty() {
        return;
    }
    let explicit = format!("{source}.{type_name}");
    let wildcard = format!("{source}.*");
    // Both forms converge on the moved type's new qualified name: a wildcard
    // no longer covers it once it leaves the package.
    let replacement = format!("{target}.{type_name}");
    for (index, line) in text.lines().enumerate() {
        let (import_path, start, end) = match import_path_span(line) {
            Some(span) => span,
            None => continue,
        };
        if import_path != explicit && import_path != wildcard {
            continue;
        }
        let mut after = String::with_capacity(line.len() + replacement.len());
        after.push_str(&line[..start]);
        after.push_str(&replacement);
        after.push_str(&line[end..]);
        edits.push(Edit {
            path: path.to_string(),
            line: index + 1,
            before: line.to_string(),
            after,
        });
    }
}

/// Byte span of the import path in `line`, or `None` when it is not an import.
fn import_path_span(line: &str) -> Option<(&str, usize, usize)> {
    // Comments cannot hold an import; dropping them keeps a trailing note out
    // of the path token.
    let code = strip_line_comment(line);
    let keyword = code.find("import")?;
    let rest = &code[keyword + "import".len()..];
    // `importantValue` is an identifier, not the keyword.
    if !rest.starts_with(char::is_whitespace) {
        return None;
    }
    let rest = rest.trim_start();
    // Java static imports bind a member; keeping the member in the path means
    // `a.b.C.method` never equals `a.b.C`.
    let rest = match rest.strip_prefix("static") {
        Some(tail) if tail.starts_with(char::is_whitespace) => tail.trim_start(),
        _ => rest,
    };
    let path = rest
        .split(|c: char| c.is_whitespace() || c == ';')
        .next()?;
    if path.is_empty() {
        return None;
    }
    // `rest` is a suffix of `line`, so this subtraction is a byte offset.
    let start = line.len() - rest.len();
    Some((path, start, start + path.len()))
}

/// Drop a `//` comment so it cannot be parsed as code.
fn strip_line_comment(line: &str) -> &str {
    match line.find("//") {
        Some(index) => &line[..index],
        None => line,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file<'a>(path: &str, text: &'a str) -> (String, &'a str) {
        (path.to_string(), text)
    }

    #[test]
    fn package_of_prefers_the_declaration() {
        let text = "// header\npackage com.example.app;\n\nclass Foo {}\n";
        assert_eq!(
            package_of("src/main/kotlin/other/Foo.kt", text).as_deref(),
            Some("com.example.app")
        );
    }

    #[test]
    fn package_of_derives_from_source_roots() {
        let text = "class Foo {}\n";
        assert_eq!(
            package_of("src/main/kotlin/com/example/Foo.kt", text).as_deref(),
            Some("com.example")
        );
        assert_eq!(
            package_of("src\\main\\java\\com\\example\\Foo.java", text).as_deref(),
            Some("com.example")
        );
        // Directly under the root means the default package.
        assert_eq!(
            package_of("src/main/kotlin/Foo.kt", text).as_deref(),
            Some("")
        );
        assert_eq!(package_of("elsewhere/Foo.kt", text), None);
    }

    #[test]
    fn plan_finds_the_declaring_file() {
        let files = [
            file("src/main/kotlin/com/a/Other.kt", "package com.a\n\nclass Other\n"),
            file("src/main/kotlin/com/a/Foo.kt", "package com.a\n\nclass Foo\n"),
        ];
        let plan = plan(&files, "Foo", "com.b").unwrap();
        assert_eq!(plan.source, "com.a");
        assert_eq!(plan.target, "com.b");
        assert_eq!(plan.edits[0].path, "src/main/kotlin/com/a/Foo.kt");
        assert_eq!(plan.edits[0].line, 1);
        assert_eq!(plan.edits[0].before, "package com.a");
        assert_eq!(plan.edits[0].after, "package com.b");
    }

    #[test]
    fn plan_rewrites_explicit_imports_in_two_files() {
        let files = [
            file("src/main/kotlin/com/a/Foo.kt", "package com.a\n\nclass Foo\n"),
            file(
                "src/main/kotlin/com/c/One.kt",
                "package com.c\n\nimport com.a.Foo\n\nfun one() = Foo()\n",
            ),
            file(
                "src/main/kotlin/com/d/Two.kt",
                "package com.d\n\nimport com.a.Foo as F\n\nfun two() = F()\n",
            ),
        ];
        let plan = plan(&files, "Foo", "com.b").unwrap();
        let imports: Vec<(&str, &str)> = plan
            .edits
            .iter()
            .skip(1)
            .map(|edit| (edit.path.as_str(), edit.after.as_str()))
            .collect();
        assert_eq!(
            imports,
            vec![
                ("src/main/kotlin/com/c/One.kt", "import com.b.Foo"),
                ("src/main/kotlin/com/d/Two.kt", "import com.b.Foo as F"),
            ]
        );
    }

    #[test]
    fn wildcard_import_becomes_an_explicit_import() {
        let files = [
            file("src/main/kotlin/com/a/Foo.kt", "package com.a\nclass Foo\n"),
            file("src/main/kotlin/com/c/Use.kt", "package com.c\nimport com.a.*\n"),
        ];
        let plan = plan(&files, "Foo", "com.b").unwrap();
        assert_eq!(plan.edits[1].before, "import com.a.*");
        assert_eq!(plan.edits[1].after, "import com.b.Foo");
    }

    #[test]
    fn moved_path_replaces_the_directory() {
        assert_eq!(
            moved_path("src/main/kotlin/com/a/Foo.kt", "com.b"),
            "com/b/Foo.kt"
        );
        assert_eq!(
            moved_path("src\\main\\kotlin\\com\\a\\Foo.kt", "com.b"),
            "com\\b\\Foo.kt"
        );
        assert_eq!(moved_path("Foo.kt", "com.b"), "com/b/Foo.kt");
    }

    #[test]
    fn apply_edits_matches_trimmed_lines_and_keeps_the_rest() {
        let text = "package com.a\r\n\r\nimport com.a.Foo\r\nclass Foo\r\n";
        let edits = vec![
            Edit {
                path: "Foo.kt".into(),
                line: 1,
                before: "package com.a".into(),
                after: "package com.b".into(),
            },
            Edit {
                path: "Foo.kt".into(),
                line: 3,
                before: "import com.a.Foo".into(),
                after: "import com.b.Foo".into(),
            },
        ];
        assert_eq!(
            apply_edits(text, &edits),
            "package com.b\r\n\r\nimport com.b.Foo\r\nclass Foo\r\n"
        );
    }

    #[test]
    fn apply_edits_uses_each_edit_once_and_keeps_line_endings() {
        let text = "same\nsame";
        let edits = vec![Edit {
            path: "a".into(),
            line: 1,
            before: "same".into(),
            after: "first".into(),
        }];
        assert_eq!(apply_edits(text, &edits), "first\nsame");
    }

    #[test]
    fn plan_returns_none_without_the_class() {
        let files = [file(
            "src/main/kotlin/com/a/Foo.kt",
            "package com.a\nclass FooBar\n",
        )];
        assert!(plan(&files, "Foo", "com.b").is_none());
    }

    #[test]
    fn moving_within_the_same_package_changes_nothing() {
        let files = [
            file("src/main/kotlin/com/a/Foo.kt", "package com.a\nclass Foo\n"),
            file("src/main/kotlin/com/a/Use.kt", "package com.a\nimport com.a.Foo\n"),
        ];
        let plan = plan(&files, "Foo", "com.a").unwrap();
        assert!(plan.edits.is_empty());
    }

    #[test]
    fn unrelated_imports_are_untouched() {
        let files = [
            file("src/main/kotlin/com/a/Foo.kt", "package com.a\nclass Foo\n"),
            file(
                "src/main/kotlin/com/c/Use.kt",
                "package com.c\nimport com.a.Other\nimport com.other.Foo\nimport com.a.Foo.Bar\n",
            ),
        ];
        let plan = plan(&files, "Foo", "com.b").unwrap();
        // Only the moved file's package line is edited.
        assert_eq!(plan.edits.len(), 1);
        assert_eq!(plan.edits[0].path, "src/main/kotlin/com/a/Foo.kt");
    }

    #[test]
    fn declaring_files_reports_every_same_named_type() {
        let files = [
            file("src/main/kotlin/com/a/Foo.kt", "package com.a\nclass Foo\n"),
            file("src/main/kotlin/com/b/Foo.kt", "package com.b\nclass Foo\n"),
            file("src/main/kotlin/com/a/Bar.kt", "package com.a\nclass Bar\n"),
        ];
        assert_eq!(
            declaring_files(&files, "Foo"),
            vec![
                "src/main/kotlin/com/a/Foo.kt".to_string(),
                "src/main/kotlin/com/b/Foo.kt".to_string()
            ]
        );
        assert!(declaring_files(&files, "Missing").is_empty());
    }

    #[test]
    fn every_type_keyword_is_recognized() {
        for declaration in [
            "interface Foo",
            "object Foo",
            "enum Foo",
            "enum class Foo",
            "record Foo(int x)",
        ] {
            let files = [file("src/main/kotlin/com/a/Foo.kt", declaration)];
            assert!(plan(&files, "Foo", "com.b").is_some(), "{declaration}");
        }
    }
}
