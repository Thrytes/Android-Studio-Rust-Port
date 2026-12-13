//! Extract method refactoring (parity catalog RS-066).
//!
//! Turns a selected block inside a function body into a new private method and
//! replaces the selection with a call to it. This is a heuristic, not a parser:
//! it scans characters, respects braces and parentheses outside strings and
//! comments, and treats an identifier as an input when its first appearance
//! before the selection is a `val`/`var` declaration or a parameter.
//!
//! Offsets are character offsets, matching the editor's selection model, so
//! every slice goes through `Vec<char>`: a multi-byte character before the
//! selection must not shift the answer or split a character.

/// One extracted method and the call that replaces the selection.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Extraction {
    /// `private fun name(inputs...): ReturnType`.
    pub header: String,
    /// Replacement text: `name(args)` or `val result = name(args)`.
    pub call: String,
    /// Full method text, indented for insertion after the enclosing function.
    pub method: String,
    /// Names captured from outside the selection, in first-use order.
    pub inputs: Vec<String>,
    /// Trailing expression whose value is returned, when the last statement is
    /// an expression statement rather than an assignment or a control block.
    pub returns: Option<String>,
}

/// Leading spaces and tabs of `line`.
pub fn indent_of(line: &str) -> String {
    line.chars()
        .take_while(|ch| *ch == ' ' || *ch == '\t')
        .collect()
}

/// Plan and build an extraction, or `None` when the selection is unusable.
pub fn extract(text: &str, start: usize, end: usize, name: &str) -> Option<Extraction> {
    plan(text, start, end, name).map(|plan| plan.extraction)
}

/// Rewrite `text`: replace the selection with the call and append the method.
///
/// The method is inserted after the enclosing function's closing brace; when
/// no enclosing function is found the method goes at the end of the document.
pub fn apply(text: &str, start: usize, end: usize, name: &str) -> Option<String> {
    let Plan {
        chars,
        start,
        end,
        body,
        extraction,
    } = plan(text, start, end, name)?;

    // The call replaces `[start, end)`; everything after it shifts by `delta`.
    let delta = extraction.call.chars().count() as isize - (end - start) as isize;
    let insert_at = (line_end(&chars, body.close) as isize + delta) as usize;

    let mut replaced: Vec<char> = Vec::with_capacity(chars.len());
    replaced.extend_from_slice(&chars[..start]);
    replaced.extend(extraction.call.chars());
    replaced.extend_from_slice(&chars[end..]);

    let mut out: String = replaced[..insert_at].iter().collect();
    // Keep the generated method on its own paragraph, whatever followed the
    // closing brace (nothing, a newline, or the next declaration).
    if !out.ends_with('\n') {
        out.push('\n');
    }
    if !out.ends_with("\n\n") {
        out.push('\n');
    }
    out.push_str(&extraction.method);
    out.push('\n');
    out.extend(replaced[insert_at..].iter());
    Some(out)
}

/// Identifiers read by the selection that are declared outside it.
///
/// `declared` is the visible symbol table at the selection: name and type.
/// The result keeps first-use order and pairs each capture with its declared
/// type. Member access captures the receiver (`person.name` -> `person`),
/// named arguments are not reads (`f(x = 1)`), and names the selection itself
/// declares stay local to the generated method.
pub fn captured_inputs(selection: &str, declared: &[(String, String)]) -> Vec<(String, String)> {
    let chars: Vec<char> = selection.chars().collect();
    let mask = code_mask(&chars);
    let mut captured: Vec<(String, String)> = Vec::new();
    for (offset, ident) in identifiers(&chars, &mask, 0, chars.len()) {
        if is_keyword(&ident) || captured.iter().any(|(name, _)| name == &ident) {
            continue;
        }
        match previous_non_space(&chars, offset) {
            // Member access and labels name something else, not a capture.
            Some('.') | Some('@') => continue,
            Some('(') | Some(',') if is_named_argument(&chars, offset + ident.chars().count()) => {
                continue;
            }
            _ => {}
        }
        if declared_inside_selection(&chars, &mask, 0, chars.len(), &ident) {
            continue;
        }
        if let Some((_, ty)) = declared.iter().find(|(name, _)| name == &ident) {
            captured.push((ident, ty.clone()));
        }
    }
    captured
}

/// Values the selection hands back, in source order.
///
/// Every `return expr` / `return@label expr` is collected, plus the trailing
/// expression when the selection ends in one. The generated method returns
/// these; an empty result means the selection yields `Unit`.
pub fn returned_values(selection: &str) -> Vec<String> {
    let chars: Vec<char> = selection.chars().collect();
    let mask = code_mask(&chars);
    let mut values = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        if !mask[i] || !is_ident_start(chars[i]) {
            i += 1;
            continue;
        }
        let begin = i;
        while i < chars.len() && mask[i] && is_ident_part(chars[i]) {
            i += 1;
        }
        if !chars[begin..i].iter().copied().eq("return".chars()) {
            continue;
        }
        let mut j = i;
        while j < chars.len() && chars[j].is_whitespace() {
            j += 1;
        }
        // `return@label` returns from the label; the value follows it.
        if chars.get(j) == Some(&'@') {
            j += 1;
            while j < chars.len() && is_ident_part(chars[j]) {
                j += 1;
            }
            while j < chars.len() && chars[j].is_whitespace() {
                j += 1;
            }
        }
        let mut end = j;
        while end < chars.len() && chars[end] != '\n' {
            end += 1;
        }
        let line: String = chars[j..end].iter().collect();
        let expr = strip_line_comment(&line);
        let expr = expr.trim().trim_end_matches(';').trim();
        if !expr.is_empty() {
            values.push(expr.to_string());
        }
        i = end;
    }
    if let Some(expr) = trailing_expression(selection) {
        let expr = strip_line_comment(&expr);
        let expr = expr.trim();
        if !expr.is_empty() {
            values.push(expr.to_string());
        }
    }
    values
}

/// Whether the selection leaves the method early.
///
/// True for `return`, `break` or `continue` in code (not in strings or
/// comments). Such a selection cannot be expressed as one returned value: the
/// method would need an early-exit-aware return type, so the caller must keep
/// the control flow (`apply_checked` refuses it).
pub fn early_exits(selection: &str) -> bool {
    let chars: Vec<char> = selection.chars().collect();
    let mask = code_mask(&chars);
    identifiers(&chars, &mask, 0, chars.len())
        .iter()
        .any(|(_, ident)| matches!(ident.as_str(), "return" | "break" | "continue"))
}

/// Whether the pieces form a syntactically plausible method.
///
/// Requires a non-blank body and balanced, correctly nested `()`, `{}` and
/// `[]` in `header` + `body`, ignoring strings and comments. This is a shape
/// check, not a parser: it cannot prove the Kotlin type-checks.
pub fn compilable(header: &str, body: &str) -> bool {
    if body.trim().is_empty() {
        return false;
    }
    let text = format!("{header}\n{body}");
    let chars: Vec<char> = text.chars().collect();
    let mask = code_mask(&chars);
    let mut stack: Vec<char> = Vec::new();
    for (i, &ch) in chars.iter().enumerate() {
        if !mask[i] {
            continue;
        }
        match ch {
            '(' | '{' | '[' => stack.push(ch),
            ')' | '}' | ']' => {
                let opener = match ch {
                    ')' => '(',
                    '}' => '{',
                    _ => '[',
                };
                if stack.pop() != Some(opener) {
                    return false;
                }
            }
            _ => {}
        }
    }
    stack.is_empty()
}

/// Rewrite like [`apply`], but refuse selections the generated method cannot
/// faithfully return from.
///
/// Fails when the selection is empty or contains an early exit
/// (`return`/`break`/`continue`): the caller must keep that control flow.
/// Also fails when the selection is not a block inside a function body.
pub fn apply_checked(text: &str, start: usize, end: usize, name: &str) -> Result<String, String> {
    let chars: Vec<char> = text.chars().collect();
    let start = start.min(chars.len());
    let end = end.min(chars.len());
    if start >= end {
        return Err("empty selection".to_string());
    }
    let selection: String = chars[start..end].iter().collect();
    if early_exits(&selection) {
        return Err(
            "selection contains return/break/continue; the caller must keep the control flow"
                .to_string(),
        );
    }
    apply(text, start, end, name)
        .ok_or_else(|| "selection is not a block inside a function body".to_string())
}

/// Everything the two public entry points need, computed once.
struct Plan {
    chars: Vec<char>,
    start: usize,
    end: usize,
    body: FunctionBody,
    extraction: Extraction,
}

/// Character span of one function declaration and its body.
struct FunctionBody {
    /// Offset of the `fun` keyword.
    fun_offset: usize,
    /// Offset of the body's opening brace.
    open: usize,
    /// Offset of the matching closing brace.
    close: usize,
    /// Offset of the parameter list's parentheses.
    params_open: usize,
    params_close: usize,
}

/// Clamp, locate, analyse and format one extraction.
fn plan(text: &str, start: usize, end: usize, name: &str) -> Option<Plan> {
    let chars: Vec<char> = text.chars().collect();
    let start = start.min(chars.len());
    let end = end.min(chars.len());
    if start >= end {
        return None;
    }

    let mask = code_mask(&chars);
    let body = enclosing_function(&chars, &mask, start)?;
    if start <= body.open || start >= body.close {
        return None;
    }

    // A stale selection can overshoot the closing brace; clamp it so the
    // extracted block stays inside the function it was taken from.
    let end = end.min(body.close);
    if end <= start {
        return None;
    }
    let selection: String = chars[start..end].iter().collect();

    let params = parameter_names(&chars, &mask, body.params_open, body.params_close);
    let mut inputs: Vec<String> = Vec::new();
    for (offset, ident) in identifiers(&chars, &mask, start, end) {
        if is_keyword(&ident) || inputs.iter().any(|input| input == &ident) {
            continue;
        }
        // Member access never captures the member name (`person.name`).
        if previous_non_space(&chars, offset) == Some('.') {
            continue;
        }
        // A name declared inside the block belongs to the new method.
        if declared_inside_selection(&chars, &mask, start, end, &ident) {
            continue;
        }
        if params.iter().any(|param| param == &ident) || declared_before(&chars, &mask, start, &ident) {
            inputs.push(ident);
        }
    }

    let returns = trailing_expression(&selection);
    // The expression's type is unknowable without a type checker, so the
    // header stays honest: `Any` when a value comes back, `Unit` otherwise.
    let return_type = if returns.is_some() { "Any" } else { "Unit" };
    let header = format!("private fun {name}({}): {return_type}", input_params(&inputs));
    let call_base = format!("{name}({})", inputs.join(", "));
    let call = if returns.is_some() {
        format!("val result = {call_base}")
    } else {
        call_base
    };
    let method = build_method(&chars, &body, &selection, &header, &returns);

    Some(Plan {
        chars,
        start,
        end,
        body,
        extraction: Extraction {
            header,
            call,
            method,
            inputs,
            returns,
        },
    })
}

/// `a: Any, b: Any` for the generated parameter list.
fn input_params(inputs: &[String]) -> String {
    inputs
        .iter()
        .map(|input| format!("{input}: Any"))
        .collect::<Vec<_>>()
        .join(", ")
}

/// Render the method, re-indenting the selection one level inside it.
fn build_method(
    chars: &[char],
    body: &FunctionBody,
    selection: &str,
    header: &str,
    returns: &Option<String>,
) -> String {
    let method_indent = indent_at(chars, body.fun_offset);
    let unit = indent_unit(chars, body);
    let body_indent = format!("{method_indent}{unit}");

    let raw_lines: Vec<&str> = selection.lines().collect();
    let first = raw_lines.iter().position(|line| !line.trim().is_empty());
    let last = raw_lines.iter().rposition(|line| !line.trim().is_empty());
    let mut body_lines: Vec<String> = Vec::new();
    if let (Some(first), Some(last)) = (first, last) {
        // Dedent by the shared minimum, then re-indent into the method: the
        // block's internal structure survives even when it starts nested.
        let min_indent = raw_lines[first..=last]
            .iter()
            .filter(|line| !line.trim().is_empty())
            .map(|line| indent_of(line).len())
            .min()
            .unwrap_or(0);
        for &line in &raw_lines[first..=last] {
            if line.trim().is_empty() {
                body_lines.push(String::new());
            } else {
                body_lines.push(format!("{body_indent}{}", &line[min_indent..]));
            }
        }
    }

    if let Some(expr) = returns {
        if let Some(index) = body_lines.iter().rposition(|line| !line.trim().is_empty()) {
            let indent = indent_of(&body_lines[index]);
            body_lines[index] = format!("{indent}return {expr}");
        }
    }

    let mut method = String::new();
    method.push_str(&method_indent);
    method.push_str(header);
    method.push_str(" {\n");
    for line in &body_lines {
        method.push_str(line);
        method.push('\n');
    }
    method.push_str(&method_indent);
    method.push('}');
    method
}

/// One level of indentation, measured from the function's first body line.
fn indent_unit(chars: &[char], body: &FunctionBody) -> String {
    let fun_indent = indent_at(chars, body.fun_offset);
    let mut offset = line_end(chars, body.open);
    while offset < body.close {
        let end = line_end(chars, offset).min(body.close);
        let line: String = chars[offset..end].iter().collect();
        if !line.trim().is_empty() {
            let indent = indent_of(&line);
            if indent.len() > fun_indent.len() && indent.starts_with(&fun_indent) {
                return indent[fun_indent.len()..].to_string();
            }
            break;
        }
        offset = end;
    }
    "    ".to_string()
}

/// Innermost brace block around `at` that belongs to a `fun` declaration.
fn enclosing_function(chars: &[char], mask: &[bool], at: usize) -> Option<FunctionBody> {
    let mut stack: Vec<usize> = Vec::new();
    for i in 0..at.min(chars.len()) {
        if !mask[i] {
            continue;
        }
        match chars[i] {
            '{' => stack.push(i),
            '}' => {
                stack.pop();
            }
            _ => {}
        }
    }

    // Walk outwards: a selection inside `if`/lambda braces still belongs to
    // the surrounding function.
    for depth in (0..stack.len()).rev() {
        let open = stack[depth];
        let lower = if depth == 0 { 0 } else { stack[depth - 1] + 1 };
        let Some(fun_offset) = last_keyword(chars, mask, lower, open, "fun") else {
            continue;
        };
        let Some(close) = matching_brace(chars, mask, open) else {
            continue;
        };
        let Some((params_open, params_close)) = parameter_list(chars, mask, fun_offset, open) else {
            continue;
        };
        // The `fun` must own this brace: only a return type may sit between
        // the parameter list and the body.
        let mut brace = params_close + 1;
        while brace < open && !(mask[brace] && chars[brace] == '{') {
            brace += 1;
        }
        if brace != open {
            continue;
        }
        return Some(FunctionBody {
            fun_offset,
            open,
            close,
            params_open,
            params_close,
        });
    }
    None
}

/// First parameter list between `fun_offset` and the body brace.
///
/// A `(` is the parameter list when its `)` is followed by `{`, `:`, `=` or
/// the body brace itself; that rejects annotation arguments such as
/// `@Throws(Exception::class)`.
fn parameter_list(
    chars: &[char],
    mask: &[bool],
    fun_offset: usize,
    open: usize,
) -> Option<(usize, usize)> {
    for i in fun_offset..open {
        if !mask[i] || chars[i] != '(' {
            continue;
        }
        let Some(close) = matching_paren(chars, mask, i) else {
            continue;
        };
        if close >= open {
            continue;
        }
        let mut after = close + 1;
        while after < open && (chars[after].is_whitespace() || !mask[after]) {
            after += 1;
        }
        if after == open || matches!(chars[after], '{' | ':' | '=') {
            return Some((i, close));
        }
    }
    None
}

/// Names declared in a parameter list: `x` in `x: Int` or `vararg xs: T`.
fn parameter_names(chars: &[char], mask: &[bool], open: usize, close: usize) -> Vec<String> {
    let mut names = Vec::new();
    let mut depth = 0i32;
    let mut start = open + 1;
    for i in open + 1..close {
        if !mask[i] {
            continue;
        }
        match chars[i] {
            '(' | '[' | '{' | '<' => depth += 1,
            ')' | ']' | '}' | '>' => depth = (depth - 1).max(0),
            ',' if depth == 0 => {
                collect_param(chars, mask, start, i, &mut names);
                start = i + 1;
            }
            _ => {}
        }
    }
    collect_param(chars, mask, start, close, &mut names);
    names
}

/// Take the identifier just before the first top-level `:` of one parameter.
fn collect_param(chars: &[char], mask: &[bool], from: usize, to: usize, names: &mut Vec<String>) {
    let mut depth = 0i32;
    let mut colon = None;
    for i in from..to {
        if !mask[i] {
            continue;
        }
        match chars[i] {
            '(' | '[' | '{' | '<' => depth += 1,
            ')' | ']' | '}' | '>' => depth = (depth - 1).max(0),
            ':' if depth == 0 => {
                colon = Some(i);
                break;
            }
            _ => {}
        }
    }
    let Some(colon) = colon else { return };
    let mut end = colon;
    while end > from && chars[end - 1].is_whitespace() {
        end -= 1;
    }
    let mut begin = end;
    while begin > from && is_ident_part(chars[begin - 1]) {
        begin -= 1;
    }
    if begin < end && is_ident_start(chars[begin]) {
        names.push(chars[begin..end].iter().collect());
    }
}

/// Whether `ident` was declared (or assigned) somewhere before `before`.
fn declared_before(chars: &[char], mask: &[bool], before: usize, ident: &str) -> bool {
    let target: Vec<char> = ident.chars().collect();
    let mut i = 0;
    while i + target.len() <= before {
        if mask[i]
            && chars[i..i + target.len()] == target[..]
            && is_word_at(chars, i, i + target.len())
        {
            let previous = preceding_word(chars, i);
            if previous == "val" || previous == "var" {
                return true;
            }
            // Plain assignment (`x = ...`) also proves `x` lives outside.
            let mut next = i + target.len();
            while next < chars.len() && chars[next].is_whitespace() {
                next += 1;
            }
            return chars.get(next) == Some(&'=') && chars.get(next + 1) != Some(&'=');
        }
        i += 1;
    }
    false
}

/// Whether the selection itself declares `ident`, making it a local.
fn declared_inside_selection(
    chars: &[char],
    mask: &[bool],
    start: usize,
    end: usize,
    ident: &str,
) -> bool {
    for (offset, found) in identifiers(chars, mask, start, end) {
        if found == ident {
            let previous = preceding_word(chars, offset);
            return previous == "val" || previous == "var";
        }
    }
    false
}

/// Word immediately before `offset`, ignoring whitespace.
fn preceding_word(chars: &[char], offset: usize) -> String {
    let mut end = offset;
    while end > 0 && chars[end - 1].is_whitespace() {
        end -= 1;
    }
    let mut begin = end;
    while begin > 0 && is_ident_part(chars[begin - 1]) {
        begin -= 1;
    }
    chars[begin..end].iter().collect()
}

/// Identifiers in `[from, to)`, in order, with their offsets.
fn identifiers(chars: &[char], mask: &[bool], from: usize, to: usize) -> Vec<(usize, String)> {
    let mut found = Vec::new();
    let mut i = from;
    while i < to {
        if mask[i] && is_ident_start(chars[i]) {
            let begin = i;
            while i < to && mask[i] && is_ident_part(chars[i]) {
                i += 1;
            }
            found.push((begin, chars[begin..i].iter().collect()));
        } else {
            i += 1;
        }
    }
    found
}

/// Last `keyword` in `[from, to)` at an identifier boundary.
fn last_keyword(
    chars: &[char],
    mask: &[bool],
    from: usize,
    to: usize,
    keyword: &str,
) -> Option<usize> {
    let mut found = None;
    let mut i = from;
    while i < to {
        if mask[i] && is_ident_start(chars[i]) {
            let begin = i;
            while i < to && mask[i] && is_ident_part(chars[i]) {
                i += 1;
            }
            if chars[begin..i].iter().copied().eq(keyword.chars()) {
                found = Some(begin);
            }
        } else {
            i += 1;
        }
    }
    found
}

/// The trailing expression of the selection, when it is one.
fn trailing_expression(text: &str) -> Option<String> {
    let last = text
        .lines()
        .rev()
        .find(|line| !line.trim().is_empty())?
        .trim();
    if last.is_empty() || last.ends_with('{') || last == "}" {
        return None;
    }
    if is_control_word(&first_word(last)) {
        return None;
    }
    if has_top_level_assignment(last) {
        return None;
    }
    Some(last.to_string())
}

/// Cut a `//` comment from one line, keeping `//` inside string literals.
fn strip_line_comment(line: &str) -> String {
    let mut out = String::new();
    let mut quote: Option<char> = None;
    let mut escaped = false;
    let mut chars = line.chars().peekable();
    while let Some(ch) = chars.next() {
        if let Some(q) = quote {
            out.push(ch);
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == q {
                quote = None;
            }
            continue;
        }
        match ch {
            '"' | '\'' => {
                quote = Some(ch);
                out.push(ch);
            }
            '/' if chars.peek() == Some(&'/') => break,
            _ => out.push(ch),
        }
    }
    out
}

/// First identifier-like word of `line`.
fn first_word(line: &str) -> String {
    let mut chars = line.chars().peekable();
    while let Some(&ch) = chars.peek() {
        if is_ident_start(ch) {
            break;
        }
        chars.next();
    }
    let mut word = String::new();
    while let Some(&ch) = chars.peek() {
        if !is_ident_part(ch) {
            break;
        }
        word.push(ch);
        chars.next();
    }
    word
}

/// Whether a statement starting with `word` is a control/declaration form.
fn is_control_word(word: &str) -> bool {
    matches!(
        word,
        "if" | "else"
            | "for"
            | "while"
            | "when"
            | "do"
            | "try"
            | "catch"
            | "finally"
            | "return"
            | "throw"
            | "break"
            | "continue"
            | "val"
            | "var"
            | "fun"
            | "class"
            | "object"
            | "interface"
            | "import"
            | "package"
    )
}

/// Whether `line` assigns at nesting depth zero (`x = ...`, `x += ...`).
fn has_top_level_assignment(line: &str) -> bool {
    let chars: Vec<char> = line.chars().collect();
    let mut depth = 0i32;
    for (i, &ch) in chars.iter().enumerate() {
        match ch {
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => depth = (depth - 1).max(0),
            '=' if depth == 0 => {
                let previous = if i > 0 { chars[i - 1] } else { ' ' };
                let next = chars.get(i + 1).copied().unwrap_or(' ');
                if previous != '='
                    && previous != '<'
                    && previous != '>'
                    && previous != '!'
                    && next != '='
                    && next != '>'
                {
                    return true;
                }
            }
            _ => {}
        }
    }
    false
}

/// Which characters are code, not string/comment content.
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
                // Kotlin block comments nest, so track depth instead of
                // stopping at the first `*/`.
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

fn matching_brace(chars: &[char], mask: &[bool], open: usize) -> Option<usize> {
    matching_delimiter(chars, mask, open, '{', '}')
}

fn matching_paren(chars: &[char], mask: &[bool], open: usize) -> Option<usize> {
    matching_delimiter(chars, mask, open, '(', ')')
}

/// Offset just past the newline ending the line that contains `offset`.
fn line_end(chars: &[char], offset: usize) -> usize {
    let mut i = offset.min(chars.len());
    while i < chars.len() && chars[i] != '\n' {
        i += 1;
    }
    if i < chars.len() {
        i + 1
    } else {
        i
    }
}

/// Offset of the first character of the line containing `offset`.
fn line_start(chars: &[char], offset: usize) -> usize {
    let mut i = offset.min(chars.len());
    while i > 0 && chars[i - 1] != '\n' {
        i -= 1;
    }
    i
}

/// Indentation of the line containing `offset`.
fn indent_at(chars: &[char], offset: usize) -> String {
    let start = line_start(chars, offset);
    let mut i = start;
    while i < chars.len() && (chars[i] == ' ' || chars[i] == '\t') {
        i += 1;
    }
    chars[start..i].iter().collect()
}

fn is_ident_start(ch: char) -> bool {
    ch.is_alphabetic() || ch == '_'
}

fn is_ident_part(ch: char) -> bool {
    ch.is_alphanumeric() || ch == '_'
}

/// Identifier boundaries around `[start, end)`.
fn is_word_at(chars: &[char], start: usize, end: usize) -> bool {
    let before_ok = start == 0 || !is_ident_part(chars[start - 1]);
    let after_ok = end >= chars.len() || !is_ident_part(chars[end]);
    before_ok && after_ok
}

/// Last non-whitespace character before `offset`.
fn previous_non_space(chars: &[char], offset: usize) -> Option<char> {
    let mut i = offset.min(chars.len());
    while i > 0 {
        i -= 1;
        if !chars[i].is_whitespace() {
            return Some(chars[i]);
        }
    }
    None
}

/// Whether `=` after an identifier is a named argument (`f(x = 1)`) rather
/// than a comparison (`x == 1`) or an arrow (`x => 1`).
fn is_named_argument(chars: &[char], after: usize) -> bool {
    let mut i = after.min(chars.len());
    while i < chars.len() && chars[i].is_whitespace() {
        i += 1;
    }
    if chars.get(i) != Some(&'=') {
        return false;
    }
    i += 1;
    while i < chars.len() && chars[i].is_whitespace() {
        i += 1;
    }
    !matches!(chars.get(i), Some('=') | Some('>'))
}

fn is_keyword(word: &str) -> bool {
    matches!(
        word,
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
            // Soft keywords and modifiers that read like names.
            | "by"
            | "catch"
            | "constructor"
            | "delegate"
            | "dynamic"
            | "field"
            | "file"
            | "finally"
            | "get"
            | "import"
            | "init"
            | "param"
            | "property"
            | "receiver"
            | "set"
            | "setparam"
            | "where"
            | "actual"
            | "abstract"
            | "annotation"
            | "companion"
            | "const"
            | "crossinline"
            | "data"
            | "enum"
            | "expect"
            | "external"
            | "final"
            | "infix"
            | "inline"
            | "inner"
            | "internal"
            | "lateinit"
            | "noinline"
            | "open"
            | "operator"
            | "out"
            | "override"
            | "private"
            | "protected"
            | "public"
            | "reified"
            | "sealed"
            | "suspend"
            | "tailrec"
            | "vararg"
            | "it"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Character offset of `needle`, matching the module's offset model.
    fn offset_of(text: &str, needle: &str) -> usize {
        let byte = text.find(needle).expect("needle in text");
        text[..byte].chars().count()
    }

    fn select(text: &str, needle: &str) -> (usize, usize) {
        let start = offset_of(text, needle);
        (start, start + needle.chars().count())
    }

    #[test]
    fn one_input_from_earlier_val() {
        let text = "fun main() {\n    val x = 1\n    val y = x + 2\n}";
        let (start, end) = select(text, "val y = x + 2");
        let extraction = extract(text, start, end, "compute").expect("extract");
        assert_eq!(extraction.inputs, ["x"]);
        assert_eq!(extraction.header, "private fun compute(x: Any): Unit");
        assert_eq!(extraction.call, "compute(x)");
        assert_eq!(extraction.returns, None);
        assert_eq!(
            extraction.method,
            "private fun compute(x: Any): Unit {\n    val y = x + 2\n}"
        );
    }

    #[test]
    fn no_inputs_when_nothing_is_declared_outside() {
        let text = "fun main() {\n    println(\"hi\")\n}";
        let (start, end) = select(text, "println(\"hi\")");
        let extraction = extract(text, start, end, "shout").expect("extract");
        assert!(extraction.inputs.is_empty());
        assert_eq!(extraction.header, "private fun shout(): Any");
        assert_eq!(extraction.call, "val result = shout()");
        assert_eq!(extraction.returns.as_deref(), Some("println(\"hi\")"));
    }

    #[test]
    fn local_declared_inside_selection_is_not_an_input() {
        let text = "fun main() {\n    val base = 2\n    val doubled = base * 2\n    println(doubled)\n}";
        let (start, end) = select(text, "val doubled = base * 2\n    println(doubled)");
        let extraction = extract(text, start, end, "combine").expect("extract");
        assert_eq!(extraction.inputs, ["base"]);
        assert_eq!(extraction.header, "private fun combine(base: Any): Any");
    }

    #[test]
    fn parameters_are_inputs_and_members_are_not() {
        let text = "fun greet(person: Person) {\n    println(person.name)\n}";
        let (start, end) = select(text, "println(person.name)");
        let extraction = extract(text, start, end, "show").expect("extract");
        assert_eq!(extraction.inputs, ["person"]);
    }

    #[test]
    fn apply_replaces_selection_and_appends_method() {
        let text = "fun main() {\n    val x = 1\n    val y = x + 2\n}\n";
        let (start, end) = select(text, "val y = x + 2");
        let rewritten = apply(text, start, end, "compute").expect("apply");
        assert_eq!(
            rewritten,
            "fun main() {\n    val x = 1\n    compute(x)\n}\n\nprivate fun compute(x: Any): Unit {\n    val y = x + 2\n}\n"
        );
    }

    #[test]
    fn empty_selection_is_none() {
        let text = "fun main() {\n    val x = 1\n}";
        let start = offset_of(text, "val x");
        assert!(extract(text, start, start, "nothing").is_none());
        assert!(apply(text, start, start, "nothing").is_none());
    }

    #[test]
    fn out_of_range_offsets_are_clamped() {
        let text = "fun main() {\n    val x = 1\n    println(x)\n}";
        let start = offset_of(text, "println(x)");
        let extraction = extract(text, start, usize::MAX, "show").expect("clamped extract");
        assert_eq!(extraction.inputs, ["x"]);
        assert!(extract(text, usize::MAX, usize::MAX - 1, "show").is_none());
    }

    #[test]
    fn indentation_is_preserved_inside_the_method() {
        let text = "fun main() {\n    val ok = true\n    if (ok) {\n        println(ok)\n    }\n}";
        let (start, end) = select(text, "    if (ok) {\n        println(ok)\n    }");
        let extraction = extract(text, start, end, "check").expect("extract");
        assert_eq!(
            extraction.method,
            "private fun check(ok: Any): Unit {\n    if (ok) {\n        println(ok)\n    }\n}"
        );
        assert_eq!(indent_of("\t  x"), "\t  ");
        assert_eq!(indent_of("x"), "");
    }

    #[test]
    fn call_arguments_follow_first_use_order() {
        let text = "fun main() {\n    val a = 1\n    val b = 2\n    println(b + a)\n}";
        let (start, end) = select(text, "println(b + a)");
        let extraction = extract(text, start, end, "show").expect("extract");
        assert_eq!(extraction.inputs, ["b", "a"]);
        assert_eq!(extraction.call, "val result = show(b, a)");
        assert_eq!(extraction.header, "private fun show(b: Any, a: Any): Any");
    }

    #[test]
    fn selection_outside_a_function_body_is_none() {
        let text = "val x = 1";
        assert!(extract(text, 0, 5, "f").is_none());
    }

    #[test]
    fn identifiers_inside_strings_are_ignored() {
        let text = "fun main() {\n    val x = 1\n    println(\"x = y\")\n}";
        let (start, end) = select(text, "println(\"x = y\")");
        let extraction = extract(text, start, end, "show").expect("extract");
        assert!(extraction.inputs.is_empty());
    }

    fn declared(pairs: &[(&str, &str)]) -> Vec<(String, String)> {
        pairs
            .iter()
            .map(|(name, ty)| (name.to_string(), ty.to_string()))
            .collect()
    }

    #[test]
    fn captured_inputs_read_from_the_declared_table() {
        let table = declared(&[("x", "Int"), ("name", "String"), ("person", "Person")]);
        assert_eq!(
            captured_inputs("val y = x + 2", &table),
            [("x".to_string(), "Int".to_string())]
        );
        assert_eq!(
            captured_inputs("println(person.name)", &table),
            [("person".to_string(), "Person".to_string())]
        );
    }

    #[test]
    fn captured_inputs_keep_first_use_order_and_drop_duplicates() {
        let table = declared(&[("a", "Int"), ("b", "Int")]);
        assert_eq!(
            captured_inputs("println(b + a + b)", &table),
            [
                ("b".to_string(), "Int".to_string()),
                ("a".to_string(), "Int".to_string())
            ]
        );
    }

    #[test]
    fn captured_inputs_skip_locals_named_arguments_and_unknown_names() {
        let table = declared(&[("x", "Int"), ("other", "Int")]);
        assert!(captured_inputs("val x = 1\nprintln(x)", &table).is_empty());
        assert!(captured_inputs("f(x = 1)", &table).is_empty());
        // `x == 1` still reads x.
        assert_eq!(
            captured_inputs("if (x == 1) println(x)", &table),
            [("x".to_string(), "Int".to_string())]
        );
        assert!(captured_inputs("println(missing)", &table).is_empty());
    }

    #[test]
    fn returned_values_collect_returns_and_the_trailing_expression() {
        assert_eq!(returned_values("val x = 1\nreturn x + 1"), ["x + 1"]);
        assert_eq!(
            returned_values("if (ok) return early\ncompute()"),
            ["early", "compute()"]
        );
        assert_eq!(returned_values("println(\"hi\")"), ["println(\"hi\")"]);
        assert!(returned_values("val x = 1").is_empty());
        assert!(returned_values("return").is_empty());
    }

    #[test]
    fn returned_values_keep_strings_and_labels_intact() {
        assert_eq!(returned_values("return \"a // b\""), ["\"a // b\""]);
        assert_eq!(returned_values("return@forEach item"), ["item"]);
        assert_eq!(returned_values("return x // done"), ["x"]);
    }

    #[test]
    fn early_exits_only_look_at_code() {
        assert!(early_exits("if (x) return 1"));
        assert!(early_exits("loop { break }"));
        assert!(early_exits("if (skip) continue"));
        assert!(!early_exits("val x = 1"));
        assert!(!early_exits("println(\"return\")"));
        assert!(!early_exits("// break out\nval x = 1"));
    }

    #[test]
    fn compilable_needs_a_body_and_balanced_delimiters() {
        assert!(compilable("private fun f(x: Any): Any", "val y = x + 1"));
        assert!(compilable(
            "private fun f(x: Any): Any",
            "if (x > 1) { println(x) }"
        ));
        assert!(compilable("private fun f(): Any", "println(\"{\")"));
        assert!(!compilable("private fun f(): Any", ""));
        assert!(!compilable("private fun f(): Any", "   \n"));
        assert!(!compilable("private fun f(): Any", "if (x > 1) {"));
        assert!(!compilable("private fun f(x: Any", "println(x)"));
        assert!(!compilable("private fun f(): Any", "} {"));
        assert!(!compilable("private fun f(): Any", "if (x] { }"));
    }

    #[test]
    fn apply_checked_rewrites_plain_selections() {
        let text = "fun main() {\n    val x = 1\n    val y = x + 2\n}\n";
        let (start, end) = select(text, "val y = x + 2");
        let rewritten = apply_checked(text, start, end, "compute").expect("checked apply");
        assert_eq!(
            rewritten,
            apply(text, start, end, "compute").expect("apply")
        );
    }

    #[test]
    fn apply_checked_rejects_early_exits_and_empty_selections() {
        let text = "fun main() {\n    if (x) return 1\n}\n";
        let (start, end) = select(text, "if (x) return 1");
        assert!(apply_checked(text, start, end, "guard").is_err());
        assert!(apply_checked(text, start, start, "nothing").is_err());
        assert!(apply_checked("val x = 1", 0, 5, "outside").is_err());
    }
}
