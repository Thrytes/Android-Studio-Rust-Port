//! Encapsulate field (RS-468): make a public field private and route outside
//! reads and writes through generated accessors.
//!
//! Everything here is textual and line based: `files` pairs a path with its
//! text and lines are 1-based, matching what the editor reports. A use is a
//! whole-word mention of the field outside its declaring file, and it counts
//! as a write only when the field is the assignment target (`=`, `+=`, `++`,
//! `--`). Rewriting touches member accesses (`obj.field`) alone, so the
//! declaration keeps its name.

/// One whole-word use of the field, outside the declaring file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FieldAccess {
    pub path: String,
    /// 1-based line.
    pub line: usize,
    /// `"read"` or `"write"`.
    pub kind: String,
}

/// Find whole-word uses of `field` in every file except `declaring`.
///
/// The result is sorted by path and then by line. A use counts as a write when
/// the field is followed by an assignment operator (`=`, `+=`, ...) or an
/// increment/decrement, or preceded by `++`/`--`.
pub fn find_uses(files: &[(String, &str)], field: &str, declaring: &str) -> Vec<FieldAccess> {
    let mut uses = Vec::new();
    for (path, text) in files {
        if path.as_str() == declaring {
            continue;
        }
        for (index, line) in text.lines().enumerate() {
            for start in whole_word_positions(line, field) {
                let kind = if is_write(line, start, start + field.len()) {
                    "write"
                } else {
                    "read"
                };
                uses.push(FieldAccess {
                    path: path.clone(),
                    line: index + 1,
                    kind: kind.to_string(),
                });
            }
        }
    }
    // Review UIs expect a stable, path-major list.
    uses.sort_by(|a, b| a.path.cmp(&b.path).then(a.line.cmp(&b.line)));
    uses
}

/// Accessor signatures for `field` of type `ty`: `(getter, setter)`.
pub fn accessors(field: &str, ty: &str) -> (String, String) {
    let name = capitalize(field);
    (
        format!("get{name}(): {ty}"),
        format!("set{name}(value: {ty})"),
    )
}

/// Rewrite member accesses of `field` into `getter`/`setter` calls.
///
/// `obj.field = value` becomes `obj.setField(value)` and a plain `obj.field`
/// becomes `obj.getField()`. Only whole-word accesses preceded by `.` are
/// touched, so the field declaration itself is left alone.
pub fn rewrite(text: &str, field: &str, getter: &str, setter: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    let needle: Vec<char> = field.chars().collect();
    let mut out = String::with_capacity(text.len());
    let mut open_setters = 0usize;
    let mut index = 0;
    while index < chars.len() {
        let c = chars[index];
        // A setter call opened for an assignment ends with the statement.
        if open_setters > 0 && (c == ';' || c == '\n') {
            trim_trailing_space(&mut out);
            for _ in 0..open_setters {
                out.push(')');
            }
            open_setters = 0;
        }
        if !needle.is_empty()
            && index > 0
            && chars[index - 1] == '.'
            && matches_at(&chars, index, &needle)
            && is_whole_word(&chars, index, index + needle.len())
        {
            let end = index + needle.len();
            let after = skip_space(&chars, end);
            if chars.get(after) == Some(&'=') && chars.get(after + 1) != Some(&'=') {
                out.push_str(setter);
                out.push('(');
                open_setters += 1;
                index = skip_space(&chars, after + 1);
                continue;
            }
            if let Some((operator, width)) = compound_operator(&chars, after) {
                // `obj.field += v` -> `obj.setField(obj.getField() + v)`.
                out.push_str(setter);
                out.push('(');
                out.push_str(getter);
                out.push_str("() ");
                out.push_str(operator);
                out.push(' ');
                open_setters += 1;
                index = skip_space(&chars, after + width);
                continue;
            }
            let increment = match (chars.get(after).copied(), chars.get(after + 1).copied()) {
                (Some('+'), Some('+')) => Some("+ 1"),
                (Some('-'), Some('-')) => Some("- 1"),
                _ => None,
            };
            if let Some(delta) = increment {
                out.push_str(setter);
                out.push('(');
                out.push_str(getter);
                out.push_str("() ");
                out.push_str(delta);
                out.push(')');
                index = after + 2;
                continue;
            }
            out.push_str(getter);
            out.push_str("()");
            index = end;
            continue;
        }
        out.push(c);
        index += 1;
    }
    if open_setters > 0 {
        trim_trailing_space(&mut out);
        for _ in 0..open_setters {
            out.push(')');
        }
    }
    out
}

/// Make the declaration of `field` private, leaving every other line alone.
///
/// Java declarations get `private` (replacing an existing visibility), and
/// Kotlin properties get it right before `var`/`val`.
pub fn make_private(text: &str, field: &str) -> String {
    text.split('\n')
        .map(|line| make_private_line(line, field))
        .collect::<Vec<_>>()
        .join("\n")
}

/// `12 read(s), 3 write(s) rewritten` for the rewritten counts.
pub fn summary(reads: usize, writes: usize) -> String {
    format!("{reads} read(s), {writes} write(s) rewritten")
}

/// Whether the field at `start..end` is an assignment target on this line.
fn is_write(line: &str, start: usize, end: usize) -> bool {
    let before = line[..start].trim_end();
    if before.ends_with("++") || before.ends_with("--") {
        return true;
    }
    let after = line[end..].trim_start();
    if after.starts_with("++") || after.starts_with("--") {
        return true;
    }
    // The longest operator run after the field decides: `==` and `<=` compare,
    // while `=` and `+=` assign.
    let operator: String = after
        .chars()
        .take_while(|c| "+-*/%&|^=<>".contains(*c))
        .collect();
    if operator.is_empty() || operator.starts_with("==") || operator.starts_with("<=")
        || operator.starts_with(">=")
    {
        return false;
    }
    operator.ends_with('=')
}

/// Make one line's declaration private, if it declares `field`.
fn make_private_line(line: &str, field: &str) -> String {
    let field_pos = match whole_word_positions(line, field).first() {
        Some(&pos) => pos,
        None => return line.to_owned(),
    };
    let head = &line[..field_pos];
    // `obj.field` is a use, and a call is not a field declaration.
    if head.trim_end().ends_with('.') || head.contains('(') {
        return line.to_owned();
    }
    // Already private: keep repeated runs idempotent.
    if !whole_word_positions(line, "private").is_empty() {
        return line.to_owned();
    }

    // Replace an explicit visibility instead of stacking modifiers, which
    // keeps the declaration valid in both Java and Kotlin.
    for modifier in ["public", "protected", "internal"] {
        if let Some(pos) = whole_word_positions(line, modifier)
            .into_iter()
            .find(|&pos| pos < field_pos)
        {
            return format!("{}private{}", &line[..pos], &line[pos + modifier.len()..]);
        }
    }

    // Kotlin has no implicit modifier slot: `private` goes before `var`/`val`.
    for keyword in ["var", "val"] {
        if let Some(pos) = whole_word_positions(line, keyword)
            .into_iter()
            .find(|&pos| pos < field_pos)
        {
            return insert_at(line, pos, "private ");
        }
    }

    // Java: insert before the type, after the indentation.
    if !looks_like_java_declaration(line, field_pos) {
        return line.to_owned();
    }
    let indent = line.len() - line.trim_start().len();
    insert_at(line, indent, "private ")
}

/// Whether the Java text around `field_pos` can be a field declaration.
fn looks_like_java_declaration(line: &str, field_pos: usize) -> bool {
    let head = line[..field_pos].trim();
    if head.is_empty() {
        return false;
    }
    // `x = field;` and `return field;` are uses, not declarations.
    let last = head.split_whitespace().last().unwrap_or("");
    if last.ends_with('=') || last.ends_with('+') || last.ends_with('-') {
        return false;
    }
    !matches!(
        last,
        "return" | "throw" | "case" | "else" | "yield" | "in" | "is" | "as"
    )
}

/// Byte offsets of whole-word occurrences of `word` in `text`.
fn whole_word_positions(text: &str, word: &str) -> Vec<usize> {
    let mut positions = Vec::new();
    if word.is_empty() {
        return positions;
    }
    for (index, _) in text.match_indices(word) {
        let before = text[..index].chars().next_back();
        let after = text[index + word.len()..].chars().next();
        if !before.map_or(false, is_identifier_char) && !after.map_or(false, is_identifier_char) {
            positions.push(index);
        }
    }
    positions
}

/// Characters that continue an identifier, so `fieldName` is not `field`.
fn is_identifier_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_' || c == '$'
}

/// `name` with its first character upper-cased, as Java/Kotlin names expect.
fn capitalize(name: &str) -> String {
    let mut chars = name.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => String::new(),
    }
}

/// Skip spaces and tabs from `index` onwards.
fn skip_space(chars: &[char], mut index: usize) -> usize {
    while matches!(chars.get(index).copied(), Some(' ') | Some('\t')) {
        index += 1;
    }
    index
}

/// Assignment operator at `index` and its width, or `None`.
fn compound_operator(chars: &[char], index: usize) -> Option<(&'static str, usize)> {
    const OPERATORS: &[(&str, &str)] = &[
        (">>>=", ">>>"),
        ("<<=", "<<"),
        (">>=", ">>"),
        ("+=", "+"),
        ("-=", "-"),
        ("*=", "*"),
        ("/=", "/"),
        ("%=", "%"),
        ("&=", "&"),
        ("|=", "|"),
        ("^=", "^"),
    ];
    for &(text, base) in OPERATORS {
        if starts_with(chars, index, text) {
            return Some((base, text.len()));
        }
    }
    None
}

/// Whether `text` starts at `index` in `chars`.
fn starts_with(chars: &[char], index: usize, text: &str) -> bool {
    let mut cursor = index;
    for expected in text.chars() {
        if chars.get(cursor) != Some(&expected) {
            return false;
        }
        cursor += 1;
    }
    true
}

/// Whether `needle` starts at `index`.
fn matches_at(chars: &[char], index: usize, needle: &[char]) -> bool {
    index + needle.len() <= chars.len() && &chars[index..index + needle.len()] == needle
}

/// Whole-word check: neither neighbour may continue an identifier.
fn is_whole_word(chars: &[char], start: usize, end: usize) -> bool {
    let before = start.checked_sub(1).map(|index| chars[index]);
    let after = chars.get(end).copied();
    !before.map_or(false, is_identifier_char) && !after.map_or(false, is_identifier_char)
}

/// Drop spaces and tabs at the end of `out`.
fn trim_trailing_space(out: &mut String) {
    while out.ends_with(' ') || out.ends_with('\t') {
        out.pop();
    }
}

/// Insert `text` at byte offset `byte` of `line`.
fn insert_at(line: &str, byte: usize, text: &str) -> String {
    let mut result = String::with_capacity(line.len() + text.len());
    result.push_str(&line[..byte]);
    result.push_str(text);
    result.push_str(&line[byte..]);
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Build the `(path, text)` slice that `find_uses` expects.
    fn files<'a>(entries: &[(&str, &'a str)]) -> Vec<(String, &'a str)> {
        entries
            .iter()
            .map(|&(path, text)| (path.to_string(), text))
            .collect()
    }

    #[test]
    fn finds_reads_and_writes() {
        let text = "x = obj.count;\nobj.count = 2;\nobj.count += 1;\nobj.count++;\nif (obj.count == 0) {}";
        let uses = find_uses(&files(&[("Other.java", text)]), "count", "Main.java");
        let kinds: Vec<&str> = uses.iter().map(|access| access.kind.as_str()).collect();
        assert_eq!(kinds, ["read", "write", "write", "write", "read"]);
        assert_eq!(uses[0].line, 1);
        assert_eq!(uses[1].line, 2);
    }

    #[test]
    fn declaring_file_excluded() {
        let entries = files(&[
            ("Main.java", "int count;\ncount = 1;"),
            ("Other.java", "x = count;"),
        ]);
        let uses = find_uses(&entries, "count", "Main.java");
        assert_eq!(uses.len(), 1);
        assert_eq!(uses[0].path, "Other.java");
        assert_eq!(uses[0].kind, "read");
    }

    #[test]
    fn two_files_sorted() {
        let entries = files(&[("b.java", "x = count;"), ("a.java", "count = 1;")]);
        let uses = find_uses(&entries, "count", "Main.java");
        assert_eq!(uses.len(), 2);
        assert_eq!(uses[0].path, "a.java");
        assert_eq!(uses[0].kind, "write");
        assert_eq!(uses[1].path, "b.java");
        assert_eq!(uses[1].kind, "read");
    }

    #[test]
    fn rewrite_write() {
        assert_eq!(
            rewrite("obj.count = value;", "count", "getCount", "setCount"),
            "obj.setCount(value);"
        );
    }

    #[test]
    fn rewrite_read() {
        assert_eq!(
            rewrite("int x = obj.count;", "count", "getCount", "setCount"),
            "int x = obj.getCount();"
        );
    }

    #[test]
    fn rewrite_leaves_declaration() {
        let text = "private int count;\nint total = count;";
        assert_eq!(
            rewrite(text, "count", "getCount", "setCount"),
            "private int count;\nint total = count;"
        );
        // A member access inside an initializer is still a use.
        assert_eq!(
            rewrite("int count = other.count;", "count", "getCount", "setCount"),
            "int count = other.getCount();"
        );
    }

    #[test]
    fn make_private_java() {
        assert_eq!(make_private("String name;", "name"), "private String name;");
        assert_eq!(
            make_private("public String name;", "name"),
            "private String name;"
        );
        assert_eq!(
            make_private("    static final int count = 0;", "count"),
            "    private static final int count = 0;"
        );
    }

    #[test]
    fn make_private_kotlin() {
        assert_eq!(
            make_private("var name: String = \"\"", "name"),
            "private var name: String = \"\""
        );
        assert_eq!(
            make_private("val count = 0", "count"),
            "private val count = 0"
        );
        assert_eq!(
            make_private("public var name = 1", "name"),
            "private var name = 1"
        );
    }

    #[test]
    fn already_private_unchanged() {
        assert_eq!(
            make_private("private String name;", "name"),
            "private String name;"
        );
        assert_eq!(
            make_private("private var name = 1", "name"),
            "private var name = 1"
        );
    }

    #[test]
    fn summary_formats_counts() {
        assert_eq!(summary(12, 3), "12 read(s), 3 write(s) rewritten");
    }
}
