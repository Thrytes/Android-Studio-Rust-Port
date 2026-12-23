//! AIDL creation helpers: package lines, parcelable declarations, interface
//! imports and a light structural check.
//!
//! The Android Studio action "Create parcelable AIDL declaration" writes a
//! parcelable file and imports it from an interface. Every helper here is a
//! pure string transform so the GUI can show a preview before saving, and the
//! module is std only so it compiles and tests as its own crate root.

/// `package com.app;`
pub fn package_line(package: &str) -> String {
    format!("package {package};")
}

/// A `parcelable` block with one `type name;` field per entry.
///
/// Fields arrive as `(type, name)` so generic types such as `List<String>`
/// stay one token; an empty slice still produces a valid empty block.
pub fn parcelable_decl(name: &str, fields: &[(String, String)]) -> String {
    let mut text = format!("parcelable {name} {{");
    for (field_type, field_name) in fields {
        text.push_str(&format!("\n    {field_type} {field_name};"));
    }
    text.push_str("\n}");
    text
}

/// `import com.app.User;` for a parcelable in another package.
pub fn interface_import(package: &str, name: &str) -> String {
    if package.is_empty() {
        format!("import {name};")
    } else {
        format!("import {package}.{name};")
    }
}

/// Add the parcelable import to an interface source, after its package line.
///
/// The import is inserted only when it is not already present, so running the
/// action twice leaves the file unchanged. Existing lines are copied verbatim
/// (including CRLF) and the interface body is never rewritten.
pub fn interface_with_import(text: &str, package: &str, name: &str) -> String {
    let import = interface_import(package, name);
    // Idempotence: an existing import, even with different spacing, is a no-op.
    if text.lines().any(|line| line.trim() == import) {
        return text.to_string();
    }
    let newline = if text.contains("\r\n") { "\r\n" } else { "\n" };
    let mut result = String::with_capacity(text.len() + import.len() + newline.len());
    let mut inserted = false;
    for line in text.split_inclusive('\n') {
        result.push_str(line);
        if !inserted && is_package_line(line) {
            // A package line without a terminator (single-line file) needs one
            // before the import can start on its own line.
            if !line.ends_with('\n') {
                result.push_str(newline);
            }
            result.push_str(&import);
            result.push_str(newline);
            inserted = true;
        }
    }
    if inserted {
        return result;
    }
    // No package line to anchor to: keep the import first so it stays visible.
    format!("{import}{newline}{text}")
}

/// Check that a package declaration comes first and braces are balanced.
///
/// Comments are ignored, so a commented-out package line cannot satisfy the
/// check, and braces mentioned in a comment cannot unbalance a valid file.
pub fn validate(text: &str) -> Result<(), String> {
    let code = without_comments(text);
    let first = code.lines().find(|line| !line.trim().is_empty());
    let Some(first) = first else {
        return Err("missing package declaration".to_string());
    };
    if !starts_with_keyword(first.trim(), "package") {
        return Err("package declaration must be the first statement".to_string());
    }
    // Without the terminator the declaration would swallow the next line.
    if !first.trim_end().ends_with(';') {
        return Err("package declaration must end with `;`".to_string());
    }
    let mut depth: i32 = 0;
    for c in code.chars() {
        match c {
            '{' => depth += 1,
            '}' => {
                depth -= 1;
                if depth < 0 {
                    return Err("unbalanced braces: unexpected `}`".to_string());
                }
            }
            _ => {}
        }
    }
    if depth != 0 {
        return Err(format!("unbalanced braces: {depth} unclosed `{{`"));
    }
    Ok(())
}

/// One-line count such as `1 parcelable(s), 2 field(s)`.
pub fn summary(text: &str) -> String {
    let code = without_comments(text);
    let (parcelables, fields) = count_declarations(&code);
    format!("{parcelables} parcelable(s), {fields} field(s)")
}

/// Whether `line` is a package declaration, not a comment mentioning one.
fn is_package_line(line: &str) -> bool {
    starts_with_keyword(line.trim(), "package")
}

/// Whole-word prefix test, so `packageName` is not a `package` statement.
fn starts_with_keyword(text: &str, keyword: &str) -> bool {
    match text.strip_prefix(keyword) {
        Some(rest) => rest.chars().next().is_none_or(char::is_whitespace),
        None => false,
    }
}

/// Remove `//` and `/* ... */` comments while keeping line structure.
///
/// Newlines are preserved so line-based callers still see the same layout.
fn without_comments(text: &str) -> String {
    let mut result = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    let mut in_block = false;
    while let Some(c) = chars.next() {
        if in_block {
            if c == '*' && chars.peek() == Some(&'/') {
                chars.next();
                in_block = false;
            }
            continue;
        }
        match c {
            '/' if chars.peek() == Some(&'/') => {
                while let Some(&next) = chars.peek() {
                    if next == '\n' {
                        break;
                    }
                    chars.next();
                }
            }
            '/' if chars.peek() == Some(&'*') => {
                chars.next();
                in_block = true;
            }
            _ => result.push(c),
        }
    }
    result
}

/// `(parcelable count, field count)` in comment-free AIDL text.
fn count_declarations(text: &str) -> (usize, usize) {
    let mut parcelables = 0;
    let mut fields = 0;
    let mut from = 0;
    while let Some(offset) = find_word(&text[from..], "parcelable") {
        let keyword = from + offset;
        let Some((_, after_name)) = identifier_after(text, keyword + "parcelable".len()) else {
            from = keyword + "parcelable".len();
            continue;
        };
        parcelables += 1;
        match braced_body(text, after_name) {
            Some((body, after_body)) => {
                fields += body
                    .split(';')
                    .filter(|field| !field.trim().is_empty())
                    .count();
                from = after_body;
            }
            // `parcelable User;` is opaque: no body, no fields.
            None => from = after_name,
        }
    }
    (parcelables, fields)
}

/// Byte index of the first whole-word occurrence of `word`.
fn find_word(text: &str, word: &str) -> Option<usize> {
    let mut from = 0;
    while let Some(offset) = text[from..].find(word) {
        let start = from + offset;
        let end = start + word.len();
        let before_ok = text[..start]
            .chars()
            .next_back()
            .is_none_or(|c| !is_ident_char(c));
        let after_ok = text[end..].chars().next().is_none_or(|c| !is_ident_char(c));
        if before_ok && after_ok {
            return Some(start);
        }
        from = end;
    }
    None
}

fn is_ident_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// Identifier after `start`, with the index just past it.
fn identifier_after(text: &str, start: usize) -> Option<(String, usize)> {
    let rest = &text[start..];
    let trimmed = rest.trim_start();
    let skipped = rest.len() - trimmed.len();
    let end = trimmed
        .find(|c: char| !is_ident_char(c))
        .unwrap_or(trimmed.len());
    if end == 0 {
        return None;
    }
    Some((trimmed[..end].to_string(), start + skipped + end))
}

/// Body between the first `{` at or after `start` and its matching `}`, plus
/// the index just past the closing brace.
fn braced_body(text: &str, start: usize) -> Option<(&str, usize)> {
    let open = start + text[start..].find('{')?;
    let mut depth = 0usize;
    for (offset, c) in text[open..].char_indices() {
        match c {
            '{' => depth += 1,
            '}' => {
                depth -= 1;
                if depth == 0 {
                    return Some((&text[open + 1..open + offset], open + offset + 1));
                }
            }
            _ => {}
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    const INTERFACE: &str = "package com.app;\n\ninterface IUserService {\n    User get();\n}\n";

    #[test]
    fn builds_a_package_line() {
        assert_eq!(package_line("com.app"), "package com.app;");
    }

    #[test]
    fn builds_a_parcelable_with_fields() {
        let fields = vec![
            ("String".to_string(), "name".to_string()),
            ("int".to_string(), "age".to_string()),
        ];
        assert_eq!(
            parcelable_decl("User", &fields),
            "parcelable User {\n    String name;\n    int age;\n}"
        );
    }

    #[test]
    fn builds_an_interface_import() {
        assert_eq!(interface_import("com.app", "User"), "import com.app.User;");
    }

    #[test]
    fn adds_the_import_after_the_package_line() {
        assert_eq!(
            interface_with_import(INTERFACE, "com.app", "User"),
            "package com.app;\nimport com.app.User;\n\ninterface IUserService {\n    User get();\n}\n"
        );
    }

    #[test]
    fn adding_the_import_twice_changes_nothing() {
        let once = interface_with_import(INTERFACE, "com.app", "User");
        assert_eq!(interface_with_import(&once, "com.app", "User"), once);
    }

    #[test]
    fn adding_the_import_keeps_the_interface_body() {
        let text = "package com.app;\r\n\r\ninterface IUserService {\r\n    User get();\r\n}\r\n";
        let updated = interface_with_import(text, "com.app", "User");
        assert!(updated.contains("interface IUserService {\r\n    User get();\r\n}\r\n"));
        // The new line uses the file's own line ending.
        assert!(updated.contains("\r\nimport com.app.User;\r\n"));
    }

    #[test]
    fn validates_a_complete_file() {
        let text = "package com.app;\n\nparcelable User {\n    String name;\n    int age;\n}\n\ninterface IUserService {\n    User get();\n}\n";
        assert_eq!(validate(text), Ok(()));
    }

    #[test]
    fn validate_rejects_a_missing_package() {
        let text = "parcelable User {\n    String name;\n}\n";
        assert!(validate(text).is_err());
    }

    #[test]
    fn validate_rejects_unbalanced_braces() {
        let text = "package com.app;\n\nparcelable User {\n    String name;\n";
        assert!(validate(text).is_err());
    }

    #[test]
    fn summarizes_parcelables_and_fields() {
        let text = "package com.app;\n\nparcelable User {\n    String name;\n    int age;\n}\n";
        assert_eq!(summary(text), "1 parcelable(s), 2 field(s)");
    }

    #[test]
    fn empty_text_has_nothing() {
        assert_eq!(summary(""), "0 parcelable(s), 0 field(s)");
        assert!(validate("").is_err());
        assert_eq!(parcelable_decl("Empty", &[]), "parcelable Empty {\n}");
    }
}
