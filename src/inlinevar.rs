//! Inline variable: replace a local `val` with its initializer and drop the
//! declaration line.
//!
//! The rewrite is only offered when it cannot change meaning: the declaration
//! must be a plain `val`, the name must not be assigned or declared again,
//! every use must follow the declaration in a scope that still sees it, and at
//! least one real use must exist. A side-effecting initializer is only inlined
//! when it is used exactly once and the use evaluates at the same point.
//! Occurrences inside string literals and comments are text, not uses: they
//! are neither counted nor rewritten.

/// Result of a successful [`inline`].
pub struct InlineResult {
    /// The whole input with the declaration removed and every use substituted.
    pub text: String,
    /// How many use sites were substituted.
    pub replaced: usize,
    /// The expression as substituted, already parenthesized when needed.
    pub inlined: String,
}

/// Inline `name` into its uses, or `None` when the rewrite is not safe.
///
/// The declaration must be a single line of the form `val name = expr` or
/// `val name: Type = expr`. Uses are whole-word occurrences after that line;
/// a use inside a string literal or a comment is ignored. A side-effecting
/// initializer is only inlined when it has exactly one use and that use keeps
/// its evaluation point; a shadowing declaration or a use outside the
/// declaration's scope refuses the rewrite.
pub fn inline(text: &str, name: &str) -> Option<InlineResult> {
    let plan = plan_inline(text, name)?;
    let lines = split_lines(text);
    let mut output = String::with_capacity(text.len());
    let mut state = ScanState::default();
    for (index, (content, ending)) in lines.iter().enumerate() {
        let mask = code_mask(content, &mut state);
        if index == plan.decl_line {
            // Drop the declaration together with its line ending; the mask
            // call above still had to run so block-comment state stays in sync.
            continue;
        }
        let (rewritten, _) = replace_code_uses(content, &mask, name, &plan.inlined);
        output.push_str(&rewritten);
        output.push_str(ending);
    }
    Some(InlineResult {
        text: output,
        replaced: plan.replaced,
        inlined: plan.inlined,
    })
}

/// 1-based line of the first single-line `val`/`var` declaration of `name`.
///
/// This only locates the declaration; [`is_safe`] tells whether inlining it
/// would be allowed.
pub fn declaration_line(text: &str, name: &str) -> Option<usize> {
    let lines = split_lines(text);
    find_declaration(&lines, name).map(|found| found.line + 1)
}

/// Whether [`inline`] would succeed, without building the rewritten text.
pub fn is_safe(text: &str, name: &str) -> bool {
    plan_inline(text, name).is_some()
}

/// Whether `name` is declared again after its first declaration.
///
/// The later declaration opens a new binding, so uses after it no longer see
/// the value being inlined. A redeclaration in the same block is illegal
/// Kotlin, but it counts too: the first binding is no longer what later uses
/// refer to.
pub fn shadows(text: &str, name: &str) -> bool {
    let lines = split_lines(text);
    shadow_line(&lines, name).is_some()
}

/// Conservative check for an expression that must not be duplicated.
///
/// A call, `++`/`--`, or an assignment can change state, so inlining has to
/// evaluate it once and reuse the result.
pub fn has_side_effects(expression: &str) -> bool {
    let chars: Vec<char> = expression.chars().collect();
    let mut state = ScanState::default();
    let mask = code_mask(expression, &mut state);
    for index in 0..chars.len() {
        if !mask[index] {
            continue;
        }
        let current = chars[index];
        if (current == '+' || current == '-')
            && chars.get(index + 1) == Some(&current)
            && mask.get(index + 1) == Some(&true)
        {
            return true;
        }
        if current == '=' {
            let previous = index.checked_sub(1).map(|before| chars[before]);
            let next = chars.get(index + 1).copied();
            // `==`, `!=`, `<=`, `>=` compare; `=>` is a lambda arrow.
            let comparison = matches!(previous, Some('=') | Some('!') | Some('<') | Some('>'));
            if !comparison && next != Some('=') && next != Some('>') {
                return true;
            }
        }
        if current == '(' && is_call_paren(&chars, index) {
            return true;
        }
    }
    false
}

/// Whether inlining `name` is safe from shadowing and duplicated side effects.
///
/// This is stricter than [`is_safe`]: it also refuses a later declaration
/// that shadows `name`, a side-effecting initializer that would be evaluated
/// more than once, and anything [`inline`] would refuse for another reason.
pub fn safe_to_inline(text: &str, name: &str) -> Result<(), String> {
    let lines = split_lines(text);
    let Some(declaration) = find_declaration(&lines, name) else {
        return Err(format!("no `val {name}` declaration found"));
    };
    if shadows(text, name) {
        return Err(format!("`{name}` is shadowed by a later declaration"));
    }
    if has_side_effects(&declaration.expr) {
        let uses = count_uses_after(&lines, name, declaration.line);
        if uses > 1 {
            return Err(format!(
                "initializer of `{name}` has side effects and `{name}` is used {uses} times"
            ));
        }
    }
    if !is_safe(text, name) {
        return Err(format!("`{name}` cannot be inlined safely"));
    }
    Ok(())
}

/// How many code uses of `name` follow the first shadowing declaration.
///
/// Zero when `name` is never shadowed. These uses bind to the inner
/// declaration, so they cannot be replaced with the outer value.
pub fn uses_after_shadow(text: &str, name: &str) -> usize {
    let lines = split_lines(text);
    match shadow_line(&lines, name) {
        Some(shadow) => count_uses_after(&lines, name, shadow),
        None => 0,
    }
}

/// Everything [`inline`] needs once the safety checks have passed.
struct Plan {
    decl_line: usize,
    inlined: String,
    replaced: usize,
}

/// A parsed declaration line.
struct Declaration {
    is_var: bool,
    expr: String,
    /// Byte offset of the first expression character within the line.
    expr_start: usize,
}

/// A declaration located in the text.
struct FoundDeclaration {
    line: usize,
    is_var: bool,
    expr: String,
    expr_start: usize,
}

/// Run every safety check and collect what the rewrite will do.
fn plan_inline(text: &str, name: &str) -> Option<Plan> {
    if name.is_empty() {
        return None;
    }
    let lines = split_lines(text);
    let declaration = find_declaration(&lines, name)?;
    if declaration.is_var {
        return None;
    }
    let inlined = parenthesize(&declaration.expr);
    let side_effects = has_side_effects(&declaration.expr);
    let mut state = ScanState::default();
    let mut replaced = 0;
    // Enclosing `{` blocks, innermost last; ids tell sibling blocks apart.
    let mut scope: Vec<usize> = Vec::new();
    let mut next_scope = 0;
    let mut declaration_scope: Vec<usize> = Vec::new();
    for (index, (content, _ending)) in lines.iter().enumerate() {
        let mask = code_mask(content, &mut state);
        let uses = code_uses(content, &mask, name);
        let chars: Vec<char> = content.chars().collect();
        if index < declaration.line {
            // A use before the declaration would lose its value.
            if !uses.is_empty() {
                return None;
            }
            advance_scope(&chars, &mask, &mut scope, &mut next_scope);
            continue;
        }
        if index == declaration.line {
            declaration_scope = scope.clone();
            // A use inside its own initializer would outlive the declaration.
            // Member selections (`user.id`) are not references to the local.
            let expr_char = content[..declaration.expr_start].chars().count();
            if uses
                .iter()
                .any(|&start| start >= expr_char && !is_member_access(&chars, start))
            {
                return None;
            }
            advance_scope(&chars, &mask, &mut scope, &mut next_scope);
            continue;
        }
        if has_assignment(content, &mask, name) {
            return None;
        }
        // A later declaration shadows the name, so uses would bind to the
        // wrong value even though nothing is textually assigned.
        if is_code_start(content, &mask) && parse_declaration(content, name).is_some() {
            return None;
        }
        let mut next_use = 0;
        for (position, &code) in mask.iter().enumerate() {
            while next_use < uses.len() && uses[next_use] < position {
                next_use += 1;
            }
            if next_use < uses.len() && uses[next_use] == position {
                next_use += 1;
                // The declaration's block must still be open here, otherwise
                // the use is in a scope where the name does not exist.
                if !is_scope_prefix(&declaration_scope, &scope) {
                    return None;
                }
                if side_effects {
                    // A lambda or block may run the use later or not at all,
                    // so a side-effecting initializer must stay in its own
                    // scope, and its evaluation point must not move.
                    if scope != declaration_scope
                        || !preserves_evaluation_order(&chars, &mask, position)
                    {
                        return None;
                    }
                }
            }
            if code {
                match chars[position] {
                    '{' => {
                        scope.push(next_scope);
                        next_scope += 1;
                    }
                    '}' => {
                        scope.pop();
                    }
                    _ => {}
                }
            }
        }
        replaced += uses.len();
    }
    if replaced == 0 {
        return None;
    }
    if side_effects && replaced > 1 {
        // Pasting the expression at several use sites would run it again.
        return None;
    }
    Some(Plan {
        decl_line: declaration.line,
        inlined,
        replaced,
    })
}

/// Track `{`/`}` nesting across lines, giving every block a distinct id.
fn advance_scope(chars: &[char], mask: &[bool], scope: &mut Vec<usize>, next_scope: &mut usize) {
    for (index, &code) in mask.iter().enumerate() {
        if !code {
            continue;
        }
        match chars[index] {
            '{' => {
                scope.push(*next_scope);
                *next_scope += 1;
            }
            '}' => {
                scope.pop();
            }
            _ => {}
        }
    }
}

/// Whether `outer` is still an enclosing scope at `inner`.
fn is_scope_prefix(outer: &[usize], inner: &[usize]) -> bool {
    outer.len() <= inner.len() && inner[..outer.len()] == outer[..]
}

/// Whether the use at `start` still evaluates once, at the same point.
///
/// Only consulted for a side-effecting initializer. The use has to be
/// unconditional and first in its statement: no branch or short circuit, no
/// earlier argument or call, and no lambda or block before it on the line.
fn preserves_evaluation_order(chars: &[char], mask: &[bool], start: usize) -> bool {
    for index in 0..start {
        if !mask[index] {
            continue;
        }
        let current = chars[index];
        let next = chars.get(index + 1).copied();
        let next_is_code = mask.get(index + 1) == Some(&true);
        if matches!(current, '{' | ';' | ',' | '?') {
            return false;
        }
        if (current == '+' || current == '-') && next == Some(current) && next_is_code {
            return false;
        }
        if (current == '&' || current == '|') && next == Some(current) && next_is_code {
            return false;
        }
        if current == '(' && is_call_paren(chars, index) {
            // Only the call this use is the first argument of may run first.
            let mut after = index + 1;
            while after < start && chars[after].is_whitespace() {
                after += 1;
            }
            if after != start {
                return false;
            }
        }
    }
    // A loop or branch would evaluate the use conditionally or repeatedly.
    !["if", "else", "when", "while", "for", "try", "catch"]
        .iter()
        .any(|word| contains_word_before(chars, mask, start, word))
}

/// Whether the whole-word `word` appears in code before `start`.
fn contains_word_before(chars: &[char], mask: &[bool], start: usize, word: &str) -> bool {
    let needle: Vec<char> = word.chars().collect();
    let mut index = 0;
    while index + needle.len() <= start {
        let end = index + needle.len();
        if chars[index..end] == needle[..]
            && mask[index..end].iter().all(|&code| code)
            && boundaries_clear(chars, index, end)
        {
            return true;
        }
        index += 1;
    }
    false
}

/// First `val`/`var` declaration of `name` that starts in code.
fn find_declaration(lines: &[(&str, &str)], name: &str) -> Option<FoundDeclaration> {
    if name.is_empty() {
        return None;
    }
    let mut state = ScanState::default();
    for (line, (content, _ending)) in lines.iter().enumerate() {
        let mask = code_mask(content, &mut state);
        if !is_code_start(content, &mask) {
            continue;
        }
        let Some(declaration) = parse_declaration(content, name) else {
            continue;
        };
        return Some(FoundDeclaration {
            line,
            is_var: declaration.is_var,
            expr: declaration.expr,
            expr_start: declaration.expr_start,
        });
    }
    None
}

/// Parse `val name = ...` or `val name: Type = ...` from one line.
fn parse_declaration(line: &str, name: &str) -> Option<Declaration> {
    if name.is_empty() {
        return None;
    }
    let trimmed = line.trim_start();
    let (is_var, rest) = if let Some(rest) = trimmed.strip_prefix("var") {
        (true, rest)
    } else if let Some(rest) = trimmed.strip_prefix("val") {
        (false, rest)
    } else {
        return None;
    };
    // The keyword must be a whole word: `value` is not a declaration.
    if !rest.starts_with(|c: char| c.is_whitespace()) {
        return None;
    }
    let rest = rest.trim_start();
    let after_name = rest.strip_prefix(name)?;
    if after_name.starts_with(|c: char| is_word_char(c)) {
        return None;
    }
    let after_name = after_name.trim_start();
    let initializer = if let Some(rest) = after_name.strip_prefix(':') {
        // Typed declaration: the type runs up to the initializer `=`.
        let equals = find_plain_equals(rest)?;
        &rest[equals + 1..]
    } else if let Some(rest) = after_name.strip_prefix('=') {
        // `==` is a comparison, never an initializer.
        if rest.starts_with('=') {
            return None;
        }
        rest
    } else {
        return None;
    };
    let expr = complete_initializer(initializer)?;
    // `trim_start` keeps the suffix relation, so this offset is exact.
    let expr_start = line.len() - initializer.trim_start().len();
    Some(Declaration {
        is_var,
        expr,
        expr_start,
    })
}

/// The initializer when it is one complete expression on this line.
///
/// A trailing `//` comment is dropped, but a dangling operator, an unbalanced
/// bracket, an unterminated string or block comment, or a `;` statement
/// separator means the line does not hold the whole value: pasting it at a use
/// site would produce broken code, so it is refused instead.
fn complete_initializer(initializer: &str) -> Option<String> {
    let chars: Vec<char> = initializer.chars().collect();
    let mut stack: Vec<char> = Vec::new();
    let mut end = 0;
    let mut index = 0;
    while index < chars.len() {
        let current = chars[index];
        match current {
            '"' => {
                let close = string_end(&chars, index)?;
                index = close;
                end = close;
            }
            '\'' => {
                let close = char_literal_end(&chars, index)?;
                index = close;
                end = close;
            }
            '/' if chars.get(index + 1) == Some(&'/') => break,
            '/' if chars.get(index + 1) == Some(&'*') => {
                let mut close = index + 2;
                while close + 1 < chars.len()
                    && !(chars[close] == '*' && chars[close + 1] == '/')
                {
                    close += 1;
                }
                if close + 1 >= chars.len() {
                    return None;
                }
                // A comment is not part of the value; do not extend `end`.
                index = close + 2;
            }
            '(' | '[' | '{' => {
                stack.push(current);
                index += 1;
                end = index;
            }
            ')' | ']' | '}' => {
                let expected = match current {
                    ')' => '(',
                    ']' => '[',
                    _ => '{',
                };
                if stack.pop() != Some(expected) {
                    return None;
                }
                index += 1;
                end = index;
            }
            // `val x = 1; other()` would inline the second statement too.
            ';' => return None,
            ch if ch.is_whitespace() => index += 1,
            _ => {
                index += 1;
                end = index;
            }
        }
    }
    if !stack.is_empty() {
        return None;
    }
    let expression: String = chars[..end].iter().collect();
    let expression = expression.trim().to_string();
    let last = expression.chars().next_back()?;
    if matches!(
        last,
        '+' | '-' | '*' | '/' | '%' | '=' | '!' | '&' | '|' | '<' | '>' | '?' | ':' | ',' | '.'
    ) {
        return None;
    }
    Some(expression)
}

/// Index just past a complete string literal at `start`, or `None` when it
/// does not close on this line.
fn string_end(chars: &[char], start: usize) -> Option<usize> {
    if chars[start..].starts_with(&['"', '"', '"']) {
        let mut index = start + 3;
        while index < chars.len() {
            if chars[index..].starts_with(&['"', '"', '"']) {
                return Some(index + 3);
            }
            index += 1;
        }
        return None;
    }
    let mut index = start + 1;
    while index < chars.len() {
        match chars[index] {
            '\\' => index += 2,
            '"' => return Some(index + 1),
            _ => index += 1,
        }
    }
    None
}

/// Index just past a complete character literal at `start`.
fn char_literal_end(chars: &[char], start: usize) -> Option<usize> {
    let mut index = start + 1;
    while index < chars.len() {
        match chars[index] {
            '\\' => index += 2,
            '\'' => return Some(index + 1),
            '\n' => return None,
            _ => index += 1,
        }
    }
    None
}

/// First `=` that is a plain assignment, not part of `==`, `!=`, `<=` or `>=`.
fn find_plain_equals(text: &str) -> Option<usize> {
    let bytes = text.as_bytes();
    for (index, &byte) in bytes.iter().enumerate() {
        if byte != b'=' {
            continue;
        }
        if bytes.get(index + 1) == Some(&b'=') {
            continue;
        }
        if index > 0 && matches!(bytes[index - 1], b'!' | b'<' | b'>' | b'=') {
            continue;
        }
        return Some(index);
    }
    None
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

/// Lexer state that survives a line break.
#[derive(Default)]
struct ScanState {
    in_block_comment: bool,
    in_raw_string: bool,
}

/// Mark which characters of the line are code rather than string or comment.
fn code_mask(line: &str, state: &mut ScanState) -> Vec<bool> {
    let chars: Vec<char> = line.chars().collect();
    let mut mask = vec![false; chars.len()];
    let mut index = 0;
    while index < chars.len() {
        let current = chars[index];
        if state.in_block_comment {
            if current == '*' && chars.get(index + 1) == Some(&'/') {
                state.in_block_comment = false;
                index += 2;
            } else {
                index += 1;
            }
            continue;
        }
        if state.in_raw_string {
            if current == '"'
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
        if current == '/' && chars.get(index + 1) == Some(&'/') {
            // Everything left on the line is a comment.
            break;
        }
        if current == '/' && chars.get(index + 1) == Some(&'*') {
            state.in_block_comment = true;
            index += 2;
            continue;
        }
        if current == '"'
            && chars.get(index + 1) == Some(&'"')
            && chars.get(index + 2) == Some(&'"')
        {
            state.in_raw_string = true;
            index += 3;
            continue;
        }
        if current == '"' || current == '\'' {
            index = skip_quoted(&chars, index, current);
            continue;
        }
        mask[index] = true;
        index += 1;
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

/// Whether the first non-space character of the line is code.
fn is_code_start(content: &str, mask: &[bool]) -> bool {
    let offset = content.len() - content.trim_start().len();
    let index = content[..offset].chars().count();
    mask.get(index).copied().unwrap_or(false)
}

/// Character offsets of whole-word `name` occurrences that sit in code.
fn code_uses(line: &str, mask: &[bool], name: &str) -> Vec<usize> {
    let chars: Vec<char> = line.chars().collect();
    let needle: Vec<char> = name.chars().collect();
    if needle.is_empty() || needle.len() > chars.len() {
        return Vec::new();
    }
    let mut uses = Vec::new();
    let mut start = 0;
    while start + needle.len() <= chars.len() {
        let end = start + needle.len();
        if chars[start..end] == needle[..]
            && boundaries_clear(&chars, start, end)
            && mask[start..end].iter().all(|&code| code)
        {
            uses.push(start);
            start = end;
        } else {
            start += 1;
        }
    }
    uses
}

/// True when neither neighbour of `[start, end)` is a word character.
fn boundaries_clear(chars: &[char], start: usize, end: usize) -> bool {
    let before = start.checked_sub(1).map(|index| chars[index]);
    let after = chars.get(end).copied();
    !before.map_or(false, is_word_char) && !after.map_or(false, is_word_char)
}

/// Whether the occurrence at `start` is selected from another value
/// (`a.b` or `a::b`), which does not reference the local itself.
fn is_member_access(chars: &[char], start: usize) -> bool {
    if start == 0 {
        return false;
    }
    if chars[start - 1] == '.' {
        return true;
    }
    start >= 2 && chars[start - 1] == ':' && chars[start - 2] == ':'
}

/// Characters that can extend an identifier.
fn is_word_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// Whether the line assigns to `name` (plain, compound or increment).
fn has_assignment(line: &str, mask: &[bool], name: &str) -> bool {
    let chars: Vec<char> = line.chars().collect();
    let name_len = name.chars().count();
    for start in code_uses(line, mask, name) {
        let mut index = start + name_len;
        while index < chars.len() && mask[index] && chars[index].is_whitespace() {
            index += 1;
        }
        let Some(&next) = chars.get(index) else {
            continue;
        };
        if !mask[index] {
            continue;
        }
        let after = chars.get(index + 1).copied();
        let assigns = if next == '=' {
            // `==` compares; a single `=` assigns.
            after != Some('=')
        } else if matches!(next, '+' | '-' | '*' | '/' | '%') {
            // Compound assignment and the `++`/`--` mutations.
            after == Some('=') || (after == Some(next) && (next == '+' || next == '-'))
        } else {
            false
        };
        if assigns {
            return true;
        }
    }
    false
}

/// 0-based line of the first declaration of `name` after its first one.
fn shadow_line(lines: &[(&str, &str)], name: &str) -> Option<usize> {
    if name.is_empty() {
        return None;
    }
    let first = find_declaration(lines, name)?;
    let mut state = ScanState::default();
    for (index, (content, _ending)) in lines.iter().enumerate() {
        let mask = code_mask(content, &mut state);
        if index <= first.line || !is_code_start(content, &mask) {
            continue;
        }
        if parse_declaration(content, name).is_some() {
            return Some(index);
        }
    }
    None
}

/// Whole-word code uses of `name` on lines after `after` (0-based).
fn count_uses_after(lines: &[(&str, &str)], name: &str, after: usize) -> usize {
    let mut state = ScanState::default();
    let mut count = 0;
    for (index, (content, _ending)) in lines.iter().enumerate() {
        let mask = code_mask(content, &mut state);
        if index <= after {
            continue;
        }
        count += code_uses(content, &mask, name).len();
    }
    count
}

/// Whether the `(` at `index` opens a call rather than grouping or a keyword.
fn is_call_paren(chars: &[char], index: usize) -> bool {
    let mut before = index;
    while before > 0 && chars[before - 1].is_whitespace() {
        before -= 1;
    }
    if before == 0 {
        return false;
    }
    let previous = chars[before - 1];
    if previous == ')' || previous == ']' {
        return true;
    }
    if !is_word_char(previous) {
        return false;
    }
    let mut start = before - 1;
    while start > 0 && is_word_char(chars[start - 1]) {
        start -= 1;
    }
    let word: String = chars[start..before].iter().collect();
    // `if (` is a keyword, not a call; `foo (` is still a call.
    !matches!(
        word.as_str(),
        "if" | "while" | "when" | "for" | "return" | "catch" | "throw" | "else" | "is" | "in"
    )
}

/// Rewrite whole-word code uses of `name` on one line; returns the line and count.
fn replace_code_uses(line: &str, mask: &[bool], name: &str, replacement: &str) -> (String, usize) {
    let uses = code_uses(line, mask, name);
    if uses.is_empty() {
        return (line.to_string(), 0);
    }
    let chars: Vec<char> = line.chars().collect();
    let name_len = name.chars().count();
    let mut output = String::with_capacity(line.len());
    let mut copied = 0;
    for start in &uses {
        output.extend(chars[copied..*start].iter());
        output.push_str(replacement);
        copied = start + name_len;
    }
    output.extend(chars[copied..].iter());
    (output, uses.len())
}

/// Wrap the expression when pasting it bare could re-associate operators.
fn parenthesize(expr: &str) -> String {
    if needs_parentheses(expr) {
        format!("({expr})")
    } else {
        expr.to_string()
    }
}

/// Spaces and the listed operators are the cases the catalog asks to guard.
fn needs_parentheses(expr: &str) -> bool {
    expr.chars()
        .any(|c| c == ' ' || matches!(c, '+' | '-' | '*' | '/' | '%' | '?' | ':'))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inlines_simple_expression() {
        let text = "fun main() {\n    val answer = 42\n    println(answer)\n}\n";
        let result = inline(text, "answer").expect("safe inline");
        assert_eq!(result.text, "fun main() {\n    println(42)\n}\n");
        assert_eq!(result.replaced, 1);
        assert_eq!(result.inlined, "42");
    }

    #[test]
    fn replaces_every_use() {
        let text = "val x = 1\nprintln(x)\nprintln(x + x)\n";
        let result = inline(text, "x").expect("safe inline");
        assert_eq!(result.replaced, 3);
        assert_eq!(result.text, "println(1)\nprintln(1 + 1)\n");
    }

    #[test]
    fn inlines_expression_with_multiple_uses() {
        let text = "val base = a + b\nprintln(base)\nprintln(base * 2)\n";
        let result = inline(text, "base").expect("safe inline");
        assert_eq!(result.replaced, 2);
        assert_eq!(result.text, "println((a + b))\nprintln((a + b) * 2)\n");
    }

    #[test]
    fn parenthesizes_expression_with_operators() {
        let text = "val total = a + b\nprintln(total)\n";
        let result = inline(text, "total").expect("safe inline");
        assert_eq!(result.inlined, "(a + b)");
        assert_eq!(result.text, "println((a + b))\n");
    }

    #[test]
    fn parenthesizes_operator_without_spaces() {
        let text = "val doubled = n*2\nprintln(doubled)\n";
        let result = inline(text, "doubled").expect("safe inline");
        assert_eq!(result.inlined, "(n*2)");
    }

    #[test]
    fn keeps_atomic_expression_bare() {
        let text = "val id = user.id\nprintln(id)\n";
        let result = inline(text, "id").expect("safe inline");
        assert_eq!(result.inlined, "user.id");
        assert_eq!(result.text, "println(user.id)\n");
    }

    #[test]
    fn zero_uses_is_refused() {
        assert!(inline("val x = 1\n", "x").is_none());
        assert!(inline("val x = 1\nprintln(xx)\n", "x").is_none());
    }

    #[test]
    fn var_declaration_is_refused() {
        assert!(inline("var x = 1\nprintln(x)\n", "x").is_none());
    }

    #[test]
    fn reassignment_is_refused() {
        assert!(inline("val x = 1\nx = 2\nprintln(x)\n", "x").is_none());
        assert!(inline("val x = 1\nx += 2\nprintln(x)\n", "x").is_none());
    }

    #[test]
    fn shadowing_refuses_inline() {
        let text = "val x = 1\nfun f() {\n    val x = 2\n    println(x)\n}\n";
        assert!(inline(text, "x").is_none());
        assert!(!is_safe(text, "x"));
        assert!(shadows(text, "x"));
        assert_eq!(uses_after_shadow(text, "x"), 1);
    }

    #[test]
    fn side_effecting_initializer_refused_when_used_twice() {
        let text = "val x = next()\nprintln(x)\nprintln(x)\n";
        assert!(inline(text, "x").is_none());
        assert!(!is_safe(text, "x"));
    }

    #[test]
    fn side_effecting_initializer_allowed_once() {
        let text = "val x = next()\nprintln(x)\n";
        let result = inline(text, "x").expect("single use");
        assert_eq!(result.text, "println(next())\n");
        assert_eq!(result.replaced, 1);
    }

    #[test]
    fn side_effecting_initializer_keeps_evaluation_order() {
        // `a()` used to run after `next()`; inlining would move `next()` after it.
        assert!(inline("val x = next()\nfoo(a(), x)\n", "x").is_none());
        // As the first argument the order is unchanged.
        assert!(inline("val x = next()\nfoo(x, a())\n", "x").is_some());
        // A lambda may run the use later, or not at all.
        assert!(inline("val x = next()\nlist.map { x }\n", "x").is_none());
        // A branch may skip the use.
        assert!(inline("val x = next()\nif (ready) println(x)\n", "x").is_none());
    }

    #[test]
    fn use_outside_declaring_scope_is_refused() {
        let text = "fun f() {\n    val x = 1\n}\nprintln(x)\n";
        assert!(inline(text, "x").is_none());
        // A sibling block is a different scope even at the same depth.
        let sibling = "if (a) {\n    val x = 1\n}\nif (b) {\n    println(x)\n}\n";
        assert!(inline(sibling, "x").is_none());
    }

    #[test]
    fn equality_is_not_reassignment() {
        let text = "val x = 1\nif (x == 2) println(x)\n";
        let result = inline(text, "x").expect("safe inline");
        assert_eq!(result.text, "if (1 == 2) println(1)\n");
    }

    #[test]
    fn use_before_declaration_is_refused() {
        assert!(inline("println(x)\nval x = 1\nprintln(x)\n", "x").is_none());
    }

    #[test]
    fn typed_declaration_inlines() {
        let text = "val count: Int = items.size\nprintln(count)\n";
        let result = inline(text, "count").expect("safe inline");
        assert_eq!(result.text, "println(items.size)\n");
        assert_eq!(result.inlined, "items.size");
    }

    #[test]
    fn declaration_line_is_one_based() {
        let text = "fun f() {\n    val x = 1\n}\n";
        assert_eq!(declaration_line(text, "x"), Some(2));
        assert_eq!(declaration_line(text, "missing"), None);
        // Commented-out declarations are not declarations.
        assert_eq!(declaration_line("// val x = 1\n", "x"), None);
    }

    #[test]
    fn is_safe_matches_inline() {
        assert!(is_safe("val x = 1\nprintln(x)\n", "x"));
        assert!(!is_safe("var x = 1\nprintln(x)\n", "x"));
        assert!(!is_safe("val x = 1\n", "x"));
        assert!(!is_safe("val x = 1\nx = 2\nprintln(x)\n", "x"));
    }

    #[test]
    fn strings_and_comments_are_ignored() {
        let text = "val x = 1\nprintln(\"x\")\n// x\nprintln(x)\n";
        let result = inline(text, "x").expect("safe inline");
        assert_eq!(result.replaced, 1);
        assert_eq!(result.text, "println(\"x\")\n// x\nprintln(1)\n");
    }

    #[test]
    fn only_string_uses_is_refused() {
        assert!(inline("val x = 1\nprintln(\"x\")\n", "x").is_none());
    }

    #[test]
    fn keeps_line_endings() {
        let text = "val x = 1\r\nprintln(x)\r\n";
        let result = inline(text, "x").expect("safe inline");
        assert_eq!(result.text, "println(1)\r\n");
    }

    #[test]
    fn self_reference_is_refused() {
        assert!(inline("val x = x + 1\nprintln(x)\n", "x").is_none());
    }

    #[test]
    fn declaration_inside_block_comment_is_ignored() {
        let text = "/*\nval x = 1\n*/\nval x = 2\nprintln(x)\n";
        let result = inline(text, "x").expect("safe inline");
        assert_eq!(result.text, "/*\nval x = 1\n*/\nprintln(2)\n");
    }

    #[test]
    fn commented_use_before_declaration_is_fine() {
        let text = "// x\nval x = 1\nprintln(x)\n";
        let result = inline(text, "x").expect("safe inline");
        assert_eq!(result.text, "// x\nprintln(1)\n");
    }

    #[test]
    fn shadows_detects_inner_declaration() {
        let text = "val x = 1\nfun f() {\n    val x = 2\n    println(x)\n}\n";
        assert!(shadows(text, "x"));
        assert!(shadows("val x = 1\nval x: Int = 2\n", "x"));
        assert!(shadows("val x = 1\nvar x = 2\n", "x"));
    }

    #[test]
    fn shadows_ignores_comments_and_strings() {
        let text = "val x = 1\n// val x = 2\nprintln(\"val x = 3\")\n";
        assert!(!shadows(text, "x"));
        assert!(!shadows("/*\nval x = 1\n*/\nval x = 2\nprintln(x)\n", "x"));
    }

    #[test]
    fn shadows_needs_a_later_declaration() {
        assert!(!shadows("val x = 1\nprintln(x)\n", "x"));
        assert!(!shadows("println(x)\n", "x"));
        assert!(!shadows("val x = 1\nprintln(xx)\n", "x"));
    }

    #[test]
    fn uses_after_shadow_counts_inner_uses() {
        let text = "val x = 1\nprintln(x)\nfun f() {\n    val x = 2\n    println(x)\n    println(x + x)\n}\n";
        assert_eq!(uses_after_shadow(text, "x"), 3);
    }

    #[test]
    fn uses_after_shadow_ignores_text() {
        let text = "val x = 1\nfun f() {\n    val x = 2\n    println(\"x\")\n    // x\n    println(x)\n}\n";
        assert_eq!(uses_after_shadow(text, "x"), 1);
    }

    #[test]
    fn uses_after_shadow_is_zero_without_shadow() {
        assert_eq!(uses_after_shadow("val x = 1\nprintln(x)\n", "x"), 0);
        assert_eq!(uses_after_shadow("println(x)\n", "x"), 0);
    }

    #[test]
    fn side_effects_detects_call_increment_and_assignment() {
        assert!(has_side_effects("next()"));
        assert!(has_side_effects("items.remove(0)"));
        assert!(has_side_effects("count++"));
        assert!(has_side_effects("--count"));
        assert!(has_side_effects("x = 1"));
        assert!(has_side_effects("x += 1"));
    }

    #[test]
    fn side_effects_ignores_pure_expressions() {
        assert!(!has_side_effects("a + b"));
        assert!(!has_side_effects("x == y"));
        assert!(!has_side_effects("\"a=b\""));
        assert!(!has_side_effects("(a + b) * 2"));
        assert!(!has_side_effects("if (ready) 1 else 0"));
        assert!(!has_side_effects("user.id"));
    }

    #[test]
    fn safe_to_inline_reports_shadowing() {
        let text = "val x = 1\nfun f() {\n    val x = 2\n    println(x)\n}\n";
        let error = safe_to_inline(text, "x").expect_err("shadowed");
        assert!(error.contains("shadow"), "{error}");
    }

    #[test]
    fn safe_to_inline_reports_duplicated_side_effects() {
        let text = "val x = next()\nprintln(x)\nprintln(x)\n";
        let error = safe_to_inline(text, "x").expect_err("side effects");
        assert!(error.contains("side effect"), "{error}");
    }

    #[test]
    fn safe_to_inline_allows_single_use_of_side_effect() {
        assert_eq!(safe_to_inline("val x = next()\nprintln(x)\n", "x"), Ok(()));
    }

    #[test]
    fn safe_to_inline_allows_pure_expression() {
        assert_eq!(
            safe_to_inline("val x = a + b\nprintln(x)\nprintln(x)\n", "x"),
            Ok(())
        );
    }

    #[test]
    fn safe_to_inline_rejects_missing_declaration_or_unsafe_rewrite() {
        assert!(safe_to_inline("println(x)\n", "x").is_err());
        assert!(safe_to_inline("var x = 1\nprintln(x)\n", "x").is_err());
        assert!(safe_to_inline("val x = 1\n", "x").is_err());
    }

    #[test]
    fn multiline_initializer_is_refused() {
        let text = "val x = foo(\n    1,\n)\nprintln(x)\n";
        assert!(inline(text, "x").is_none());
        assert!(!is_safe(text, "x"));
        assert_eq!(declaration_line(text, "x"), None);
    }

    #[test]
    fn trailing_comment_is_not_part_of_the_initializer() {
        let text = "val x = 1 // note\nprintln(x)\n";
        let result = inline(text, "x").expect("safe inline");
        assert_eq!(result.text, "println(1)\n");
        assert_eq!(result.inlined, "1");
    }

    #[test]
    fn dangling_operator_is_refused() {
        assert!(inline("val x = a +\nprintln(x)\n", "x").is_none());
        assert!(inline("val x = a &&\nprintln(x)\n", "x").is_none());
    }

    #[test]
    fn unterminated_string_is_refused() {
        assert!(inline("val x = \"abc\nprintln(x)\n", "x").is_none());
        assert!(inline("val x = a /* open\nprintln(x)\n", "x").is_none());
    }

    #[test]
    fn semicolon_statement_is_refused() {
        assert!(inline("val x = 1; doSomething()\nprintln(x)\n", "x").is_none());
    }

    #[test]
    fn balanced_multiline_shapes_on_one_line_still_inline() {
        let text = "val x = listOf(1, 2) /* kept */\nprintln(x)\n";
        let result = inline(text, "x").expect("safe inline");
        assert_eq!(result.inlined, "(listOf(1, 2))");
        assert_eq!(result.text, "println((listOf(1, 2)))\n");
    }
}
