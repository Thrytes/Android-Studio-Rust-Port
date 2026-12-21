//! Convert instance method to static (parity catalog RS-465).
//!
//! Making the implicit receiver explicit means adding a `<Class> receiver`
//! parameter and qualifying every field the method touches with it. Like the
//! other refactorings in this port this is a heuristic scanner, not a parser:
//! it walks characters, respects strings and comments, and only rewrites the
//! spans it recognised, so unknown syntax is copied through unchanged.

/// Field names declared in `text`, in source order, without duplicates.
///
/// Java declarations end with `;` (`private int count;`); Kotlin properties
/// start with `var` or `val` (`var count = 0`, `val count: Int`). Declarations
/// inside a method body are local variables, not fields, so the enclosing
/// scopes are tracked line by line.
pub fn fields(text: &str) -> Vec<String> {
    let mut names = Vec::new();
    let mut scopes: Vec<Scope> = Vec::new();
    for line in text.lines() {
        let code = code_before_comment(line).trim();
        if !code.is_empty() && !inside_member_body(&scopes) {
            if let Some(name) = kotlin_property(code).or_else(|| java_field(code)) {
                if !names.contains(&name) {
                    names.push(name);
                }
            }
        }
        update_scopes(&mut scopes, code);
    }
    names
}

/// `(name, parameter list text, body text)` of the first method block.
///
/// The body is the text between the braces, without the braces themselves.
/// Body-less declarations (abstract methods, Kotlin expression bodies) are
/// skipped so the first real block wins.
pub fn parse_method(text: &str) -> Option<(String, String, String)> {
    let method = find_method(text)?;
    Some((method.name, method.params, method.body))
}

/// Field names touched by `body`, as `this.x` or as a whole-word `x`, sorted.
///
/// `other.x` belongs to another receiver and is not counted, and `x(...)` is
/// treated as a method call rather than a field read.
pub fn receiver_uses(body: &str, fields: &[String]) -> Vec<String> {
    let chars: Vec<char> = body.chars().collect();
    let mask = code_mask(&chars);
    let mut uses = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        if mask[i] && is_ident_start(chars[i]) {
            let start = i;
            let word = word_at(&chars, i);
            i += word.chars().count();
            if !fields.iter().any(|field| field == &word) {
                continue;
            }
            if let Some(dot) = prev_non_space_index(&chars, start).filter(|&index| chars[index] == '.')
            {
                if word_before(&chars, dot) != "this" {
                    continue;
                }
            }
            if next_non_space_char(&chars, i - 1) == Some('(') {
                continue;
            }
            uses.push(word);
        }
        i += 1;
    }
    uses.sort();
    uses.dedup();
    uses
}

/// Rewrite the first method of `text` so its receiver becomes a parameter.
///
/// The receiver parameter is named `receiver` and typed with the class name
/// from the file. Kotlin parameters are `name: Type` while Java's are
/// `Type name`, so the new parameter follows the method's own convention.
/// Returns `None` when the text has no class or no method block.
pub fn convert(text: &str) -> Option<String> {
    let chars: Vec<char> = text.chars().collect();
    let mask = code_mask(&chars);
    let class = class_name_of(&chars, &mask)?;
    let method = find_method(text)?;
    let shadowed = parameter_names(&method.params);
    // A parameter with the same name as a field hides it: `x` in the body is
    // the parameter, so qualifying it with the receiver would change meaning.
    let candidates: Vec<String> = fields(text)
        .into_iter()
        .filter(|field| !shadowed.contains(field))
        .collect();
    let receiver = "receiver";
    let rewritten = rewrite_body(&method.body, &candidates, receiver);
    let param = receiver_param(&class, method.kotlin);
    let insertion = if method.params.trim().is_empty() {
        param
    } else {
        format!("{param}, ")
    };
    let mut out: String = chars[..method.params_start].iter().collect();
    out.push_str(&insertion);
    out.extend(chars[method.params_start..method.body_start].iter());
    out.push_str(&rewritten);
    out.extend(chars[method.body_end..].iter());
    Some(out)
}

/// Qualify call sites of `method` in `text` with `receiver`.
///
/// `foo(a)` becomes `receiver.foo(a)`; already-qualified calls and the
/// declaration of `foo` itself are left alone.
pub fn update_calls(text: &str, method: &str, receiver: &str) -> String {
    let mut out = String::with_capacity(text.len() + 16);
    for line in text.split_inclusive('\n') {
        if is_declaration_line(line, method) {
            out.push_str(line);
        } else {
            out.push_str(&qualify_calls(line, method, receiver));
        }
    }
    out
}

/// `convert foo: 2 field(s) made explicit` for a [`convert`] result.
pub fn summary(before: &str, after: &str) -> String {
    let method = find_method(before);
    let name = method
        .as_ref()
        .map(|method| method.name.as_str())
        .unwrap_or("method");
    let count = method
        .as_ref()
        .map(|method| receiver_uses(&method.body, &fields(before)).len())
        .unwrap_or(0);
    // The count is a property of the original body, where the receiver was
    // still implicit; `after` is accepted so callers can log both sides.
    let _ = after;
    format!("convert {name}: {count} field(s) made explicit")
}

/// Whether `line` is already static, in Java or Kotlin spelling.
pub fn is_static(line: &str) -> bool {
    line.contains("static") || line.contains("@JvmStatic")
}

/// One method block found in the text.
struct Method {
    name: String,
    params: String,
    body: String,
    /// Whether the declaration used Kotlin's `fun`.
    kotlin: bool,
    /// Character index just past the opening `(`.
    params_start: usize,
    /// Character index just past the body's opening `{`.
    body_start: usize,
    /// Character index of the body's closing `}`.
    body_end: usize,
}

/// A brace scope, used to tell fields from local variables.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Scope {
    Class,
    Method,
    Other,
}

/// First method block in `text`, Kotlin `fun` or Java-style declaration.
fn find_method(text: &str) -> Option<Method> {
    let chars: Vec<char> = text.chars().collect();
    let mask = code_mask(&chars);
    let mut i = 0;
    while i < chars.len() {
        if mask[i] && is_ident_start(chars[i]) {
            let word = word_at(&chars, i);
            let start = i;
            i += word.chars().count();
            if word == "fun" {
                if let Some(method) = kotlin_method(&chars, &mask, start) {
                    return Some(method);
                }
                continue;
            }
            if is_control_word(&word) || is_modifier(&word) {
                continue;
            }
            let mut j = i;
            while j < chars.len() && chars[j].is_whitespace() {
                j += 1;
            }
            if j < chars.len()
                && mask[j]
                && chars[j] == '('
                && looks_like_java_declaration(&chars, start)
            {
                if let Some(method) = method_from_paren(&chars, &mask, start, j, false) {
                    return Some(method);
                }
            }
            continue;
        }
        i += 1;
    }
    None
}

/// Kotlin method after a `fun` keyword: `fun [Receiver.]name(params) { ... }`.
fn kotlin_method(chars: &[char], mask: &[bool], fun_at: usize) -> Option<Method> {
    let mut i = fun_at + "fun".chars().count();
    while i < chars.len() && chars[i].is_whitespace() {
        i += 1;
    }
    // `fun interface` modifies an interface; it is not a method.
    if i < chars.len() && mask[i] && word_at(chars, i) == "interface" {
        return None;
    }
    let mut angles = 0i32;
    while i < chars.len() {
        if !mask[i] {
            i += 1;
            continue;
        }
        match chars[i] {
            '<' => angles += 1,
            '>' => angles = (angles - 1).max(0),
            '(' if angles == 0 => {
                // Extension functions put the receiver before the name; the
                // identifier touching `(` is always the method name.
                let name_start = previous_identifier_start(chars, i)?;
                return method_from_paren(chars, mask, name_start, i, true);
            }
            '{' | '=' | ';' if angles == 0 => return None,
            _ => {}
        }
        i += 1;
    }
    None
}

/// Build a [`Method`] from a name and the `(` that opens its parameter list.
fn method_from_paren(
    chars: &[char],
    mask: &[bool],
    name_start: usize,
    open: usize,
    kotlin: bool,
) -> Option<Method> {
    let name = word_at(chars, name_start);
    let close = matching_delimiter(chars, mask, open, '(', ')')?;
    let mut i = close + 1;
    let mut angles = 0i32;
    while i < chars.len() {
        if !mask[i] {
            i += 1;
            continue;
        }
        match chars[i] {
            '<' => angles += 1,
            '>' => angles = (angles - 1).max(0),
            '{' if angles == 0 => {
                let body_end = matching_delimiter(chars, mask, i, '{', '}')?;
                return Some(Method {
                    name,
                    params: chars[open + 1..close].iter().collect(),
                    body: chars[i + 1..body_end].iter().collect(),
                    kotlin,
                    params_start: open + 1,
                    body_start: i + 1,
                    body_end,
                });
            }
            // Abstract declarations and Kotlin expression bodies have no block.
            ';' | '=' if angles == 0 => return None,
            _ => {}
        }
        i += 1;
    }
    None
}

/// Whether the identifier at `name_start` is a Java method name, not a call.
fn looks_like_java_declaration(chars: &[char], name_start: usize) -> bool {
    let Some(previous) = prev_non_space_index(chars, name_start) else {
        return false;
    };
    // An operator, dot or bracket before the name means this is a call.
    if matches!(
        chars[previous],
        '.' | '=' | '(' | ',' | '!' | '+' | '-' | '*' | '/' | '?' | ':' | '&' | '|'
    ) {
        return false;
    }
    let prefix: String = chars[..name_start].iter().collect();
    let last = last_identifier(prefix.trim_end());
    // A declaration needs a return type before the name; `public Foo(` is a
    // constructor and `return foo(` is a call.
    !last.is_empty() && !is_control_word(&last) && !is_modifier(&last)
}

/// Class name after the first `class` keyword, ignoring `Foo::class`.
fn class_name_of(chars: &[char], mask: &[bool]) -> Option<String> {
    let mut i = 0;
    while i < chars.len() {
        if mask[i] && is_ident_start(chars[i]) {
            let word = word_at(chars, i);
            let start = i;
            i += word.chars().count();
            if word == "class" && prev_non_space_char(chars, start) != Some(':') {
                let mut j = i;
                while j < chars.len() && chars[j].is_whitespace() {
                    j += 1;
                }
                if j < chars.len() && mask[j] && is_ident_start(chars[j]) {
                    return Some(word_at(chars, j));
                }
            }
            continue;
        }
        i += 1;
    }
    None
}

/// `receiver` parameter in the method's own parameter syntax.
fn receiver_param(class: &str, kotlin: bool) -> String {
    if kotlin {
        format!("receiver: {class}")
    } else {
        format!("{class} receiver")
    }
}

/// Names of the parameters in `params`, used to detect field shadowing.
fn parameter_names(params: &str) -> Vec<String> {
    split_parameters(params)
        .into_iter()
        .filter_map(|param| {
            let param = param.trim();
            if param.is_empty() {
                return None;
            }
            // Drop a default value and the Kotlin type annotation; what is left
            // ends with the name in both `x: Int` and `int x`.
            let before_default = param.split('=').next().unwrap_or(param);
            let name_part = before_default.split(':').next().unwrap_or(before_default);
            let name = last_identifier(name_part);
            if name.is_empty() {
                None
            } else {
                Some(name)
            }
        })
        .collect()
}

/// Split a parameter list on top-level commas only.
fn split_parameters(params: &str) -> Vec<&str> {
    let mut parts = Vec::new();
    let mut depth = 0i32;
    let mut start = 0;
    for (index, ch) in params.char_indices() {
        match ch {
            '<' | '(' | '[' | '{' => depth += 1,
            '>' | ')' | ']' | '}' => depth = (depth - 1).max(0),
            ',' if depth == 0 => {
                parts.push(&params[start..index]);
                start = index + 1;
            }
            _ => {}
        }
    }
    parts.push(&params[start..]);
    parts
}

/// Qualify implicit field reads with `receiver` and `this.` with `receiver.`.
fn rewrite_body(body: &str, fields: &[String], receiver: &str) -> String {
    let chars: Vec<char> = body.chars().collect();
    let mask = code_mask(&chars);
    let mut out = String::with_capacity(body.len() + fields.len() * 8);
    let mut i = 0;
    while i < chars.len() {
        if !mask[i] {
            out.push(chars[i]);
            i += 1;
            continue;
        }
        if !is_ident_start(chars[i]) {
            out.push(chars[i]);
            i += 1;
            continue;
        }
        let start = i;
        while i < chars.len() && is_ident_part(chars[i]) {
            i += 1;
        }
        let word: String = chars[start..i].iter().collect();
        if word == "this" && next_non_space_char(&chars, i - 1) == Some('.') {
            // Consume `this . member` as one unit so the member is not then
            // mistaken for an implicit field use.
            let mut j = i;
            while j < chars.len() && chars[j].is_whitespace() {
                j += 1;
            }
            if j < chars.len() && chars[j] == '.' {
                j += 1;
                while j < chars.len() && chars[j].is_whitespace() {
                    j += 1;
                }
                let member_start = j;
                while j < chars.len() && is_ident_part(chars[j]) {
                    j += 1;
                }
                if j > member_start {
                    out.push_str(receiver);
                    out.push('.');
                    out.extend(chars[member_start..j].iter());
                    i = j;
                    continue;
                }
            }
            out.push_str(&word);
            continue;
        }
        let previous = prev_non_space_index(&chars, start).map(|index| chars[index]);
        if fields.iter().any(|field| field == &word)
            && previous != Some('.')
            && next_non_space_char(&chars, i - 1) != Some('(')
        {
            out.push_str(receiver);
            out.push('.');
        }
        out.push_str(&word);
    }
    out
}

/// Whether `line` declares `method` rather than calling it.
fn is_declaration_line(line: &str, method: &str) -> bool {
    let chars: Vec<char> = line.chars().collect();
    let mask = code_mask(&chars);
    let mut i = 0;
    while i < chars.len() {
        if mask[i] && is_ident_start(chars[i]) {
            let start = i;
            let word = word_at(&chars, i);
            i += word.chars().count();
            if word != method || next_non_space_char(&chars, i - 1) != Some('(') {
                continue;
            }
            let prefix: String = chars[..start].iter().collect();
            let prefix = prefix.trim_end();
            if has_word(prefix, "fun") {
                return true;
            }
            let last_token = prefix.split_whitespace().last().unwrap_or("");
            if last_token.is_empty()
                || matches!(
                    last_token,
                    "return" | "new" | "throw" | "else" | "case" | "await" | "yield"
                )
                || matches!(
                    last_token.chars().last(),
                    Some(
                        '=' | '('
                            | ','
                            | '.'
                            | '!'
                            | '+'
                            | '-'
                            | '*'
                            | '/'
                            | '&'
                            | '|'
                            | '?'
                            | ':'
                    )
                )
            {
                continue;
            }
            // Modifiers alone mean a constructor; a declaration also has a type.
            let words: Vec<&str> = prefix
                .split(|ch: char| !is_ident_part(ch))
                .filter(|word| !word.is_empty())
                .collect();
            if words.iter().any(|word| !is_modifier(word)) {
                return true;
            }
            continue;
        }
        i += 1;
    }
    false
}

/// Prefix call-shaped occurrences of `method` on one line with `receiver.`.
fn qualify_calls(line: &str, method: &str, receiver: &str) -> String {
    let chars: Vec<char> = line.chars().collect();
    let mask = code_mask(&chars);
    let mut out = String::with_capacity(line.len() + 8);
    let mut i = 0;
    while i < chars.len() {
        if mask[i] && is_ident_start(chars[i]) {
            let start = i;
            let word = word_at(&chars, i);
            i += word.chars().count();
            if word == method && next_non_space_char(&chars, i - 1) == Some('(') {
                let previous_index = prev_non_space_index(&chars, start);
                let previous = previous_index.map(|index| chars[index]);
                let previous_word = previous_index
                    .map(|index| word_ending_at(&chars, index))
                    .unwrap_or_default();
                if previous != Some('.') && previous_word != "new" {
                    out.push_str(receiver);
                    out.push('.');
                }
            }
            out.push_str(&word);
            continue;
        }
        out.push(chars[i]);
        i += 1;
    }
    out
}

/// Classify the brace opened after `head` so field declarations can be told
/// apart from locals inside a function body.
fn update_scopes(scopes: &mut Vec<Scope>, line: &str) {
    let chars: Vec<char> = line.chars().collect();
    let mask = code_mask(&chars);
    let mut segment = 0;
    for i in 0..chars.len() {
        if !mask[i] {
            continue;
        }
        match chars[i] {
            '{' => {
                let head: String = chars[segment..i].iter().collect();
                scopes.push(classify_scope(&head));
                segment = i + 1;
            }
            '}' => {
                scopes.pop();
                segment = i + 1;
            }
            ';' => segment = i + 1,
            _ => {}
        }
    }
}

/// What a block belongs to, judged from the text before its opening brace.
fn classify_scope(head: &str) -> Scope {
    if has_word(head, "class")
        || has_word(head, "interface")
        || has_word(head, "object")
        || has_word(head, "enum")
        || has_word(head, "record")
    {
        Scope::Class
    } else if has_word(head, "fun") || (head.contains('(') && head.contains(')')) {
        Scope::Method
    } else {
        Scope::Other
    }
}

/// Whether the current scope is a method (or an inner block of one).
fn inside_member_body(scopes: &[Scope]) -> bool {
    matches!(scopes.last(), Some(Scope::Method) | Some(Scope::Other))
}

/// Kotlin property name from a declaration line: `var count = 0`.
fn kotlin_property(code: &str) -> Option<String> {
    if code.contains("fun ") || code.contains("for (") {
        return None;
    }
    let tokens: Vec<&str> = code.split_whitespace().collect();
    for (index, token) in tokens.iter().enumerate() {
        if *token != "var" && *token != "val" {
            continue;
        }
        if let Some(next) = tokens.get(index + 1) {
            let name = leading_identifier(next);
            if !name.is_empty() {
                return Some(name);
            }
        }
    }
    None
}

/// Java field name from a declaration line: `private int count;`.
fn java_field(code: &str) -> Option<String> {
    if !code.ends_with(';') {
        return None;
    }
    let statement = code[..code.len() - 1].trim();
    let before_initializer = statement.split('=').next().unwrap_or(statement).trim();
    // A parameter list before the initializer means this is a method.
    if before_initializer.contains('(') || before_initializer.contains(')') {
        return None;
    }
    let tokens: Vec<&str> = before_initializer.split_whitespace().collect();
    if tokens.len() < 2 {
        return None;
    }
    if matches!(
        tokens[0],
        "return" | "import" | "package" | "throw" | "break" | "continue" | "case" | "assert"
    ) {
        return None;
    }
    let token = tokens[tokens.len() - 1].trim_end_matches("[]");
    let name = leading_identifier(token);
    // `count++` and `count = 1` are statements, not declarations.
    if name.is_empty() || name != token {
        return None;
    }
    Some(name)
}

/// Line prefix before a `//` or `/*` comment.
fn code_before_comment(line: &str) -> &str {
    let bytes = line.as_bytes();
    let mut i = 0;
    while i + 1 < bytes.len() {
        if bytes[i] == b'/' && (bytes[i + 1] == b'/' || bytes[i + 1] == b'*') {
            return &line[..i];
        }
        i += 1;
    }
    line
}

/// Which characters are code, not string or comment content.
fn code_mask(chars: &[char]) -> Vec<bool> {
    let mut mask = vec![true; chars.len()];
    let mut i = 0;
    while i < chars.len() {
        match chars[i] {
            '/' if chars.get(i + 1) == Some(&'/') => {
                while i < chars.len() && chars[i] != '\n' {
                    mask[i] = false;
                    i += 1;
                }
            }
            '/' if chars.get(i + 1) == Some(&'*') => {
                // Kotlin block comments nest.
                let mut depth = 0usize;
                while i < chars.len() {
                    if chars[i] == '/' && chars.get(i + 1) == Some(&'*') {
                        depth += 1;
                        mask[i] = false;
                        mask[i + 1] = false;
                        i += 2;
                    } else if chars[i] == '*' && chars.get(i + 1) == Some(&'/') {
                        depth -= 1;
                        mask[i] = false;
                        mask[i + 1] = false;
                        i += 2;
                        if depth == 0 {
                            break;
                        }
                    } else {
                        mask[i] = false;
                        i += 1;
                    }
                }
            }
            '"' if chars.get(i + 1) == Some(&'"') && chars.get(i + 2) == Some(&'"') => {
                mask[i] = false;
                mask[i + 1] = false;
                mask[i + 2] = false;
                i += 3;
                while i < chars.len() {
                    if chars[i] == '"'
                        && chars.get(i + 1) == Some(&'"')
                        && chars.get(i + 2) == Some(&'"')
                    {
                        mask[i] = false;
                        mask[i + 1] = false;
                        mask[i + 2] = false;
                        i += 3;
                        break;
                    }
                    mask[i] = false;
                    i += 1;
                }
            }
            '"' => {
                mask[i] = false;
                i += 1;
                while i < chars.len() {
                    let ch = chars[i];
                    mask[i] = false;
                    i += 1;
                    if ch == '\\' && i < chars.len() {
                        mask[i] = false;
                        i += 1;
                    } else if ch == '"' {
                        break;
                    }
                }
            }
            '\'' => {
                mask[i] = false;
                i += 1;
                while i < chars.len() {
                    let ch = chars[i];
                    mask[i] = false;
                    i += 1;
                    if ch == '\\' && i < chars.len() {
                        mask[i] = false;
                        i += 1;
                    } else if ch == '\'' {
                        break;
                    }
                }
            }
            _ => i += 1,
        }
    }
    mask
}

/// Matching delimiter for `open`, ignoring strings and comments.
fn matching_delimiter(
    chars: &[char],
    mask: &[bool],
    open: usize,
    opener: char,
    closer: char,
) -> Option<usize> {
    let mut depth = 0usize;
    for i in open..chars.len() {
        if !mask[i] {
            continue;
        }
        if chars[i] == opener {
            depth += 1;
        } else if chars[i] == closer {
            depth -= 1;
            if depth == 0 {
                return Some(i);
            }
        }
    }
    None
}

fn prev_non_space_index(chars: &[char], offset: usize) -> Option<usize> {
    let mut i = offset.min(chars.len());
    while i > 0 {
        i -= 1;
        if !chars[i].is_whitespace() {
            return Some(i);
        }
    }
    None
}

fn prev_non_space_char(chars: &[char], offset: usize) -> Option<char> {
    prev_non_space_index(chars, offset).map(|index| chars[index])
}

fn next_non_space_char(chars: &[char], offset: usize) -> Option<char> {
    let mut i = offset + 1;
    while i < chars.len() {
        if !chars[i].is_whitespace() {
            return Some(chars[i]);
        }
        i += 1;
    }
    None
}

/// Identifier immediately before `offset`, as a string.
fn word_before(chars: &[char], offset: usize) -> String {
    let mut end = offset.min(chars.len());
    while end > 0 && chars[end - 1].is_whitespace() {
        end -= 1;
    }
    let mut start = end;
    while start > 0 && is_ident_part(chars[start - 1]) {
        start -= 1;
    }
    chars[start..end].iter().collect()
}

/// Identifier that ends at `end`, as a string.
fn word_ending_at(chars: &[char], end: usize) -> String {
    if end >= chars.len() || !is_ident_part(chars[end]) {
        return String::new();
    }
    let mut start = end + 1;
    while start > 0 && is_ident_part(chars[start - 1]) {
        start -= 1;
    }
    chars[start..=end].iter().collect()
}

/// Start of the identifier that ends just before `offset`.
fn previous_identifier_start(chars: &[char], offset: usize) -> Option<usize> {
    let mut end = offset.min(chars.len());
    while end > 0 && chars[end - 1].is_whitespace() {
        end -= 1;
    }
    let mut start = end;
    while start > 0 && is_ident_part(chars[start - 1]) {
        start -= 1;
    }
    if start < end {
        Some(start)
    } else {
        None
    }
}

fn is_ident_start(ch: char) -> bool {
    ch.is_alphabetic() || ch == '_'
}

fn is_ident_part(ch: char) -> bool {
    ch.is_alphanumeric() || ch == '_'
}

fn word_at(chars: &[char], start: usize) -> String {
    let mut end = start;
    while end < chars.len() && is_ident_part(chars[end]) {
        end += 1;
    }
    chars[start..end].iter().collect()
}

fn leading_identifier(text: &str) -> String {
    text.chars().take_while(|&ch| is_ident_part(ch)).collect()
}

fn has_word(text: &str, word: &str) -> bool {
    text.split(|ch: char| !is_ident_part(ch))
        .any(|part| part == word)
}

fn last_identifier(text: &str) -> String {
    text.split(|ch: char| !is_ident_part(ch))
        .filter(|part| !part.is_empty())
        .next_back()
        .unwrap_or("")
        .to_string()
}

fn is_modifier(word: &str) -> bool {
    matches!(
        word,
        "public"
            | "private"
            | "protected"
            | "static"
            | "final"
            | "abstract"
            | "synchronized"
            | "native"
            | "default"
            | "strictfp"
            | "transient"
            | "volatile"
            | "sealed"
            | "override"
            | "open"
            | "internal"
            | "suspend"
            | "inline"
            | "operator"
            | "infix"
            | "tailrec"
            | "external"
            | "expect"
            | "actual"
            | "lateinit"
            | "const"
    )
}

fn is_control_word(word: &str) -> bool {
    matches!(
        word,
        "if" | "for"
            | "while"
            | "switch"
            | "catch"
            | "return"
            | "new"
            | "throw"
            | "else"
            | "case"
            | "do"
            | "try"
            | "super"
            | "this"
            | "assert"
            | "synchronized"
            | "class"
            | "interface"
            | "object"
            | "enum"
            | "record"
            | "fun"
            | "constructor"
            | "when"
            | "await"
            | "yield"
            | "delete"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fields_reads_kotlin_properties() {
        let text = "class Counter {\n    var count = 0\n    val title: String = \"t\"\n    fun bump() {\n        val local = 1\n    }\n}";
        assert_eq!(fields(text), ["count", "title"]);
    }

    #[test]
    fn fields_reads_java_fields() {
        let text = "public class Counter {\n    private int count;\n    private String name = \"n\";\n    public void bump() {\n        int local = 1;\n    }\n}";
        assert_eq!(fields(text), ["count", "name"]);
    }

    #[test]
    fn parse_method_reads_the_first_block() {
        let text =
            "class Counter {\n    fun bump(step: Int) { count += step }\n    fun other() {}\n}";
        assert_eq!(
            parse_method(text),
            Some((
                "bump".to_string(),
                "step: Int".to_string(),
                " count += step ".to_string()
            ))
        );
    }

    #[test]
    fn parse_method_skips_body_less_declarations() {
        let text = "class Counter {\n    fun first(): Int = 1\n    fun second() { work() }\n}";
        assert_eq!(
            parse_method(text).map(|method| method.0),
            Some("second".to_string())
        );
    }

    #[test]
    fn receiver_uses_sees_this_and_implicit_fields() {
        let fields = vec!["count".to_string(), "name".to_string()];
        assert_eq!(
            receiver_uses("this.count += 1; count = name.length", &fields),
            ["count", "name"]
        );
        assert_eq!(receiver_uses("other.count = 1", &fields), Vec::<String>::new());
        assert_eq!(receiver_uses("count()", &fields), Vec::<String>::new());
    }

    #[test]
    fn convert_adds_receiver_parameter_and_rewrites_body() {
        let text = "class Counter {\n    var count = 0\n    fun bump(step: Int): Int {\n        count += step\n        return this.count\n    }\n}";
        let converted = convert(text).expect("class and method");
        assert!(converted.contains("fun bump(receiver: Counter, step: Int): Int"));
        assert!(converted.contains("receiver.count += step"));
        assert!(converted.contains("return receiver.count"));
        assert!(!converted.contains("this.count"));
    }

    #[test]
    fn convert_uses_java_receiver_syntax() {
        let text = "public class Counter {\n    private int count;\n    public int bump(int step) {\n        return this.count + step;\n    }\n}";
        let converted = convert(text).expect("class and method");
        assert!(converted.contains("public int bump(Counter receiver, int step)"));
        assert!(converted.contains("return receiver.count + step;"));
    }

    #[test]
    fn convert_without_a_class_is_none() {
        assert_eq!(convert("fun bump() { count += 1 }"), None);
    }

    #[test]
    fn convert_without_a_method_is_none() {
        assert_eq!(convert("class Counter {\n    var count = 0\n}"), None);
    }

    #[test]
    fn update_calls_qualifies_call_sites_only() {
        let text = "class Counter {\n    fun bump() {}\n}\nfun main() {\n    bump()\n    counter.bump()\n}";
        let updated = update_calls(text, "bump", "Counter");
        assert!(updated.contains("Counter.bump()"));
        assert!(updated.contains("counter.bump()"));
        assert_eq!(updated.matches("Counter.bump").count(), 1);
    }

    #[test]
    fn update_calls_skips_the_declaration_line() {
        let text = "fun bump(step: Int) {\n    bump(step)\n}";
        let updated = update_calls(text, "bump", "Counter");
        assert!(updated.contains("fun bump(step: Int)"));
        assert!(updated.contains("Counter.bump(step)"));
        assert_eq!(updated.matches("Counter.bump").count(), 1);

        let java = "public void bump(int step) {\n    bump(step);\n}";
        let updated = update_calls(java, "bump", "Counter");
        assert!(updated.contains("public void bump(int step)"));
        assert!(updated.contains("Counter.bump(step);"));
    }

    #[test]
    fn summary_counts_fields_made_explicit() {
        let before = "class Counter {\n    private int count;\n    private int total;\n    public void bump() {\n        count += 1;\n        this.total = count;\n    }\n}";
        let after = convert(before).expect("class and method");
        assert_eq!(
            summary(before, &after),
            "convert bump: 2 field(s) made explicit"
        );
    }

    #[test]
    fn is_static_detects_java_and_kotlin_markers() {
        assert!(is_static("public static int bump()"));
        assert!(is_static("@JvmStatic fun bump()"));
        assert!(!is_static("public int bump()"));
    }
}
