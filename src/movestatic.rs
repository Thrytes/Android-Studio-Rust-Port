//! Move a static member to another class (parity catalog RS-473).
//!
//! Kotlin statics live inside `companion object` blocks; Java statics start
//! with `static`. Like the other refactorings in this port this is a heuristic
//! scanner, not a parser: it masks comments and strings, tracks brace depth to
//! find class and companion bodies, and only rewrites the spans it recognised.

/// One static member found in a class.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Member {
    /// Enclosing class declaration name.
    pub class: String,
    /// Function, method or field name.
    pub name: String,
    /// Brace-balanced member text, trimmed.
    pub block: String,
}

/// Static members declared in `text`, in source order.
///
/// A member is static when it is a function directly inside a
/// `companion object`, or a Java declaration that starts with `static` at class
/// body level. Members nested in a method body or in a nested class are not
/// reported under the outer class.
pub fn parse(text: &str) -> Vec<Member> {
    scan(text).into_iter().map(|(member, _, _)| member).collect()
}

/// Move `name` out of `source` and append it to the body of `target`.
///
/// Returns `(new source, new target)`, or `None` when `source` has no such
/// static member. The member keeps its relative indentation and is aligned
/// with the existing members of the target class.
pub fn move_member(source: &str, target: &str, name: &str) -> Option<(String, String)> {
    let (member, start, end) = scan(source)
        .into_iter()
        .find(|(member, _, _)| member.name == name)?;
    let new_source = remove_span(source, start, end);
    let new_target = append_to_class(target, &member.block)?;
    Some((new_source, new_target))
}

/// Rewrite import lines that reference `old_class` so they use `new_class`.
///
/// Both simple names (`Helper`) and fully qualified names
/// (`com.example.Helper`) are accepted. Static imports, Kotlin member imports
/// and `as` aliases keep their suffix and line endings.
pub fn repair_imports(text: &str, old_class: &str, new_class: &str) -> String {
    if old_class.is_empty() {
        return text.to_string();
    }
    let old_simple = old_class.rsplit('.').next().unwrap_or(old_class);
    let new_simple = new_class.rsplit('.').next().unwrap_or(new_class);
    let mut out = String::with_capacity(text.len());
    for line in text.split_inclusive('\n') {
        let (body, ending) = split_line_ending(line);
        out.push_str(&repair_import_line(
            body, old_class, old_simple, new_class, new_simple,
        ));
        out.push_str(ending);
    }
    out
}

/// Lines in `text` that call `member` through `old_class`, 1-based.
///
/// Both `OldClass.member(` and `OldClass::member(` are recognised, and a
/// longer receiver ending in the same name (`OtherOldClass.member(`) is not a
/// match.
pub fn call_sites(text: &str, old_class: &str, member: &str) -> Vec<(usize, String)> {
    let simple = old_class.rsplit('.').next().unwrap_or(old_class);
    let mut classes = vec![simple];
    if old_class != simple {
        classes.push(old_class);
    }
    let mut sites = Vec::new();
    for (index, line) in text.lines().enumerate() {
        if classes
            .iter()
            .any(|class| has_call(line, class, member))
        {
            sites.push((index + 1, line.to_string()));
        }
    }
    sites
}

/// Human-readable result of a move, e.g. `moved, 3 call site(s) to repair`.
pub fn summary(moved: bool, calls: usize) -> String {
    if moved {
        format!("moved, {calls} call site(s) to repair")
    } else {
        "not moved".to_string()
    }
}

struct ClassScope {
    name: String,
    /// Brace depth of the class body (the depth just inside `{`).
    body: usize,
}

enum Pending {
    Class(String),
    Companion,
}

/// Parse members together with the byte span of their untrimmed block.
fn scan(text: &str) -> Vec<(Member, usize, usize)> {
    let mask = mask(text);
    let mut classes: Vec<ClassScope> = Vec::new();
    let mut companions: Vec<usize> = Vec::new();
    let mut pending: Option<Pending> = None;
    let mut companion_keyword = false;
    let mut depth = 0usize;
    let mut found = Vec::new();
    let mut i = 0usize;
    while i < mask.len() {
        match mask[i] {
            b'{' => {
                depth += 1;
                match pending.take() {
                    Some(Pending::Class(name)) => classes.push(ClassScope { name, body: depth }),
                    Some(Pending::Companion) => companions.push(depth),
                    None => {}
                }
                i += 1;
                continue;
            }
            b'}' => {
                if depth > 0 {
                    depth -= 1;
                }
                while classes.last().is_some_and(|scope| scope.body > depth) {
                    classes.pop();
                }
                while companions.last().is_some_and(|body| *body > depth) {
                    companions.pop();
                }
                i += 1;
                continue;
            }
            _ => {}
        }
        if is_ident_byte(mask[i]) && (i == 0 || !is_ident_byte(mask[i - 1])) {
            let end = word_end(&mask, i);
            let word = std::str::from_utf8(&mask[i..end]).unwrap_or("");
            let after_companion = companion_keyword;
            companion_keyword = false;
            match word {
                "companion" => companion_keyword = true,
                "object" => {
                    if after_companion {
                        pending = Some(Pending::Companion);
                    } else if let Some((name, _)) = next_ident(&mask, end) {
                        pending = Some(Pending::Class(name));
                    }
                }
                "class" | "interface" => {
                    if let Some((name, _)) = next_ident(&mask, end) {
                        pending = Some(Pending::Class(name));
                    }
                }
                "static" => {
                    if let Some(class) = classes.last() {
                        let in_class_body = class.body == depth;
                        let outside_companion =
                            companions.last().map_or(true, |body| *body < depth);
                        if in_class_body && outside_companion {
                            if let Some((name, start, stop)) = java_member(text, &mask, i) {
                                found.push((
                                    Member {
                                        class: class.name.clone(),
                                        name,
                                        block: text[start..stop].trim().to_string(),
                                    },
                                    start,
                                    stop,
                                ));
                            }
                        }
                    }
                }
                "fun" => {
                    if companions.last().is_some_and(|body| *body == depth) {
                        if let Some(class) = classes.last() {
                            if let Some((name, start, stop)) = kotlin_fun(text, &mask, i) {
                                found.push((
                                    Member {
                                        class: class.name.clone(),
                                        name,
                                        block: text[start..stop].trim().to_string(),
                                    },
                                    start,
                                    stop,
                                ));
                            }
                        }
                    }
                }
                _ => {}
            }
            i = end;
            continue;
        }
        i += 1;
    }
    found
}

/// Java `static` method or field starting at `static_pos`.
fn java_member(text: &str, mask: &[u8], static_pos: usize) -> Option<(String, usize, usize)> {
    let mut i = static_pos + "static".len();
    while i < mask.len() {
        match mask[i] {
            b'(' => {
                // A method: the identifier just before the parameter list.
                let name = ident_before(mask, i)?;
                let start = decl_start(text, static_pos);
                let end = member_end(mask, static_pos, false);
                return Some((name, start, end));
            }
            b'=' | b';' => {
                // A field: the last identifier before its initializer.
                let name = last_ident(&mask[static_pos..i])?;
                let start = decl_start(text, static_pos);
                let end = member_end(mask, static_pos, false);
                return Some((name, start, end));
            }
            // `static { ... }` and `static class Inner { ... }` are not members
            // that can be moved on their own.
            b'{' | b'}' => return None,
            _ => i += 1,
        }
    }
    None
}

/// Kotlin `fun` inside a companion object starting at `fun_pos`.
fn kotlin_fun(text: &str, mask: &[u8], fun_pos: usize) -> Option<(String, usize, usize)> {
    let mut i = fun_pos + "fun".len();
    while i < mask.len() {
        match mask[i] {
            b'(' => {
                // Skips generic parameters and a receiver type because the name
                // is always the identifier directly before the parameter list.
                let name = ident_before(mask, i)?;
                let start = decl_start(text, fun_pos);
                let end = member_end(mask, fun_pos, true);
                return Some((name, start, end));
            }
            b'{' | b'}' | b';' | b'=' => return None,
            _ => i += 1,
        }
    }
    None
}

/// End of a member: matching brace of its body, or the terminating `;`.
fn member_end(mask: &[u8], start: usize, kotlin: bool) -> usize {
    let mut depth = 0usize;
    let mut parens = 0usize;
    let mut saw_equals = false;
    let mut closed_params = false;
    let mut i = start;
    while i < mask.len() {
        match mask[i] {
            b'{' => depth += 1,
            b'}' => {
                if depth == 0 {
                    return i;
                }
                depth -= 1;
                if depth == 0 {
                    return i + 1;
                }
            }
            b'(' => parens += 1,
            b')' => {
                parens = parens.saturating_sub(1);
                if parens == 0 {
                    closed_params = true;
                }
            }
            b';' if depth == 0 => return i + 1,
            b'=' if depth == 0 => saw_equals = true,
            b'\n' if kotlin && saw_equals && closed_params && depth == 0 && parens == 0 => {
                // Kotlin expression body (`fun f() = value`): stop at the
                // newline unless the next line is a more indented continuation.
                if next_line_indent(mask, i).map_or(true, |indent| indent <= line_indent(mask, start))
                {
                    return i;
                }
            }
            _ => {}
        }
        i += 1;
    }
    mask.len()
}

/// Start of a declaration, including modifiers on the same line.
fn decl_start(text: &str, pos: usize) -> usize {
    let line = text[..pos].rfind('\n').map(|index| index + 1).unwrap_or(0);
    let prefix = &text[line..pos];
    if prefix.contains('{') || prefix.contains('}') || prefix.contains(';') {
        pos
    } else {
        line
    }
}

fn remove_span(text: &str, start: usize, end: usize) -> String {
    let bytes = text.as_bytes();
    let mut line_start = start;
    while line_start > 0 && bytes[line_start - 1] != b'\n' {
        line_start -= 1;
    }
    let mut line_end = end;
    while line_end < bytes.len() && bytes[line_end] != b'\n' {
        line_end += 1;
    }
    // Only consume the surrounding line when the member occupies it alone;
    // an inline member must not swallow its neighbours.
    let remove_start = if text[line_start..start].trim().is_empty() {
        line_start
    } else {
        start
    };
    let remove_end = if text[end..line_end].trim().is_empty() {
        if line_end < bytes.len() {
            line_end + 1
        } else {
            line_end
        }
    } else {
        end
    };
    let mut out = String::with_capacity(text.len());
    out.push_str(&text[..remove_start]);
    out.push_str(&text[remove_end..]);
    out
}

fn append_to_class(target: &str, block: &str) -> Option<String> {
    let mask = mask(target);
    // The class body close is the last brace that returns to top level.
    let mut depth = 0usize;
    let mut close = None;
    for (index, &byte) in mask.iter().enumerate() {
        match byte {
            b'{' => depth += 1,
            b'}' => {
                if depth > 0 {
                    depth -= 1;
                    if depth == 0 {
                        close = Some(index);
                    }
                }
            }
            _ => {}
        }
    }
    let close = close?;
    let line_start = target[..close]
        .rfind('\n')
        .map(|index| index + 1)
        .unwrap_or(0);
    let before_on_line = &target[line_start..close];
    let insert_at = if before_on_line.trim().is_empty() {
        line_start
    } else {
        close
    };
    let closing_indent = if insert_at == line_start {
        before_on_line
    } else {
        ""
    };
    let member_indent = existing_member_indent(target, close)
        .unwrap_or_else(|| format!("{closing_indent}    "));
    let indented = reindent(block, &member_indent);
    let mut out = String::with_capacity(target.len() + indented.len() + 2);
    out.push_str(&target[..insert_at]);
    if !out.ends_with('\n') {
        out.push('\n');
    }
    out.push_str(&indented);
    out.push('\n');
    out.push_str(&target[insert_at..]);
    Some(out)
}

/// Indentation already used by a member of the target class, if any.
fn existing_member_indent(target: &str, close: usize) -> Option<String> {
    for line in target[..close].lines() {
        let trimmed = line.trim_start();
        if trimmed.is_empty()
            || trimmed.starts_with("//")
            || trimmed.starts_with("/*")
            || trimmed.starts_with('*')
            || trimmed.starts_with('@')
            || trimmed.starts_with('}')
            || trimmed.starts_with('{')
            || trimmed.starts_with("import ")
            || trimmed.starts_with("package ")
            || is_type_declaration(trimmed)
        {
            continue;
        }
        let indent = &line[..line.len() - trimmed.len()];
        if !indent.is_empty() {
            return Some(indent.to_string());
        }
    }
    None
}

fn is_type_declaration(trimmed: &str) -> bool {
    trimmed.starts_with("class ")
        || trimmed.starts_with("interface ")
        || trimmed.starts_with("object ")
        || trimmed.starts_with("enum ")
        || trimmed.contains(" class ")
        || trimmed.contains(" interface ")
}

/// Re-indent a moved block so its first line sits at `indent`.
fn reindent(block: &str, indent: &str) -> String {
    let lines: Vec<&str> = block.lines().collect();
    let common = lines
        .iter()
        .skip(1)
        .filter(|line| !line.trim().is_empty())
        .map(|line| line.len() - line.trim_start().len())
        .min()
        .unwrap_or(0);
    let mut out = String::new();
    for (index, line) in lines.iter().enumerate() {
        if index == 0 {
            out.push_str(indent);
            out.push_str(line.trim_start());
        } else if line.trim().is_empty() {
            // Blank lines stay blank instead of gaining trailing spaces.
        } else {
            out.push_str(indent);
            out.push_str(&line[common.min(line.len() - line.trim_start().len())..]);
        }
        if index + 1 < lines.len() {
            out.push('\n');
        }
    }
    out
}

fn split_line_ending(line: &str) -> (&str, &str) {
    if let Some(body) = line.strip_suffix("\r\n") {
        (body, "\r\n")
    } else if let Some(body) = line.strip_suffix('\n') {
        (body, "\n")
    } else {
        (line, "")
    }
}

fn repair_import_line(
    line: &str,
    old_class: &str,
    old_simple: &str,
    new_class: &str,
    new_simple: &str,
) -> String {
    let trimmed = line.trim_start();
    let indent = &line[..line.len() - trimmed.len()];
    let rest = match trimmed.strip_prefix("import ") {
        Some(rest) => rest,
        None => return line.to_string(),
    };
    let (is_static, rest) = match rest.strip_prefix("static ") {
        Some(rest) => (true, rest),
        None => (false, rest),
    };
    let token_end = rest
        .find(|character: char| character.is_whitespace() || character == ';')
        .unwrap_or(rest.len());
    let token = &rest[..token_end];
    let tail = &rest[token_end..];
    let segments: Vec<&str> = token.split('.').collect();

    // Prefer the full path, but fall back to the simple name so callers may
    // pass either `Helper` or `com.example.Helper`.
    let old_segments: Vec<&str> = old_class.split('.').filter(|part| !part.is_empty()).collect();
    let matched = if old_segments.len() > 1
        && segments.len() >= old_segments.len()
        && segments[..old_segments.len()] == old_segments[..]
    {
        Some(old_segments.len() - 1)
    } else {
        segments.iter().position(|segment| *segment == old_simple)
    };
    let Some(index) = matched else {
        return line.to_string();
    };

    let suffix = &segments[index + 1..];
    let mut replacement: Vec<&str> = if new_class.contains('.') {
        new_class.split('.').filter(|part| !part.is_empty()).collect()
    } else {
        let mut prefix: Vec<&str> = segments[..index].to_vec();
        prefix.push(new_simple);
        prefix
    };
    replacement.extend_from_slice(suffix);
    format!(
        "{indent}import {}{}{}",
        if is_static { "static " } else { "" },
        replacement.join("."),
        tail
    )
}

fn has_call(line: &str, class: &str, member: &str) -> bool {
    for separator in [".", "::"] {
        let pattern = format!("{class}{separator}{member}(");
        let mut from = 0usize;
        while let Some(offset) = line[from..].find(&pattern) {
            let start = from + offset;
            let before = line[..start].chars().next_back();
            if !before.is_some_and(|character| character.is_alphanumeric() || character == '_') {
                return true;
            }
            from = start + pattern.len();
        }
    }
    false
}

fn mask(text: &str) -> Vec<u8> {
    let source = text.as_bytes();
    let mut out = source.to_vec();
    let mut i = 0usize;
    while i < source.len() {
        match source[i] {
            b'/' if i + 1 < source.len() && source[i + 1] == b'/' => {
                while i < source.len() && source[i] != b'\n' {
                    out[i] = b' ';
                    i += 1;
                }
            }
            b'/' if i + 1 < source.len() && source[i + 1] == b'*' => {
                // Kotlin block comments nest, so count openers.
                let mut depth = 1usize;
                out[i] = b' ';
                out[i + 1] = b' ';
                i += 2;
                while i < source.len() && depth > 0 {
                    if source[i] == b'/' && i + 1 < source.len() && source[i + 1] == b'*' {
                        depth += 1;
                        out[i] = b' ';
                        out[i + 1] = b' ';
                        i += 2;
                    } else if source[i] == b'*' && i + 1 < source.len() && source[i + 1] == b'/'
                    {
                        depth -= 1;
                        out[i] = b' ';
                        out[i + 1] = b' ';
                        i += 2;
                    } else {
                        if source[i] != b'\n' {
                            out[i] = b' ';
                        }
                        i += 1;
                    }
                }
            }
            b'"' => {
                if i + 2 < source.len() && source[i + 1] == b'"' && source[i + 2] == b'"' {
                    // Kotlin raw string.
                    out[i] = b' ';
                    out[i + 1] = b' ';
                    out[i + 2] = b' ';
                    i += 3;
                    while i < source.len() {
                        if source[i] == b'"'
                            && i + 2 < source.len()
                            && source[i + 1] == b'"'
                            && source[i + 2] == b'"'
                        {
                            out[i] = b' ';
                            out[i + 1] = b' ';
                            out[i + 2] = b' ';
                            i += 3;
                            break;
                        }
                        if source[i] != b'\n' {
                            out[i] = b' ';
                        }
                        i += 1;
                    }
                } else {
                    out[i] = b' ';
                    i += 1;
                    while i < source.len() {
                        let byte = source[i];
                        if byte == b'\\' {
                            out[i] = b' ';
                            if i + 1 < source.len() {
                                out[i + 1] = b' ';
                            }
                            i += 2;
                            continue;
                        }
                        out[i] = b' ';
                        i += 1;
                        if byte == b'"' {
                            break;
                        }
                    }
                }
            }
            b'\'' => {
                out[i] = b' ';
                i += 1;
                while i < source.len() {
                    let byte = source[i];
                    if byte == b'\\' {
                        out[i] = b' ';
                        if i + 1 < source.len() {
                            out[i + 1] = b' ';
                        }
                        i += 2;
                        continue;
                    }
                    out[i] = b' ';
                    i += 1;
                    if byte == b'\'' {
                        break;
                    }
                }
            }
            _ => i += 1,
        }
    }
    out
}

fn is_ident_byte(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'$'
}

fn is_ident_start(byte: u8) -> bool {
    byte.is_ascii_alphabetic() || byte == b'_' || byte == b'$'
}

fn word_end(mask: &[u8], mut i: usize) -> usize {
    while i < mask.len() && is_ident_byte(mask[i]) {
        i += 1;
    }
    i
}

fn next_ident(mask: &[u8], mut i: usize) -> Option<(String, usize)> {
    while i < mask.len() && mask[i].is_ascii_whitespace() {
        i += 1;
    }
    if i >= mask.len() || !is_ident_start(mask[i]) {
        return None;
    }
    let start = i;
    i = word_end(mask, i);
    Some((
        std::str::from_utf8(&mask[start..i]).ok()?.to_string(),
        i,
    ))
}

fn ident_before(mask: &[u8], pos: usize) -> Option<String> {
    let mut i = pos;
    while i > 0 && mask[i - 1].is_ascii_whitespace() {
        i -= 1;
    }
    let end = i;
    while i > 0 && is_ident_byte(mask[i - 1]) {
        i -= 1;
    }
    if i == end {
        return None;
    }
    Some(std::str::from_utf8(&mask[i..end]).ok()?.to_string())
}

fn last_ident(bytes: &[u8]) -> Option<String> {
    let mut i = 0usize;
    let mut last = None;
    while i < bytes.len() {
        if is_ident_start(bytes[i]) {
            let start = i;
            i = word_end(bytes, i);
            last = Some(std::str::from_utf8(&bytes[start..i]).ok()?.to_string());
        } else {
            i += 1;
        }
    }
    last
}

fn line_indent(mask: &[u8], pos: usize) -> usize {
    let mut line = pos;
    while line > 0 && mask[line - 1] != b'\n' {
        line -= 1;
    }
    let mut indent = 0usize;
    while line + indent < mask.len() && (mask[line + indent] == b' ' || mask[line + indent] == b'\t')
    {
        indent += 1;
    }
    indent
}

fn next_line_indent(mask: &[u8], mut i: usize) -> Option<usize> {
    while i < mask.len() {
        if mask[i] != b'\n' {
            i += 1;
            continue;
        }
        i += 1;
        let mut indent = 0usize;
        while i + indent < mask.len()
            && (mask[i + indent] == b' ' || mask[i + indent] == b'\t')
        {
            indent += 1;
        }
        if i + indent >= mask.len() {
            return None;
        }
        if mask[i + indent] == b'\n' || mask[i + indent] == b'\r' {
            i += indent;
            continue;
        }
        return Some(indent);
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_reads_companion_functions() {
        let text = "class Helper {\n    companion object {\n        fun doThing(x: Int): Int {\n            return x + 1\n        }\n        fun other() {}\n    }\n}";
        let members = parse(text);
        assert_eq!(members.len(), 2);
        assert_eq!(members[0].class, "Helper");
        assert_eq!(members[0].name, "doThing");
        assert!(members[0].block.starts_with("fun doThing"));
        assert!(members[0].block.ends_with('}'));
        assert_eq!(members[1].name, "other");
    }

    #[test]
    fn parse_reads_java_static_members() {
        let text = "public class Util {\n    private static int COUNT = 0;\n    public static int add(int a, int b) {\n        return a + b;\n    }\n    public void instance() {}\n}";
        let members = parse(text);
        assert_eq!(members.len(), 2);
        assert_eq!(members[0].class, "Util");
        assert_eq!(members[0].name, "COUNT");
        assert!(members[0].block.contains("private static int COUNT"));
        assert_eq!(members[1].name, "add");
        assert!(members[1].block.contains("public static int add"));
    }

    #[test]
    fn move_member_moves_the_block_to_the_target_body() {
        let source = "class A {\n    companion object {\n        fun greet(): String {\n            return \"hi\"\n        }\n        fun keep() {}\n    }\n}";
        let target = "class B {\n    fun existing() {}\n}";
        let (new_source, new_target) = move_member(source, target, "greet").expect("member");
        assert!(!new_source.contains("greet"));
        assert!(new_source.contains("keep"));
        assert_eq!(
            new_target,
            "class B {\n    fun existing() {}\n    fun greet(): String {\n        return \"hi\"\n    }\n}"
        );
    }

    #[test]
    fn move_member_returns_none_when_missing() {
        let source = "class A {\n    companion object {\n        fun keep() {}\n    }\n}";
        let target = "class B {\n}";
        assert_eq!(move_member(source, target, "gone"), None);
    }

    #[test]
    fn repair_imports_rewrites_the_old_class() {
        let text =
            "import com.example.Helper;\nimport com.example.Helper.doThing;\nimport other.Thing;\n";
        assert_eq!(
            repair_imports(text, "Helper", "Util"),
            "import com.example.Util;\nimport com.example.Util.doThing;\nimport other.Thing;\n"
        );
    }

    #[test]
    fn repair_imports_uses_the_qualified_new_class() {
        let text = "import com.example.Helper\nimport static com.example.Helper.doThing;\n";
        assert_eq!(
            repair_imports(text, "com.example.Helper", "com.other.Util"),
            "import com.other.Util\nimport static com.other.Util.doThing;\n"
        );
    }

    #[test]
    fn call_sites_lists_dot_and_scope_calls() {
        let text = "fun demo() {\n    Helper.doThing(1)\n    val x = Helper::doThing(2)\n    Other.doThing(3)\n    OtherHelper.doThing(4)\n}";
        let sites = call_sites(text, "Helper", "doThing");
        assert_eq!(sites.len(), 2);
        assert_eq!(sites[0].0, 2);
        assert_eq!(sites[1].0, 3);
    }

    #[test]
    fn summary_reports_moved_and_call_count() {
        assert_eq!(summary(true, 3), "moved, 3 call site(s) to repair");
        assert_eq!(summary(false, 3), "not moved");
    }
}
