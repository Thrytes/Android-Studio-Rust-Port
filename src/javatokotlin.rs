//! Java-to-Kotlin source conversion for the parity catalog.
//!
//! This is a deliberately small, line-oriented converter rather than a Java
//! parser. It handles the class/field/method shapes that Android source uses
//! when a Java helper is consumed from Kotlin: type names, `@Override`,
//! static members, `new`, and `System.out.println`.
//!
//! The module is self-contained: no other module of the crate is referenced,
//! so it can also be compiled and tested on its own with `rustc --test`.

/// Convert a Java class declaration and its members to Kotlin.
///
/// The input must contain a `class` declaration. Lines before the class that
/// are package or import statements are kept because Kotlin uses the same
/// syntax without the trailing semicolon.
pub fn convert(text: &str) -> Result<String, String> {
    let lines: Vec<&str> = text.lines().collect();
    let class_index = lines
        .iter()
        .position(|line| class_name(line).is_some())
        .ok_or_else(|| "no class declaration found".to_string())?;

    let class_indent = indent_of(lines[class_index]).to_string();
    let mut header = convert_class_header(lines[class_index])
        .ok_or_else(|| "no class declaration found".to_string())?;

    let mut out = Vec::new();
    // Package and import statements are already valid Kotlin once the Java
    // statement terminator is removed.
    for line in &lines[..class_index] {
        let code = code_before_comment(line).trim();
        if code.starts_with("package ") || code.starts_with("import ") {
            out.push(drop_trailing_semicolon(code).to_string());
        }
    }

    let mut start = class_index + 1;
    let opened = code_contains(&header, '{');
    let mut depth = brace_delta(&header);
    if !opened {
        // Kotlin accepts a brace on the next line, but keeping the class
        // header on one line makes the rest of the converter simpler.
        header.push_str(" {");
        depth = 1;
        if lines
            .get(start)
            .map(|line| code_before_comment(line).trim() == "{")
            .unwrap_or(false)
        {
            start += 1;
        }
    }
    out.push(header);

    if depth <= 0 {
        return Ok(out.join("\n"));
    }

    let mut i = start;
    let mut pending_annotations: Vec<String> = Vec::new();
    let mut companion_members: Vec<String> = Vec::new();
    let mut closed = false;

    while i < lines.len() {
        let line = lines[i];
        let code = code_before_comment(line).trim();

        if depth == 1 {
            if code == "}" {
                closed = true;
                break;
            }
            if code.is_empty() {
                out.push(String::new());
                i += 1;
                continue;
            }
            if code.starts_with("//") || code.starts_with("/*") || code.starts_with('*') {
                out.push(line.to_string());
                i += 1;
                continue;
            }
            if code.starts_with('@') {
                pending_annotations.push(code.to_string());
                i += 1;
                continue;
            }

            let Some(member) = collect_member(&lines, i) else {
                break;
            };
            let converted = convert_member(&member, &pending_annotations);
            pending_annotations.clear();

            if member.is_static {
                // Static Java members have no direct Kotlin equivalent; they
                // live in the class's companion object.
                for converted_line in converted {
                    companion_members.push(indent_more(&converted_line));
                }
            } else {
                out.extend(converted);
            }
            i = member.end;
            continue;
        }

        // A span that was not consumed as a member: keep moving so malformed
        // input cannot loop forever.
        out.push(transform_body_line(line));
        depth += brace_delta(line);
        i += 1;
    }

    if !companion_members.is_empty() {
        let companion_indent = format!("{class_indent}    ");
        out.push(format!("{companion_indent}companion object {{"));
        out.extend(companion_members);
        out.push(format!("{companion_indent}}}"));
    }

    if closed {
        out.push(format!("{class_indent}}}"));
    }
    Ok(out.join("\n"))
}

/// Property declaration lines (`val`/`var`) in a Kotlin source string.
///
/// Function bodies are tracked so a local `val` inside a method is not
/// mistaken for a field.
pub fn fields(kotlin: &str) -> Vec<String> {
    let mut found = Vec::new();
    let mut depth = 0i32;
    let mut function_bodies: Vec<i32> = Vec::new();

    for line in kotlin.lines() {
        let code = code_before_comment(line).trim();
        let inside_function = function_bodies
            .last()
            .is_some_and(|body_depth| depth >= *body_depth);

        if !inside_function && is_property_decl(code) {
            found.push(code.to_string());
        }

        let delta = brace_delta(line);
        let opens_function = find_word(code, "fun").is_some() && delta > 0;
        depth += delta;
        if opens_function {
            function_bodies.push(depth);
        }
        while let Some(body_depth) = function_bodies.last().copied() {
            if depth < body_depth {
                function_bodies.pop();
            } else {
                break;
            }
        }
    }

    found
}

/// `fun` declaration lines in a Kotlin source string.
pub fn methods(kotlin: &str) -> Vec<String> {
    kotlin
        .lines()
        .filter_map(|line| {
            let code = code_before_comment(line).trim();
            if is_fun_decl(code) {
                Some(code.to_string())
            } else {
                None
            }
        })
        .collect()
}

/// Whether the source looks like a test: a `Test` class or a `@Test` marker.
pub fn tests_exist(text: &str) -> bool {
    for line in text.lines() {
        let code = code_before_comment(line);
        for token in code.split_whitespace() {
            if token == "@Test" || token.starts_with("@Test(") {
                return true;
            }
            if let Some(annotation) = token.strip_prefix('@') {
                // Also accept fully-qualified JUnit annotations such as
                // `@org.junit.Test`.
                if annotation.rsplit('.').next() == Some("Test") {
                    return true;
                }
            }
        }
        if let Some(name) = class_name(code) {
            if name == "Test" || name.ends_with("Test") || name.ends_with("Tests") {
                return true;
            }
        }
    }
    false
}

/// Map a Java primitive or common type to its Kotlin name.
///
/// Unknown types map to `Any`; the converter itself preserves unknown class
/// names so `Foo` does not turn into `Any` in a declaration.
pub fn type_map(java: &str) -> &'static str {
    match java.trim() {
        "int" => "Int",
        "String" => "String",
        "boolean" => "Boolean",
        "void" => "Unit",
        "long" => "Long",
        "double" => "Double",
        "float" => "Float",
        "char" => "Char",
        _ => "Any",
    }
}

/// One-line count of Kotlin fields and methods.
pub fn summary(kotlin: &str) -> String {
    format!(
        "{} field(s), {} method(s)",
        fields(kotlin).len(),
        methods(kotlin).len()
    )
}

struct Member<'a> {
    header: Vec<&'a str>,
    body: Vec<&'a str>,
    end: usize,
    is_method: bool,
    is_static: bool,
}

/// Collect one class member: its declaration header, body lines and the first
/// line after it.
fn collect_member<'a>(lines: &[&'a str], start: usize) -> Option<Member<'a>> {
    let mut header = Vec::new();
    let mut j = start;
    let mut depth = 0i32;
    let mut opened = false;

    while j < lines.len() {
        let line = lines[j];
        header.push(line);
        depth += brace_delta(line);
        if code_contains(line, '{') {
            opened = true;
        }
        j += 1;
        if opened {
            break;
        }
        // A field or an abstract method ends at the semicolon.
        if code_before_comment(line).trim_end().ends_with(';') {
            break;
        }
    }
    if header.is_empty() {
        return None;
    }

    let mut body = Vec::new();
    while depth > 0 && j < lines.len() {
        let line = lines[j];
        body.push(line);
        depth += brace_delta(line);
        j += 1;
    }

    let joined = header
        .iter()
        .map(|line| code_before_comment(line))
        .collect::<Vec<_>>()
        .join(" ");
    let cutoff = joined.find(['{', ';']).unwrap_or(joined.len());
    let prefix = &joined[..cutoff];
    let paren = prefix.find('(');
    let equals = prefix.find('=');
    // `Foo f = new Foo();` has parentheses too, but the `=` comes first.
    let is_method = paren.is_some() && (equals.is_none() || paren < equals);

    Some(Member {
        header,
        body,
        end: j,
        is_method,
        is_static: find_word(prefix, "static").is_some(),
    })
}

fn convert_member(member: &Member<'_>, annotations: &[String]) -> Vec<String> {
    if member.is_method {
        convert_method(member, annotations)
    } else {
        convert_field(member, annotations)
    }
}

fn convert_field(member: &Member<'_>, annotations: &[String]) -> Vec<String> {
    let indent = member
        .header
        .first()
        .map(|line| indent_of(line))
        .unwrap_or("");
    let joined = member
        .header
        .iter()
        .map(|line| code_before_comment(line))
        .collect::<Vec<_>>()
        .join(" ");
    let code = joined
        .trim()
        .split('{')
        .next()
        .unwrap_or("")
        .trim()
        .trim_end_matches(';')
        .trim();

    let mut out = Vec::new();
    for annotation in annotations {
        // `@Override` is a method modifier, not a field annotation.
        if annotation.starts_with("@Override") {
            continue;
        }
        out.push(format!("{indent}{annotation}"));
    }

    let (left, initializer) = match code.find('=') {
        Some(index) => (code[..index].trim(), Some(code[index + 1..].trim())),
        None => (code, None),
    };

    let mut rest = left;
    let mut modifiers = Vec::new();
    let mut is_final = false;
    loop {
        let (word, tail) = split_first_word(rest);
        match word {
            "public" => rest = tail,
            "private" | "protected" | "internal" => {
                modifiers.push(word);
                rest = tail;
            }
            "static" => rest = tail,
            "final" => {
                is_final = true;
                rest = tail;
            }
            "transient" | "volatile" | "synchronized" | "native" | "abstract" => rest = tail,
            _ => break,
        }
    }

    while rest.trim_start().starts_with('@') {
        let (_, tail) = split_first_word(rest.trim_start());
        rest = tail;
    }
    let rest = rest.trim();

    let Some((type_part, name_part)) = split_type_name(rest) else {
        // Not a shape this converter understands; keep the line moving rather
        // than dropping source text.
        return vec![transform_body_line(member.header[0])];
    };

    let mut name = name_part.to_string();
    let mut java_type = type_part.to_string();
    // Java also allows the array brackets after the variable name.
    while name.ends_with("[]") {
        name.truncate(name.len() - 2);
        java_type.push_str("[]");
    }

    let keyword = if is_final { "val" } else { "var" };
    let mut line = String::new();
    line.push_str(indent);
    for modifier in &modifiers {
        line.push_str(modifier);
        line.push(' ');
    }
    line.push_str(keyword);
    line.push(' ');
    line.push_str(&name);
    line.push_str(": ");
    line.push_str(&kotlin_type(&java_type));
    if let Some(initializer) = initializer {
        let value = rewrite_expression(initializer);
        if !value.is_empty() {
            line.push_str(" = ");
            line.push_str(&value);
        }
    }
    out.push(line);
    out
}

fn convert_method(member: &Member<'_>, annotations: &[String]) -> Vec<String> {
    let indent = member
        .header
        .first()
        .map(|line| indent_of(line))
        .unwrap_or("");
    let joined = member
        .header
        .iter()
        .map(|line| code_before_comment(line))
        .collect::<Vec<_>>()
        .join(" ");
    let code = joined.trim();

    let Some(open) = code.find('(') else {
        return vec![transform_body_line(member.header[0])];
    };
    let close = matching_paren(code, open).unwrap_or(code.len());
    let before = &code[..open];
    let parameter_text = if close > open {
        &code[open + 1..close]
    } else {
        ""
    };

    let words: Vec<&str> = before.split_whitespace().collect();
    let mut index = 0;
    let mut modifiers = Vec::new();
    let mut is_override = annotations
        .iter()
        .any(|annotation| annotation.starts_with("@Override"));

    // Annotations can also be written on the method line itself.
    while index < words.len() && words[index].starts_with('@') {
        if words[index].starts_with("@Override") {
            is_override = true;
        }
        index += 1;
    }
    while index < words.len() {
        match words[index] {
            "public" => index += 1,
            "private" | "protected" | "internal" => {
                modifiers.push(words[index]);
                index += 1;
            }
            "static" => index += 1,
            "final" | "synchronized" | "native" | "default" | "strictfp" => index += 1,
            "abstract" => {
                modifiers.push("abstract");
                index += 1;
            }
            _ => break,
        }
    }

    let rest = &words[index..];
    let (return_type, name) = if rest.is_empty() {
        (String::new(), "unknown")
    } else if rest.len() == 1 {
        (String::new(), rest[0])
    } else {
        (rest[..rest.len() - 1].join(" "), rest[rest.len() - 1])
    };

    let mut out = Vec::new();
    for annotation in annotations {
        if annotation.starts_with("@Override") {
            continue;
        }
        out.push(format!("{indent}{annotation}"));
    }

    let mut signature = String::new();
    signature.push_str(indent);
    for modifier in &modifiers {
        signature.push_str(modifier);
        signature.push(' ');
    }
    if is_override {
        signature.push_str("override ");
    }

    let params = convert_params(parameter_text);
    if return_type.is_empty() {
        signature.push_str("constructor(");
        signature.push_str(&params);
        signature.push(')');
    } else {
        signature.push_str("fun ");
        signature.push_str(name);
        signature.push('(');
        signature.push_str(&params);
        signature.push_str("): ");
        signature.push_str(&kotlin_type(&return_type));
    }

    let has_open = code_contains(&joined, '{');
    let has_close = code_contains(&joined, '}');
    if has_open {
        if member.body.is_empty() {
            signature.push_str(if has_close { " {}" } else { " {" });
        } else {
            signature.push_str(" {");
        }
    }
    out.push(signature);

    for line in &member.body {
        out.push(transform_body_line(line));
    }
    out
}

fn convert_params(text: &str) -> String {
    split_top_level(text, ',')
        .into_iter()
        .filter_map(convert_param)
        .collect::<Vec<_>>()
        .join(", ")
}

fn convert_param(param: &str) -> Option<String> {
    let mut cleaned = String::new();
    for word in param.split_whitespace() {
        // Parameter annotations and `final` have no Kotlin spelling here.
        if word.starts_with('@') || word == "final" {
            continue;
        }
        if !cleaned.is_empty() {
            cleaned.push(' ');
        }
        cleaned.push_str(word);
    }
    let cleaned = cleaned.trim();
    if cleaned.is_empty() {
        return None;
    }

    let (mut java_type, mut name) = match split_type_name(cleaned) {
        Some((ty, name)) => (ty.to_string(), name.to_string()),
        None => ("Any".to_string(), cleaned.to_string()),
    };
    while name.ends_with("[]") {
        name.truncate(name.len() - 2);
        java_type.push_str("[]");
    }

    let mut vararg = false;
    if java_type.ends_with("...") {
        java_type.truncate(java_type.len() - 3);
        vararg = true;
    }

    let mapped = kotlin_type(&java_type);
    if vararg {
        Some(format!("vararg {name}: {mapped}"))
    } else {
        Some(format!("{name}: {mapped}"))
    }
}

/// Kotlin type spelling used inside converted declarations.
///
/// Unlike the public `type_map`, this keeps unknown class names: converting
/// `Foo` to `Any` would lose the type of a `new Foo()` initializer.
fn kotlin_type(java: &str) -> String {
    let java = java.trim();
    if java.is_empty() {
        return "Any".to_string();
    }
    if let Some(inner) = java.strip_suffix("[]") {
        let element = kotlin_type(inner);
        return match element.as_str() {
            "Int" => "IntArray".to_string(),
            "Long" => "LongArray".to_string(),
            "Double" => "DoubleArray".to_string(),
            "Float" => "FloatArray".to_string(),
            "Char" => "CharArray".to_string(),
            "Boolean" => "BooleanArray".to_string(),
            "Byte" => "ByteArray".to_string(),
            "Short" => "ShortArray".to_string(),
            _ => format!("Array<{element}>"),
        };
    }

    match java {
        "int" | "Integer" => "Int".to_string(),
        "String" => "String".to_string(),
        "boolean" | "Boolean" => "Boolean".to_string(),
        "void" | "Void" => "Unit".to_string(),
        "long" | "Long" => "Long".to_string(),
        "double" | "Double" => "Double".to_string(),
        "float" | "Float" => "Float".to_string(),
        "char" | "Character" => "Char".to_string(),
        "byte" | "Byte" => "Byte".to_string(),
        "short" | "Short" => "Short".to_string(),
        "Object" => "Any".to_string(),
        other => other.to_string(),
    }
}

fn transform_body_line(line: &str) -> String {
    let indent = indent_of(line);
    let rewritten = rewrite_expression(line.trim_start());
    format!("{indent}{rewritten}")
}

/// Rewrite the Java spellings that have direct Kotlin counterparts.
fn rewrite_expression(text: &str) -> String {
    let mut value = text.trim().to_string();
    value = value.replace("System.out.println(", "println(");
    value = value.replace("System.out.print(", "print(");
    value = value.replace("new ", "");
    drop_trailing_semicolon(&value).to_string()
}

fn drop_trailing_semicolon(text: &str) -> &str {
    let trimmed = text.trim_end();
    if let Some(stripped) = trimmed.strip_suffix(';') {
        stripped.trim_end()
    } else {
        trimmed
    }
}

fn convert_class_header(line: &str) -> Option<String> {
    let code = code_before_comment(line);
    let class_index = find_word(code, "class")?;
    let indent = indent_of(line);
    let before = code[..class_index].trim();
    let after = &code[class_index..];

    let mut modifiers = Vec::new();
    for word in before.split_whitespace() {
        match word {
            // Kotlin has no top-level `public` and classes are final by
            // default, so `public` and `final` both disappear.
            "public" | "private" | "protected" | "final" | "static" => {}
            "abstract" => modifiers.push("abstract"),
            "sealed" => modifiers.push("sealed"),
            _ => {}
        }
    }

    let mut out = String::new();
    out.push_str(indent);
    for modifier in modifiers {
        out.push_str(modifier);
        out.push(' ');
    }
    out.push_str(after.trim_end());
    Some(out)
}

fn class_name(line: &str) -> Option<&str> {
    let code = code_before_comment(line);
    let class_index = find_word(code, "class")?;
    let rest = code[class_index + "class".len()..].trim_start();
    let end = rest
        .find(|ch: char| !(ch.is_alphanumeric() || ch == '_' || ch == '$'))
        .unwrap_or(rest.len());
    if end == 0 {
        None
    } else {
        Some(&rest[..end])
    }
}

fn split_type_name(text: &str) -> Option<(&str, &str)> {
    let text = text.trim();
    let split = text.rfind(char::is_whitespace)?;
    let ty = text[..split].trim();
    let name = text[split..].trim();
    if ty.is_empty() || name.is_empty() {
        None
    } else {
        Some((ty, name))
    }
}

fn split_first_word(text: &str) -> (&str, &str) {
    let text = text.trim_start();
    match text.find(char::is_whitespace) {
        Some(index) => (&text[..index], text[index..].trim_start()),
        None => (text, ""),
    }
}

fn split_top_level(text: &str, separator: char) -> Vec<&str> {
    let mut parts = Vec::new();
    let mut start = 0;
    let mut depth = 0i32;
    let mut angle = 0i32;

    for (index, ch) in text.char_indices() {
        match ch {
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => depth -= 1,
            '<' => angle += 1,
            '>' => angle -= 1,
            _ => {}
        }
        if ch == separator && depth == 0 && angle == 0 {
            parts.push(&text[start..index]);
            start = index + 1;
        }
    }
    parts.push(&text[start..]);
    parts
}

fn matching_paren(text: &str, open: usize) -> Option<usize> {
    let mut depth = 0i32;
    for (index, ch) in text.char_indices().skip_while(|(index, _)| *index < open) {
        match ch {
            '(' => depth += 1,
            ')' => {
                depth -= 1;
                if depth == 0 {
                    return Some(index);
                }
            }
            _ => {}
        }
    }
    None
}

fn is_property_decl(code: &str) -> bool {
    for word in code.split_whitespace() {
        if word.starts_with('@') {
            continue;
        }
        match word {
            "val" | "var" => {
                return code
                    .split_whitespace()
                    .skip_while(|candidate| *candidate != word)
                    .nth(1)
                    .is_some_and(|name| {
                        name.chars()
                            .next()
                            .is_some_and(|ch| ch.is_alphabetic() || ch == '_')
                    })
            }
            "public" | "private" | "protected" | "internal" | "lateinit" | "const" | "override"
            | "open" | "final" | "abstract" | "inline" | "suspend" | "tailrec" | "operator"
            | "infix" | "external" | "actual" | "expect" => {}
            _ => return false,
        }
    }
    false
}

fn is_fun_decl(code: &str) -> bool {
    let Some(index) = find_word(code, "fun") else {
        return false;
    };
    let after = code[index + "fun".len()..].trim_start();
    let Some(first) = after.chars().next() else {
        return false;
    };
    (first.is_alphabetic() || first == '_' || first == '<') && after.contains('(')
}

fn indent_of(line: &str) -> &str {
    let trimmed = line.trim_start();
    &line[..line.len() - trimmed.len()]
}

fn indent_more(line: &str) -> String {
    if line.trim().is_empty() {
        String::new()
    } else {
        format!("    {line}")
    }
}

fn find_word(text: &str, word: &str) -> Option<usize> {
    for (index, _) in text.match_indices(word) {
        let before = text[..index].chars().next_back();
        let after = text[index + word.len()..].chars().next();
        if !before.is_some_and(is_ident_char) && !after.is_some_and(is_ident_char) {
            return Some(index);
        }
    }
    None
}

fn is_ident_char(ch: char) -> bool {
    ch.is_alphanumeric() || ch == '_' || ch == '$'
}

fn code_before_comment(line: &str) -> &str {
    let mut quote: Option<char> = None;
    let mut escaped = false;
    let mut chars = line.char_indices().peekable();

    while let Some((index, ch)) = chars.next() {
        if let Some(active) = quote {
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == active {
                quote = None;
            }
            continue;
        }
        match ch {
            '"' | '\'' => quote = Some(ch),
            '/' if chars.peek().map(|(_, next)| *next) == Some('/') => {
                return &line[..index];
            }
            _ => {}
        }
    }
    line
}

fn brace_delta(line: &str) -> i32 {
    let code = code_before_comment(line);
    let mut delta = 0;
    let mut quote: Option<char> = None;
    let mut escaped = false;

    for ch in code.chars() {
        if let Some(active) = quote {
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == active {
                quote = None;
            }
            continue;
        }
        match ch {
            '"' | '\'' => quote = Some(ch),
            '{' => delta += 1,
            '}' => delta -= 1,
            _ => {}
        }
    }
    delta
}

fn code_contains(line: &str, needle: char) -> bool {
    let code = code_before_comment(line);
    let mut quote: Option<char> = None;
    let mut escaped = false;

    for ch in code.chars() {
        if let Some(active) = quote {
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == active {
                quote = None;
            }
            continue;
        }
        match ch {
            '"' | '\'' => quote = Some(ch),
            _ if ch == needle => return true,
            _ => {}
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn converts_basic_class() {
        let java = "public class Foo {\n}";
        assert_eq!(convert(java).unwrap(), "class Foo {\n}");
    }

    #[test]
    fn converts_field_types() {
        let java = concat!(
            "public class Foo {\n",
            "    private int count = 0;\n",
            "    private String name;\n",
            "    private boolean ready = false;\n",
            "    private long big = 1L;\n",
            "    private double ratio = 1.5;\n",
            "    private float fraction = 0.5f;\n",
            "    private char letter = 'a';\n",
            "}\n"
        );
        let kotlin = convert(java).unwrap();
        assert!(kotlin.contains("private var count: Int = 0"));
        assert!(kotlin.contains("private var name: String"));
        assert!(kotlin.contains("private var ready: Boolean = false"));
        assert!(kotlin.contains("private var big: Long = 1L"));
        assert!(kotlin.contains("private var ratio: Double = 1.5"));
        assert!(kotlin.contains("private var fraction: Float = 0.5f"));
        assert!(kotlin.contains("private var letter: Char = 'a'"));
    }

    #[test]
    fn converts_method_return_type_and_params() {
        let java = concat!(
            "public class Foo {\n",
            "    public String bar(int a) {\n",
            "        return \"x\";\n",
            "    }\n",
            "}\n"
        );
        let kotlin = convert(java).unwrap();
        assert!(kotlin.contains("fun bar(a: Int): String {"));
        assert!(kotlin.contains("return \"x\""));
    }

    #[test]
    fn converts_override_annotation() {
        let java = concat!(
            "public class Foo {\n",
            "    @Override\n",
            "    public String toString() {\n",
            "        return \"x\";\n",
            "    }\n",
            "}\n"
        );
        let kotlin = convert(java).unwrap();
        assert!(kotlin.contains("override fun toString(): String {"));
        assert!(!kotlin.contains("@Override"));
    }

    #[test]
    fn converts_static_members_to_companion_object() {
        let java = concat!(
            "public class Foo {\n",
            "    private static int count = 0;\n",
            "    public static void main(String[] args) {\n",
            "        System.out.println(args);\n",
            "    }\n",
            "}\n"
        );
        let kotlin = convert(java).unwrap();
        assert!(kotlin.contains("companion object {"));
        assert!(kotlin.contains("private var count: Int = 0"));
        assert!(kotlin.contains("fun main(args: Array<String>): Unit {"));
        assert!(kotlin.contains("println(args)"));
    }

    #[test]
    fn converts_new_and_println() {
        let java = concat!(
            "public class Foo {\n",
            "    public Foo make() {\n",
            "        System.out.println(\"making\");\n",
            "        return new Foo();\n",
            "    }\n",
            "}\n"
        );
        let kotlin = convert(java).unwrap();
        assert!(kotlin.contains("println(\"making\")"));
        assert!(kotlin.contains("return Foo()"));
        assert!(!kotlin.contains("new Foo"));
    }

    #[test]
    fn missing_class_is_an_error() {
        assert!(convert("public void run() {}").is_err());
    }

    #[test]
    fn extracts_fields_and_methods() {
        let java = concat!(
            "public class Foo {\n",
            "    private int a = 0;\n",
            "    public int one() {\n",
            "        return a;\n",
            "    }\n",
            "    private String b = \"x\";\n",
            "    public void two() {\n",
            "    }\n",
            "}\n"
        );
        let kotlin = convert(java).unwrap();
        let fields = fields(&kotlin);
        let methods = methods(&kotlin);
        assert_eq!(
            fields,
            vec!["private var a: Int = 0", "private var b: String = \"x\""]
        );
        assert_eq!(methods, vec!["fun one(): Int {", "fun two(): Unit {"]);
    }

    #[test]
    fn detects_tests() {
        assert!(tests_exist("@Test\npublic void works() {}"));
        assert!(tests_exist("public class FooTest {\n}"));
        assert!(tests_exist(
            "public class Foo {\n    @org.junit.Test\n    public void works() {}\n}"
        ));
        assert!(!tests_exist("public class Foo {\n}"));
    }

    #[test]
    fn maps_types() {
        assert_eq!(type_map("int"), "Int");
        assert_eq!(type_map("String"), "String");
        assert_eq!(type_map("boolean"), "Boolean");
        assert_eq!(type_map("void"), "Unit");
        assert_eq!(type_map("long"), "Long");
        assert_eq!(type_map("double"), "Double");
        assert_eq!(type_map("float"), "Float");
        assert_eq!(type_map("char"), "Char");
        assert_eq!(type_map("Foo"), "Any");
    }

    #[test]
    fn summarizes_counts() {
        let java = concat!(
            "public class Foo {\n",
            "    private int a = 0;\n",
            "    private int b = 0;\n",
            "    public void one() {}\n",
            "    public void two() {}\n",
            "    public void three() {}\n",
            "}\n"
        );
        let kotlin = convert(java).unwrap();
        assert_eq!(summary(&kotlin), "2 field(s), 3 method(s)");
    }
}
