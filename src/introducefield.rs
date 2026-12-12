//! Introduce field from expression (parity catalog RS-472).
//!
//! Promotes a local expression to instance state: the selected expression is
//! replaced by a field name and the field declaration is inserted before the
//! method that used it, at the chosen initialization location.
//!
//! This is a heuristic over characters, not a parser: quotes and comments are
//! masked so braces or `fun` inside them do not count, and the method is found
//! by walking outwards from the cursor line to the nearest enclosing
//! declaration. Offsets are CHARACTER offsets, matching the editor's selection
//! model, and lines are 1-based.

/// The trimmed selected expression, or `None` when it is empty or out of range.
pub fn selection(text: &str, start: usize, end: usize) -> Option<String> {
    let chars: Vec<char> = text.chars().collect();
    // `end > len` is the only out-of-range case left once `start < end` holds:
    // a shorter `start` is always a valid index then.
    if start >= end || end > chars.len() {
        return None;
    }
    let selected: String = chars[start..end].iter().collect();
    let trimmed = selected.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.to_string())
    }
}

/// The last identifier of `expression` as a lowerCamelCase name, or `value`.
///
/// Quoted literals are skipped: their contents are text, not identifiers.
pub fn suggest_name(expression: &str) -> String {
    let chars: Vec<char> = expression.chars().collect();
    let mut last: Option<String> = None;
    let mut index = 0;
    while index < chars.len() {
        let ch = chars[index];
        if ch == '"' || ch == '\'' {
            index = skip_quoted(&chars, index, ch);
        } else if is_ident_start(ch) {
            let begin = index;
            while index < chars.len() && is_ident_part(chars[index]) {
                index += 1;
            }
            last = Some(chars[begin..index].iter().collect());
        } else {
            index += 1;
        }
    }
    match last {
        Some(ident) => lower_camel_case(&ident),
        None => "value".to_string(),
    }
}

/// Validate a lowerCamelCase identifier for Kotlin or Java.
pub fn validate_name(name: &str) -> Result<(), String> {
    if name.is_empty() {
        return Err("name is empty".to_string());
    }
    let mut chars = name.chars();
    let first = chars.next().unwrap_or(' ');
    if !first.is_alphabetic() || !first.is_lowercase() {
        return Err("name must start with a lowercase letter".to_string());
    }
    for ch in chars {
        if !ch.is_alphanumeric() {
            return Err(format!("'{ch}' is not allowed in a lowerCamelCase name"));
        }
    }
    if is_keyword(name) {
        return Err(format!("'{name}' is a reserved word"));
    }
    Ok(())
}

/// The field declaration for `expression`, in Kotlin or Java syntax.
///
/// `ty` overrides the inferred type; without it integer literals become
/// `Int`/`int` and quoted literals `String`.
pub fn declaration(name: &str, expression: &str, ty: Option<&str>, language: &str) -> String {
    let java = is_java(language);
    let expression = expression.trim();
    let ty = match ty.map(str::trim).filter(|ty| !ty.is_empty()) {
        Some(ty) => ty.to_string(),
        None => infer_type(expression, java),
    };
    if java {
        format!("private {ty} {name} = {expression};")
    } else {
        format!("private val {name}: {ty} = {expression}")
    }
}

/// Insert `declaration` as a field before the method containing 1-based `line`.
///
/// The field keeps the method's indentation, and the line ending of the method
/// line is reused so CRLF documents stay CRLF. `None` when no enclosing method
/// is found.
pub fn initialize_in(text: &str, line: usize, declaration: &str) -> Option<String> {
    let lines = split_lines(text);
    if line == 0 || line > lines.len() {
        return None;
    }
    let masks = line_masks(&lines);
    let method = method_containing(&lines, &masks, line - 1)?;

    let indent = indent_of(lines[method].0);
    // A method line without an ending is the last line: the inserted field
    // still needs a newline to stay on its own line.
    let ending = if lines[method].1.is_empty() {
        "\n"
    } else {
        lines[method].1
    };
    let mut output = String::with_capacity(text.len() + declaration.len() + indent.len() + 2);
    for (index, (content, line_ending)) in lines.iter().enumerate() {
        if index == method {
            output.push_str(&indent);
            output.push_str(declaration.trim());
            output.push_str(ending);
        }
        output.push_str(content);
        output.push_str(line_ending);
    }
    Some(output)
}

/// Replace the character range `[start, end)` with `name`.
///
/// Out-of-range bounds are clamped; an empty range leaves the text unchanged.
pub fn replace(text: &str, start: usize, end: usize, name: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    let start = start.min(chars.len());
    let end = end.min(chars.len());
    if start >= end {
        return text.to_string();
    }
    let mut output = String::with_capacity(text.len());
    output.extend(chars[..start].iter());
    output.push_str(name);
    output.extend(chars[end..].iter());
    output
}

/// One-line description of the introduced field: `field foo: Int`.
pub fn summary(name: &str, ty: Option<&str>) -> String {
    match ty.map(str::trim).filter(|ty| !ty.is_empty()) {
        Some(ty) => format!("field {name}: {ty}"),
        None => format!("field {name}"),
    }
}

/// LowerCamelCase form of one identifier: `URLParser` -> `urlParser`,
/// `MAX_SIZE` -> `maxSize`.
fn lower_camel_case(ident: &str) -> String {
    let words: Vec<&str> = ident
        .split(|ch: char| !ch.is_alphanumeric())
        .filter(|word| !word.is_empty())
        .collect();
    let Some((first, rest)) = words.split_first() else {
        return "value".to_string();
    };
    let mut name = decapitalize(first);
    for word in rest {
        name.push_str(&capitalize(word));
    }
    name
}

/// Lowercase the leading acronym but keep the capital that starts the next
/// word: `URLParser` -> `urlParser`, `Person` -> `person`, `URL` -> `url`.
fn decapitalize(word: &str) -> String {
    let chars: Vec<char> = word.chars().collect();
    let mut upper = 0;
    while upper < chars.len() && chars[upper].is_uppercase() {
        upper += 1;
    }
    if upper == 0 {
        return word.to_string();
    }
    let lower_count = if upper > 1 && upper < chars.len() && chars[upper].is_lowercase() {
        upper - 1
    } else {
        upper
    };
    let mut output = String::new();
    for ch in &chars[..lower_count] {
        output.extend(ch.to_lowercase());
    }
    output.extend(&chars[lower_count..]);
    output
}

/// Capitalize one word; an all-uppercase word is folded: `SIZE` -> `Size`.
fn capitalize(word: &str) -> String {
    let mut chars = word.chars();
    let Some(first) = chars.next() else {
        return String::new();
    };
    let rest: String = chars.collect();
    if rest.chars().all(|ch| ch.is_uppercase() || !ch.is_alphabetic()) {
        format!("{}{}", first.to_uppercase(), rest.to_lowercase())
    } else {
        format!("{}{}", first.to_uppercase(), rest)
    }
}

fn is_java(language: &str) -> bool {
    language.trim().eq_ignore_ascii_case("java")
}

/// Type used when the caller does not supply one.
fn infer_type(expression: &str, java: bool) -> String {
    if is_quoted(expression) {
        "String".to_string()
    } else if is_integer_literal(expression) {
        if java { "int" } else { "Int" }.to_string()
    } else if matches!(expression, "true" | "false") {
        if java { "boolean" } else { "Boolean" }.to_string()
    } else if is_decimal_literal(expression) {
        if java { "double" } else { "Double" }.to_string()
    } else if java {
        "Object".to_string()
    } else {
        "Any".to_string()
    }
}

fn is_quoted(expression: &str) -> bool {
    matches!(expression.chars().next(), Some('"') | Some('\''))
}

fn is_integer_literal(expression: &str) -> bool {
    let digits = expression.trim_start_matches(|ch| ch == '-' || ch == '+');
    let digits = digits
        .strip_suffix('L')
        .or_else(|| digits.strip_suffix('l'))
        .unwrap_or(digits);
    !digits.is_empty() && digits.chars().all(|ch| ch.is_ascii_digit() || ch == '_')
}

fn is_decimal_literal(expression: &str) -> bool {
    let digits = expression.trim_start_matches(|ch| ch == '-' || ch == '+');
    let digits = digits
        .strip_suffix('f')
        .or_else(|| digits.strip_suffix('F'))
        .or_else(|| digits.strip_suffix('d'))
        .or_else(|| digits.strip_suffix('D'))
        .unwrap_or(digits);
    // A dot is what separates a decimal from the integer case; exponents are
    // deliberately not guessed at.
    !digits.is_empty()
        && digits.contains('.')
        && digits
            .chars()
            .all(|ch| ch.is_ascii_digit() || ch == '.' || ch == '_')
}

/// Reserved words shared by Kotlin and Java.
fn is_keyword(word: &str) -> bool {
    matches!(
        word,
        // Kotlin hard keywords.
        "as" | "break"
            | "class"
            | "continue"
            | "do"
            | "else"
            | "false"
            | "for"
            | "fun"
            | "if"
            | "in"
            | "interface"
            | "is"
            | "null"
            | "object"
            | "package"
            | "return"
            | "super"
            | "this"
            | "throw"
            | "true"
            | "try"
            | "typealias"
            | "typeof"
            | "val"
            | "var"
            | "when"
            | "while"
            // Java keywords not already listed.
            | "abstract"
            | "assert"
            | "boolean"
            | "byte"
            | "case"
            | "catch"
            | "char"
            | "const"
            | "default"
            | "double"
            | "enum"
            | "extends"
            | "final"
            | "finally"
            | "float"
            | "goto"
            | "implements"
            | "import"
            | "instanceof"
            | "int"
            | "long"
            | "native"
            | "new"
            | "private"
            | "protected"
            | "public"
            | "short"
            | "static"
            | "strictfp"
            | "switch"
            | "synchronized"
            | "throws"
            | "transient"
            | "void"
            | "volatile"
    )
}

/// Nearest line at or above `target` that starts a method and still contains
/// `target` inside its braces.
fn method_containing(lines: &[(&str, &str)], masks: &[Vec<bool>], target: usize) -> Option<usize> {
    for index in (0..=target).rev() {
        if !is_method_start(lines, masks, index) {
            continue;
        }
        // The signature line itself belongs to the method; later lines must be
        // inside the body opened by it.
        if index == target || depth_between(lines, masks, index, target) > 0 {
            return Some(index);
        }
    }
    None
}

/// Whether the line opens a method declaration (Kotlin `fun` or Java style).
fn is_method_start(lines: &[(&str, &str)], masks: &[Vec<bool>], index: usize) -> bool {
    let chars: Vec<char> = lines[index].0.chars().collect();
    let mask = &masks[index];
    let Some(start) = chars.iter().position(|ch| !ch.is_whitespace()) else {
        return false;
    };
    // A comment body or an annotation is not a declaration.
    if !mask.get(start).copied().unwrap_or(false) || chars[start] == '@' {
        return false;
    }

    let words = code_words(&chars, mask);
    if words.iter().any(|word| word.as_str() == "fun") {
        return true;
    }

    // Java-style declarations: modifiers or a return type before `name(...)`.
    let Some(open) = find_code(&chars, mask, '(') else {
        return false;
    };
    if rfind_code(&chars, mask, ')').is_none() {
        return false;
    }
    let first = words.first().map(|word| word.as_str()).unwrap_or("");
    if is_control_word(first) || !looks_like_declaration_start(first) {
        return false;
    }
    // An initializer or a member call is not a declaration.
    if (0..open).any(|i| mask[i] && (chars[i] == '=' || chars[i] == '.')) {
        return false;
    }
    // A bare call `foo()` has only the name before the parentheses.
    words.len() >= 2
}

/// Brace depth at the start of `target`, counted from the start of `index`.
fn depth_between(
    lines: &[(&str, &str)],
    masks: &[Vec<bool>],
    index: usize,
    target: usize,
) -> i32 {
    let mut depth = 0i32;
    for line_index in index..target {
        let chars: Vec<char> = lines[line_index].0.chars().collect();
        let mask = &masks[line_index];
        for (offset, &ch) in chars.iter().enumerate() {
            if !mask[offset] {
                continue;
            }
            match ch {
                '{' => depth += 1,
                '}' => depth -= 1,
                _ => {}
            }
        }
    }
    depth
}

fn is_control_word(word: &str) -> bool {
    matches!(
        word,
        "if" | "for"
            | "while"
            | "when"
            | "switch"
            | "catch"
            | "do"
            | "else"
            | "try"
            | "return"
            | "throw"
            | "new"
            | "class"
            | "object"
            | "interface"
            | "enum"
            | "companion"
            | "init"
            | "constructor"
    )
}

/// First word that can begin a Java declaration.
fn looks_like_declaration_start(word: &str) -> bool {
    is_modifier(word)
        || is_primitive(word)
        || word
            .chars()
            .next()
            .map_or(false, |ch| ch.is_uppercase())
}

fn is_modifier(word: &str) -> bool {
    matches!(
        word,
        "public" | "private"
            | "protected"
            | "internal"
            | "static"
            | "final"
            | "abstract"
            | "synchronized"
            | "native"
            | "strictfp"
            | "default"
            | "override"
            | "open"
            | "suspend"
            | "inline"
            | "operator"
            | "tailrec"
            | "external"
            | "actual"
            | "expect"
            | "sealed"
    )
}

fn is_primitive(word: &str) -> bool {
    matches!(
        word,
        "void" | "int"
            | "long"
            | "short"
            | "byte"
            | "char"
            | "boolean"
            | "float"
            | "double"
            | "val"
            | "var"
    )
}

fn code_words(chars: &[char], mask: &[bool]) -> Vec<String> {
    let mut words = Vec::new();
    let mut index = 0;
    while index < chars.len() {
        if mask[index] && is_ident_start(chars[index]) {
            let begin = index;
            while index < chars.len() && mask[index] && is_ident_part(chars[index]) {
                index += 1;
            }
            words.push(chars[begin..index].iter().collect());
        } else {
            index += 1;
        }
    }
    words
}

fn find_code(chars: &[char], mask: &[bool], target: char) -> Option<usize> {
    (0..chars.len()).find(|&index| mask[index] && chars[index] == target)
}

fn rfind_code(chars: &[char], mask: &[bool], target: char) -> Option<usize> {
    (0..chars.len())
        .rev()
        .find(|&index| mask[index] && chars[index] == target)
}

/// Split into `(content, line ending)` pairs, preserving `\n` and `\r\n`.
fn split_lines(text: &str) -> Vec<(&str, &str)> {
    let mut lines = Vec::new();
    let mut rest = text;
    while !rest.is_empty() {
        match rest.find('\n') {
            Some(newline) => {
                let mut content_end = newline;
                if content_end > 0 && rest.as_bytes()[content_end - 1] == b'\r' {
                    content_end -= 1;
                }
                lines.push((&rest[..content_end], &rest[content_end..newline + 1]));
                rest = &rest[newline + 1..];
            }
            None => {
                lines.push((rest, ""));
                rest = "";
            }
        }
    }
    lines
}

/// Leading spaces and tabs of `line`.
fn indent_of(line: &str) -> String {
    line.chars()
        .take_while(|ch| *ch == ' ' || *ch == '\t')
        .collect()
}

/// Lexer state that survives a line break.
#[derive(Default)]
struct ScanState {
    in_block_comment: bool,
    in_raw_string: bool,
}

fn line_masks(lines: &[(&str, &str)]) -> Vec<Vec<bool>> {
    let mut state = ScanState::default();
    lines
        .iter()
        .map(|(content, _)| code_mask(content, &mut state))
        .collect()
}

/// Mark which characters of the line are code rather than string or comment.
fn code_mask(line: &str, state: &mut ScanState) -> Vec<bool> {
    let chars: Vec<char> = line.chars().collect();
    let mut mask = vec![false; chars.len()];
    let mut index = 0;
    while index < chars.len() {
        if state.in_block_comment {
            if chars[index] == '*' && chars.get(index + 1) == Some(&'/') {
                state.in_block_comment = false;
                index += 2;
            } else {
                index += 1;
            }
            continue;
        }
        if state.in_raw_string {
            if chars[index] == '"'
                && chars.get(index + 1) == Some(&'"')
                && chars.get(index + 2) == Some(&'"')
            {
                state.in_raw_string = false;
                index += 3;
            } else {
                index += 1;
            }
            continue;
        }
        match chars[index] {
            '/' if chars.get(index + 1) == Some(&'/') => break,
            '/' if chars.get(index + 1) == Some(&'*') => {
                state.in_block_comment = true;
                index += 2;
            }
            '"' if chars.get(index + 1) == Some(&'"') && chars.get(index + 2) == Some(&'"') => {
                state.in_raw_string = true;
                index += 3;
            }
            '"' | '\'' => index = skip_quoted(&chars, index, chars[index]),
            _ => {
                mask[index] = true;
                index += 1;
            }
        }
    }
    mask
}

/// Offset just past the quoted literal that starts at `start`.
fn skip_quoted(chars: &[char], start: usize, quote: char) -> usize {
    let mut index = start + 1;
    while index < chars.len() {
        if chars[index] == '\\' {
            // The escaped character cannot close the literal.
            index += 2;
        } else if chars[index] == quote {
            return index + 1;
        } else {
            index += 1;
        }
    }
    index
}

fn is_ident_start(ch: char) -> bool {
    ch.is_alphabetic() || ch == '_'
}

fn is_ident_part(ch: char) -> bool {
    ch.is_alphanumeric() || ch == '_'
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn selection_trims() {
        let text = "  (a + b)  ";
        let end = text.chars().count();
        assert_eq!(
            selection(text, 0, end).as_deref(),
            Some("(a + b)"),
            "surrounding whitespace is dropped"
        );
    }

    #[test]
    fn selection_empty_is_none() {
        let text = "val x = 1";
        assert!(selection(text, 0, 0).is_none());
        assert!(selection(text, 3, 3).is_none());
        assert!(selection(text, 0, text.chars().count() + 5).is_none());
        // Whitespace-only selections trim to nothing.
        assert!(selection("   ", 0, 3).is_none());
    }

    #[test]
    fn suggest_name_from_call() {
        assert_eq!(suggest_name("user.fullName()"), "fullName");
        assert_eq!(suggest_name("order.totalPrice"), "totalPrice");
        assert_eq!(suggest_name("URLParser"), "urlParser");
    }

    #[test]
    fn suggest_name_default() {
        assert_eq!(suggest_name("42"), "value");
        assert_eq!(suggest_name("\"hello world\""), "value");
    }

    #[test]
    fn validate_good_name() {
        assert!(validate_name("totalPrice").is_ok());
        assert!(validate_name("count2").is_ok());
    }

    #[test]
    fn validate_bad_name() {
        assert!(validate_name("").is_err());
        assert!(validate_name("TotalPrice").is_err());
        assert!(validate_name("total_price").is_err());
        assert!(validate_name("2count").is_err());
        assert!(validate_name("class").is_err());
    }

    #[test]
    fn declaration_kotlin_with_type() {
        assert_eq!(
            declaration("answer", "compute()", Some("Int"), "kotlin"),
            "private val answer: Int = compute()"
        );
    }

    #[test]
    fn declaration_java_default_type() {
        assert_eq!(
            declaration("answer", "42", None, "java"),
            "private int answer = 42;"
        );
        assert_eq!(
            declaration("label", "\"hi\"", None, "java"),
            "private String label = \"hi\";"
        );
    }

    #[test]
    fn initialize_before_method() {
        let text = "class Box {\n    fun open() {\n        val size = 1\n    }\n}\n";
        let rewritten =
            initialize_in(text, 3, "private val size: Int = 1").expect("enclosing method");
        assert_eq!(
            rewritten,
            "class Box {\n    private val size: Int = 1\n    fun open() {\n        val size = 1\n    }\n}\n"
        );
    }

    #[test]
    fn initialize_no_method_is_none() {
        assert!(initialize_in("val x = 1\n", 1, "private val x: Int = 1").is_none());
        assert!(initialize_in("class Box {\n}\n", 1, "private val x: Int = 1").is_none());
        // Out-of-range lines are refused too.
        assert!(initialize_in("fun f() {\n}\n", 5, "private val x: Int = 1").is_none());
    }

    #[test]
    fn replace_substitutes_the_expression() {
        let text = "val total = a + b";
        // Character offset of the expression, not of the `a` in `val`.
        let start = text.find("a + b").expect("expression");
        assert_eq!(replace(text, start, start + 5, "sum"), "val total = sum");
        // An empty range leaves the text alone.
        assert_eq!(replace(text, start, start, "sum"), text);
    }

    #[test]
    fn summary_names_the_field() {
        assert_eq!(summary("foo", Some("Int")), "field foo: Int");
        assert_eq!(summary("foo", None), "field foo");
    }
}
