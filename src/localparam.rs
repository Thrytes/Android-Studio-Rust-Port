//! Convert a local variable into a parameter (parity catalog RS-474).
//!
//! A local `val name = <literal>` is promoted by deleting its declaration,
//! appending `name: <Type>` to the function's parameter list and passing the
//! value from every known caller. The type comes from the literal (Int,
//! String or Boolean), falling back to an explicit annotation.
//!
//! This is a heuristic over source text, not a compiler: the first `fun`
//! block is used, whole-word matches drive the counts, and text inside
//! strings or comments is never treated as code. All offsets are character
//! offsets so a multi-byte character cannot split a slice.

/// A parsed function header plus the body between its braces.
struct Function {
    name: String,
    params: Vec<String>,
    body: String,
    open_paren: usize,
    close_paren: usize,
    body_start: usize,
    body_end: usize,
}

/// A `val`/`var` declaration found inside a function body.
struct Declaration {
    /// Character offset of the `val`/`var` keyword.
    keyword: usize,
    /// Character offset just past the initializer.
    end: usize,
    /// Explicit type annotation, when the declaration has one.
    type_name: Option<String>,
    /// Initializer text, trimmed.
    literal: String,
}

/// Name, parameter names and body of the first function block in `text`.
pub fn parse_function(text: &str) -> Option<(String, Vec<String>, String)> {
    let chars: Vec<char> = text.chars().collect();
    let mask = code_mask(&chars);
    let function = parse_function_at(&chars, &mask)?;
    Some((function.name, function.params, function.body))
}

/// Whole-word uses of `name` in `body` after its declaration.
///
/// The declaration itself and its initializer are not uses. Member selections
/// such as `user.name` reference another value, not the local.
pub fn local_uses(body: &str, name: &str) -> usize {
    let chars: Vec<char> = body.chars().collect();
    let mask = code_mask(&chars);
    let Some(declaration) = find_declaration(&chars, &mask, name, 0, chars.len()) else {
        return 0;
    };
    word_occurrences(&chars, &mask, name, declaration.end)
        .into_iter()
        .filter(|&start| !is_member_access(&chars, start))
        .count()
}

/// Promote local `name` to a parameter, or `None` when that is not safe.
///
/// The local must be a literal declaration and must not be assigned again;
/// a second assignment would lose its value once it becomes a parameter.
pub fn convert(text: &str, name: &str) -> Option<String> {
    if name.is_empty() {
        return None;
    }
    let chars: Vec<char> = text.chars().collect();
    let mask = code_mask(&chars);
    let function = parse_function_at(&chars, &mask)?;
    let declaration =
        find_declaration(&chars, &mask, name, function.body_start, function.body_end)?;

    // One parameter can carry the value, but only if nothing writes to it
    // after the declaration.
    for start in word_occurrences(&chars, &mask, name, declaration.end) {
        if !is_member_access(&chars, start)
            && assigns_to(&chars, &mask, start, name.chars().count())
        {
            return None;
        }
    }

    let type_name = infer_type(&declaration.literal)
        .map(str::to_string)
        .or(declaration.type_name)?;
    let new_body = remove_declaration(
        &chars,
        declaration.keyword,
        declaration.end,
        function.body_start,
        function.body_end,
    );
    let new_params = append_parameter(
        &chars[function.open_paren + 1..function.close_paren],
        name,
        &type_name,
    );

    let mut out = String::with_capacity(text.len() + name.len() + type_name.len() + 4);
    out.extend(chars[..function.open_paren + 1].iter());
    out.extend(new_params.iter());
    out.extend(chars[function.close_paren..function.body_start].iter());
    out.extend(new_body.iter());
    out.extend(chars[function.body_end..].iter());
    Some(out)
}

/// Call sites of `function` as `(path, 1-based line)`, sorted.
///
/// A call is a whole-word name followed by `(`, so the declaration itself is
/// not a call site. Calls in strings or comments are ignored.
pub fn callers(files: &[(String, &str)], function: &str) -> Vec<(String, usize)> {
    let mut found = Vec::new();
    for (path, text) in files {
        let chars: Vec<char> = text.chars().collect();
        let mask = code_mask(&chars);
        let name_len = function.chars().count();
        for start in word_occurrences(&chars, &mask, function, 0) {
            if is_declaration(&chars, start) {
                continue;
            }
            if call_open(&chars, &mask, start, name_len).is_none() {
                continue;
            }
            let line = 1 + chars[..start].iter().filter(|&&ch| ch == '\n').count();
            found.push((path.clone(), line));
        }
    }
    found.sort();
    found
}

/// Rewritten file contents after passing `arg` at every call to `function`.
///
/// An empty call becomes `function(arg)`; otherwise the argument is inserted
/// as the last one. Files without a call are omitted.
pub fn update_callers(
    files: &[(String, &str)],
    function: &str,
    arg: &str,
) -> Vec<(String, String)> {
    let mut updated = Vec::new();
    for (path, text) in files {
        let chars: Vec<char> = text.chars().collect();
        let mask = code_mask(&chars);
        let name_len = function.chars().count();
        let mut opens = Vec::new();
        for start in word_occurrences(&chars, &mask, function, 0) {
            if is_declaration(&chars, start) {
                continue;
            }
            if let Some(open) = call_open(&chars, &mask, start, name_len) {
                opens.push(open);
            }
        }
        if opens.is_empty() {
            continue;
        }

        // Rewrite from the end so earlier offsets stay valid.
        let mut rewritten = chars;
        for open in opens.into_iter().rev() {
            let Some(close) = matching(&rewritten, open, '(', ')') else {
                continue;
            };
            let last = rewritten[open + 1..close]
                .iter()
                .rposition(|ch| !ch.is_whitespace())
                .map(|offset| open + 1 + offset);
            match last {
                None => {
                    rewritten.splice(open + 1..close, arg.chars());
                }
                Some(index) => {
                    // Keep a trailing comma from producing `,,`.
                    let insertion: Vec<char> = if rewritten[index] == ',' {
                        format!(" {arg}").chars().collect()
                    } else {
                        format!(", {arg}").chars().collect()
                    };
                    rewritten.splice(index + 1..index + 1, insertion);
                }
            }
        }
        updated.push((path.clone(), rewritten.into_iter().collect()));
    }
    updated
}

/// One-line result message for the refactoring preview.
pub fn summary(name: &str, callers: usize) -> String {
    format!("{name} promoted to a parameter, {callers} caller(s) updated")
}

/// Parse the first `fun` block, keeping the offsets needed for rewriting.
fn parse_function_at(chars: &[char], mask: &[bool]) -> Option<Function> {
    let keyword = find_keyword(chars, mask, "fun", 0)?;
    let mut index = keyword + "fun".len();
    skip_whitespace(chars, &mut index);

    let name_start = index;
    while index < chars.len() && mask[index] && is_ident_char(chars[index]) {
        index += 1;
    }
    if index == name_start {
        return None;
    }
    let name: String = chars[name_start..index].iter().collect();

    skip_whitespace(chars, &mut index);
    if chars.get(index) != Some(&'(') || !mask[index] {
        return None;
    }
    let close_paren = matching(chars, index, '(', ')')?;
    let params = param_names(&chars[index + 1..close_paren]);

    // Anything between the parameter list and `{` is a return type or
    // modifier; the first code brace starts the body.
    let mut cursor = close_paren + 1;
    while cursor < chars.len() && !(chars[cursor] == '{' && mask[cursor]) {
        cursor += 1;
    }
    if cursor >= chars.len() {
        return None;
    }
    let body_start = cursor + 1;
    let body_end = matching(chars, cursor, '{', '}')?;
    let body: String = chars[body_start..body_end].iter().collect();

    Some(Function {
        name,
        params,
        body,
        open_paren: index,
        close_paren,
        body_start,
        body_end,
    })
}

/// First whole-word `keyword` in code at or after `from`.
fn find_keyword(chars: &[char], mask: &[bool], keyword: &str, from: usize) -> Option<usize> {
    let needle: Vec<char> = keyword.chars().collect();
    if needle.is_empty() {
        return None;
    }
    let mut index = from;
    while index + needle.len() <= chars.len() {
        let end = index + needle.len();
        if chars[index..end] == needle[..]
            && mask[index..end].iter().all(|&code| code)
            && (index == 0 || !is_ident_char(chars[index - 1]))
            && (end == chars.len() || !is_ident_char(chars[end]))
        {
            return Some(index);
        }
        index += 1;
    }
    None
}

/// Parameter names from the text between the header parentheses.
fn param_names(chars: &[char]) -> Vec<String> {
    split_top_level(chars, ',')
        .iter()
        .filter_map(|part| param_name(part))
        .collect()
}

/// Leading name of one parameter, skipping `vararg`-style modifiers.
fn param_name(part: &[char]) -> Option<String> {
    let text: String = part.iter().collect();
    for word in text.split_whitespace() {
        let word = word.trim_matches(|ch: char| !is_ident_char(ch));
        if word.is_empty() || matches!(word, "vararg" | "noinline" | "crossinline") {
            continue;
        }
        return Some(word.to_string());
    }
    None
}

/// Split at top-level `separator`, ignoring separators in brackets or strings.
fn split_top_level(chars: &[char], separator: char) -> Vec<Vec<char>> {
    let mut parts = Vec::new();
    let mut start = 0;
    let mut paren = 0i32;
    let mut bracket = 0i32;
    let mut brace = 0i32;
    let mut angle = 0i32;
    let mut index = 0;
    while index < chars.len() {
        let current = chars[index];
        if current == '"' || current == '\'' {
            index = skip_quoted(chars, index);
            continue;
        }
        match current {
            '(' => paren += 1,
            ')' => paren -= 1,
            '[' => bracket += 1,
            ']' => bracket -= 1,
            '{' => brace += 1,
            '}' => brace -= 1,
            '<' => angle += 1,
            '>' => angle -= 1,
            _ => {}
        }
        if current == separator && paren == 0 && bracket == 0 && brace == 0 && angle <= 0 {
            parts.push(chars[start..index].to_vec());
            start = index + 1;
        }
        index += 1;
    }
    parts.push(chars[start..].to_vec());
    parts
}

/// Mark which characters are code rather than string or comment text.
fn code_mask(chars: &[char]) -> Vec<bool> {
    let mut mask = vec![false; chars.len()];
    let mut in_block = false;
    let mut index = 0;
    while index < chars.len() {
        match skip_non_code(chars, index, &mut in_block) {
            Some(next) => index = next,
            None => {
                mask[index] = true;
                index += 1;
            }
        }
    }
    mask
}

/// If a string or comment starts at `index`, return the index just past it.
///
/// `in_block` carries the block-comment state across lines.
fn skip_non_code(chars: &[char], index: usize, in_block: &mut bool) -> Option<usize> {
    let current = chars[index];
    if *in_block {
        if current == '*' && chars.get(index + 1) == Some(&'/') {
            *in_block = false;
            return Some(index + 2);
        }
        return Some(index + 1);
    }
    if current == '/' && chars.get(index + 1) == Some(&'/') {
        let mut next = index;
        while next < chars.len() && chars[next] != '\n' {
            next += 1;
        }
        return Some(next);
    }
    if current == '/' && chars.get(index + 1) == Some(&'*') {
        *in_block = true;
        return Some(index + 2);
    }
    if current == '"' {
        // Triple-quoted raw strings may span lines.
        if chars.get(index + 1) == Some(&'"') && chars.get(index + 2) == Some(&'"') {
            let mut next = index + 3;
            while next < chars.len() {
                if chars[next] == '"'
                    && chars.get(next + 1) == Some(&'"')
                    && chars.get(next + 2) == Some(&'"')
                {
                    return Some(next + 3);
                }
                next += 1;
            }
            return Some(next);
        }
        return Some(skip_quoted(chars, index));
    }
    if current == '\'' {
        return Some(skip_quoted(chars, index));
    }
    None
}

/// Offset just past the quoted literal that starts at `start`.
fn skip_quoted(chars: &[char], start: usize) -> usize {
    let quote = chars[start];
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

/// Matching close delimiter for the one at `open_index`, skipping text.
fn matching(chars: &[char], open_index: usize, open: char, close: char) -> Option<usize> {
    if chars.get(open_index) != Some(&open) {
        return None;
    }
    let mut depth = 0usize;
    let mut in_block = false;
    let mut index = open_index;
    while index < chars.len() {
        if let Some(next) = skip_non_code(chars, index, &mut in_block) {
            index = next;
            continue;
        }
        let current = chars[index];
        if current == open {
            depth += 1;
        } else if current == close {
            depth -= 1;
            if depth == 0 {
                return Some(index);
            }
        }
        index += 1;
    }
    None
}

/// Whole-word, code-only occurrences of `name` at or after `from`.
fn word_occurrences(chars: &[char], mask: &[bool], name: &str, from: usize) -> Vec<usize> {
    let needle: Vec<char> = name.chars().collect();
    let mut found = Vec::new();
    if needle.is_empty() {
        return found;
    }
    let mut index = from;
    while index + needle.len() <= chars.len() {
        let end = index + needle.len();
        if chars[index..end] == needle[..]
            && mask[index..end].iter().all(|&code| code)
            && (index == 0 || !is_ident_char(chars[index - 1]))
            && (end == chars.len() || !is_ident_char(chars[end]))
        {
            found.push(index);
            index = end;
        } else {
            index += 1;
        }
    }
    found
}

/// First `val`/`var` declaration of `name` inside `from..to`.
fn find_declaration(
    chars: &[char],
    mask: &[bool],
    name: &str,
    from: usize,
    to: usize,
) -> Option<Declaration> {
    if name.is_empty() {
        return None;
    }
    let name_len = name.chars().count();
    let mut index = from;
    while index < to {
        let next = match (
            find_keyword(chars, mask, "val", index),
            find_keyword(chars, mask, "var", index),
        ) {
            (Some(a), Some(b)) => a.min(b),
            (Some(a), None) => a,
            (None, Some(b)) => b,
            (None, None) => return None,
        };
        if next >= to {
            return None;
        }

        let mut cursor = next + "val".len();
        skip_whitespace(chars, &mut cursor);
        let name_end = cursor + name_len;
        if name_end <= to
            && chars[cursor..name_end].iter().copied().eq(name.chars())
            && (name_end == chars.len() || !is_ident_char(chars[name_end]))
            && mask[cursor..name_end].iter().all(|&code| code)
        {
            let mut after = name_end;
            skip_whitespace(chars, &mut after);
            let mut type_name = None;
            if chars.get(after) == Some(&':') {
                after += 1;
                let type_start = after;
                while after < chars.len() && chars[after] != '=' && chars[after] != '\n' {
                    after += 1;
                }
                let text: String = chars[type_start..after].iter().collect();
                if !text.trim().is_empty() {
                    type_name = Some(text.trim().to_string());
                }
            }
            while after < chars.len() && chars[after] != '=' {
                if chars[after] == '\n' {
                    break;
                }
                after += 1;
            }
            // `==` is a comparison, never an initializer.
            if chars.get(after) != Some(&'=') || chars.get(after + 1) == Some(&'=') {
                index = next + "val".len();
                continue;
            }

            let mut literal_start = after + 1;
            skip_whitespace(chars, &mut literal_start);
            let mut literal_end = literal_start;
            while literal_end < to && chars[literal_end] != '\n' {
                if chars[literal_end] == ';' && mask[literal_end] {
                    break;
                }
                literal_end += 1;
            }
            while literal_end > literal_start && chars[literal_end - 1].is_whitespace() {
                literal_end -= 1;
            }
            if literal_end > literal_start {
                let literal: String = chars[literal_start..literal_end].iter().collect();
                return Some(Declaration {
                    keyword: next,
                    end: literal_end,
                    type_name,
                    literal,
                });
            }
        }
        index = next + "val".len();
    }
    None
}

/// Remove a declaration, taking its whole line when it stands alone.
fn remove_declaration(
    chars: &[char],
    keyword: usize,
    end: usize,
    body_start: usize,
    body_end: usize,
) -> Vec<char> {
    let line_start = chars[body_start..keyword]
        .iter()
        .rposition(|&ch| ch == '\n')
        .map_or(body_start, |offset| body_start + offset + 1);
    let line_end = chars[end..body_end]
        .iter()
        .position(|&ch| ch == '\n')
        .map_or(body_end, |offset| end + offset);

    let prefix_is_indent = chars[line_start..keyword]
        .iter()
        .all(|ch| ch.is_whitespace());
    let suffix: String = chars[end..line_end].iter().collect();
    let suffix_is_empty = suffix.trim().is_empty() || suffix.trim_start().starts_with("//");

    // Only swallow the line break when the declaration has a line of its
    // own; otherwise removing the statement must keep the neighbours.
    let (remove_start, remove_end) =
        if line_start > body_start && prefix_is_indent && suffix_is_empty {
            let with_break = if line_end < body_end {
                line_end + 1
            } else {
                line_end
            };
            (line_start, with_break)
        } else {
            (keyword, end)
        };

    let mut body = Vec::with_capacity(body_end - body_start);
    body.extend(chars[body_start..remove_start].iter());
    body.extend(chars[remove_end..body_end].iter());
    body
}

/// Append `name: Type` to raw parameter text, keeping its layout.
fn append_parameter(params: &[char], name: &str, type_name: &str) -> Vec<char> {
    let mut out: Vec<char> = params.to_vec();
    let content_end = out
        .iter()
        .rposition(|ch| !ch.is_whitespace())
        .map_or(0, |index| index + 1);
    let trailing: Vec<char> = out[content_end..].to_vec();
    out.truncate(content_end);
    if !out.is_empty() {
        if out.last() == Some(&',') {
            out.push(' ');
        } else {
            out.extend(", ".chars());
        }
    }
    out.extend(format!("{name}: {type_name}").chars());
    out.extend(trailing);
    out
}

/// Type of a literal initializer, when it is one of the supported shapes.
fn infer_type(literal: &str) -> Option<&'static str> {
    let literal = literal.trim();
    if literal == "true" || literal == "false" {
        return Some("Boolean");
    }
    if literal.len() >= 2 && literal.starts_with('"') && literal.ends_with('"') {
        return Some("String");
    }
    if is_integer(literal) {
        return Some("Int");
    }
    None
}

/// Whether `text` is an integer literal, allowing a sign and `_` groups.
fn is_integer(text: &str) -> bool {
    let digits = text.strip_prefix('-').unwrap_or(text);
    !digits.is_empty()
        && digits.chars().any(|ch| ch.is_ascii_digit())
        && digits.chars().all(|ch| ch.is_ascii_digit() || ch == '_')
}

/// Whether the occurrence at `start` is followed by an assignment operator.
fn assigns_to(chars: &[char], mask: &[bool], start: usize, name_len: usize) -> bool {
    let mut index = start + name_len;
    while index < chars.len() && chars[index].is_whitespace() {
        index += 1;
    }
    if index >= chars.len() || !mask[index] {
        return false;
    }
    let current = chars[index];
    let next = chars.get(index + 1).copied();
    match current {
        // `==` compares; a single `=` assigns.
        '=' => next != Some('='),
        '+' | '-' | '*' | '/' | '%' => {
            next == Some('=') || ((current == '+' || current == '-') && next == Some(current))
        }
        _ => false,
    }
}

/// Whether the occurrence at `start` is selected from another value.
fn is_member_access(chars: &[char], start: usize) -> bool {
    if start == 0 {
        return false;
    }
    chars[start - 1] == '.' || (start >= 2 && chars[start - 1] == ':' && chars[start - 2] == ':')
}

/// Opening parenthesis of a call whose name starts at `start`.
fn call_open(chars: &[char], mask: &[bool], start: usize, name_len: usize) -> Option<usize> {
    let mut index = start + name_len;
    while index < chars.len() && chars[index].is_whitespace() {
        index += 1;
    }
    if chars.get(index) == Some(&'(') && mask.get(index).copied().unwrap_or(false) {
        Some(index)
    } else {
        None
    }
}

/// Whether the name at `start` belongs to a `fun` declaration.
fn is_declaration(chars: &[char], start: usize) -> bool {
    let mut index = start;
    loop {
        while index > 0 && chars[index - 1].is_whitespace() {
            index -= 1;
        }
        // `fun <T> name` puts a generic list between the keyword and name.
        if index > 0 && chars[index - 1] == '>' {
            let mut depth = 0i32;
            let mut cursor = index;
            while cursor > 0 {
                cursor -= 1;
                match chars[cursor] {
                    '>' => depth += 1,
                    '<' => {
                        depth -= 1;
                        if depth == 0 {
                            break;
                        }
                    }
                    _ => {}
                }
            }
            index = cursor;
            continue;
        }
        break;
    }
    let end = index;
    while index > 0 && is_ident_char(chars[index - 1]) {
        index -= 1;
    }
    chars[index..end].iter().copied().eq("fun".chars())
}

/// Characters that can extend an identifier.
fn is_ident_char(ch: char) -> bool {
    ch.is_alphanumeric() || ch == '_'
}

/// Advance past whitespace.
fn skip_whitespace(chars: &[char], index: &mut usize) {
    while *index < chars.len() && chars[*index].is_whitespace() {
        *index += 1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_the_first_function() {
        let text = "// fun ignored() {}\nfun add(a: Int, b: String = \"x,y\") {\n    val sum = a + b\n    return sum\n}";
        let (name, params, body) = parse_function(text).expect("function block");
        assert_eq!(name, "add");
        assert_eq!(params, vec!["a".to_string(), "b".to_string()]);
        assert_eq!(body, "\n    val sum = a + b\n    return sum\n");
    }

    #[test]
    fn counts_local_uses_after_the_declaration() {
        let body = "\n    val count = 1\n    println(count)\n    count + count\n    counter\n";
        assert_eq!(local_uses(body, "count"), 3);
    }

    #[test]
    fn convert_adds_a_parameter_with_an_inferred_type() {
        let text =
            "fun greet(name: String) {\n    val times = 3\n    repeat(times) { println(name) }\n}";
        let converted = convert(text, "times").expect("conversion");
        assert_eq!(
            converted,
            "fun greet(name: String, times: Int) {\n    repeat(times) { println(name) }\n}"
        );
    }

    #[test]
    fn convert_infers_string_and_boolean() {
        let text = "fun f() {\n    val label = \"hi\"\n    use(label)\n}";
        assert_eq!(
            convert(text, "label").expect("string conversion"),
            "fun f(label: String) {\n    use(label)\n}"
        );
        let text = "fun g() {\n    val flag = true\n    use(flag)\n}";
        assert_eq!(
            convert(text, "flag").expect("boolean conversion"),
            "fun g(flag: Boolean) {\n    use(flag)\n}"
        );
    }

    #[test]
    fn convert_missing_local_is_none() {
        assert_eq!(convert("fun f() {\n    val x = 1\n}", "y"), None);
        assert_eq!(convert("fun f() {\n}", "x"), None);
    }

    #[test]
    fn convert_reassigned_local_is_none() {
        let text = "fun f() {\n    val x = 1\n    x = 2\n    println(x)\n}";
        assert_eq!(convert(text, "x"), None);
        let text = "fun f() {\n    val x = 1\n    x += 2\n}";
        assert_eq!(convert(text, "x"), None);
    }

    #[test]
    fn callers_are_found_across_two_files() {
        let first = (
            "src/a.kt".to_string(),
            "fun add(a: Int) {\n}\n\nfun main() {\n    add(1)\n}\n",
        );
        let second = (
            "src/b.kt".to_string(),
            "add()\n// add()\nval text = \"add()\"\n",
        );
        assert_eq!(
            callers(&[first, second], "add"),
            vec![("src/a.kt".to_string(), 5), ("src/b.kt".to_string(), 1)]
        );
    }

    #[test]
    fn update_callers_inserts_the_argument() {
        let file = ("src/a.kt".to_string(), "add()\nadd(1, 2)\n");
        assert_eq!(
            update_callers(&[file], "add", "value"),
            vec![(
                "src/a.kt".to_string(),
                "add(value)\nadd(1, 2, value)\n".to_string()
            )]
        );
    }

    #[test]
    fn summary_names_the_promotion() {
        assert_eq!(
            summary("count", 3),
            "count promoted to a parameter, 3 caller(s) updated"
        );
    }

    #[test]
    fn empty_input_is_handled() {
        assert_eq!(parse_function(""), None);
        assert_eq!(local_uses("", "x"), 0);
        assert_eq!(convert("", "x"), None);
        assert!(callers(&[], "f").is_empty());
        assert!(update_callers(&[], "f", "1").is_empty());
        assert_eq!(
            summary("x", 0),
            "x promoted to a parameter, 0 caller(s) updated"
        );
    }
}
