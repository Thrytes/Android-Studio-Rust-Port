//! Change Signature: edit a method's parameters and preview the affected calls.
//!
//! Android Studio's Change Signature refactoring edits one declaration and then
//! rewrites every call site. A full implementation resolves symbols; this module
//! keeps the text half: parse a parameter list, apply a structural change, and
//! show each call line before and after. Kotlin writes `name: Type` while Java
//! writes `Type name`, and only Kotlin parameters can carry a default.
//!
//! Overloads are separated by arity and literal types: [`declaration_params`]
//! reads a declaration header, [`call_matches`] checks an argument count
//! against its defaults, and [`preview_calls_safe`] with [`skipped`] splits
//! same-name call sites into the ones that fit the selected declaration and the
//! unrelated ones. A call that passes a literal of the wrong type, or uses
//! named arguments (which cannot be bound positionally), is treated as another
//! overload and left untouched.

/// One method parameter: its `name`, its `ty` (generics kept verbatim) and an
/// optional Kotlin default expression.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Param {
    pub name: String,
    pub ty: String,
    pub default: Option<String>,
}

/// Structural edit to a parameter list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Change {
    /// Insert the parameter at the index, clamped to the end of the list.
    Add(Param, usize),
    /// Delete the parameter at the index; out of range is a no-op.
    Remove(usize),
    /// Move the parameter at the first index to the second, both clamped.
    Reorder(usize, usize),
}

/// One call site rewritten by a [`Change`]: the original line and its preview.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CallPreview {
    pub path: String,
    pub line: usize,
    pub before: String,
    pub after: String,
    /// Why the site is listed but not rewritten; `None` for a real edit.
    pub skipped: Option<String>,
}

/// One same-name call site left alone by [`preview_calls_safe`], with why.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SkippedCall {
    pub path: String,
    pub line: usize,
    pub before: String,
    pub reason: String,
}

/// Split `text` on top-level commas.
///
/// A comma inside `<...>` generics, `(...)` function types or a string literal
/// belongs to one parameter, so a plain `split(',')` would tear
/// `Map<String, Int>` and `(Int, String) -> Unit` apart.
fn split_top_level(text: &str) -> Vec<String> {
    let mut parts = Vec::new();
    let mut current = String::new();
    let mut angle = 0usize;
    let mut paren = 0usize;
    let mut bracket = 0usize;
    let mut quote: Option<char> = None;
    let mut escaped = false;
    let mut previous = '\0';

    for ch in text.chars() {
        if let Some(q) = quote {
            current.push(ch);
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == q {
                quote = None;
            }
            previous = ch;
            continue;
        }
        match ch {
            '"' | '\'' => {
                quote = Some(ch);
                current.push(ch);
            }
            '<' => {
                angle += 1;
                current.push(ch);
            }
            '>' => {
                // `->` is an arrow in a function type, not a generic close.
                if previous != '-' {
                    angle = angle.saturating_sub(1);
                }
                current.push(ch);
            }
            '(' => {
                paren += 1;
                current.push(ch);
            }
            ')' => {
                paren = paren.saturating_sub(1);
                current.push(ch);
            }
            '[' => {
                bracket += 1;
                current.push(ch);
            }
            ']' => {
                bracket = bracket.saturating_sub(1);
                current.push(ch);
            }
            ',' if angle == 0 && paren == 0 && bracket == 0 => {
                parts.push(current.trim().to_string());
                current.clear();
            }
            _ => current.push(ch),
        }
        previous = ch;
    }
    parts.push(current.trim().to_string());
    parts
}

/// Byte index of the first `target` outside generics, parentheses, brackets
/// and string literals.
fn find_top_level(text: &str, target: char) -> Option<usize> {
    let mut angle = 0usize;
    let mut paren = 0usize;
    let mut bracket = 0usize;
    let mut quote: Option<char> = None;
    let mut escaped = false;
    let mut previous = '\0';

    for (index, ch) in text.char_indices() {
        if let Some(q) = quote {
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == q {
                quote = None;
            }
            previous = ch;
            continue;
        }
        if ch == target && angle == 0 && paren == 0 && bracket == 0 {
            return Some(index);
        }
        match ch {
            '"' | '\'' => quote = Some(ch),
            '<' => angle += 1,
            '>' => {
                if previous != '-' {
                    angle = angle.saturating_sub(1);
                }
            }
            '(' => paren += 1,
            ')' => paren = paren.saturating_sub(1),
            '[' => bracket += 1,
            ']' => bracket = bracket.saturating_sub(1),
            _ => {}
        }
        previous = ch;
    }
    None
}

/// Parse the text between a declaration's parentheses into parameters.
///
/// Each top-level part is classified by its own syntax: a `name: Type` marker
/// means Kotlin (and allows a trailing `= default`), otherwise the last word is
/// the Java parameter name and everything before it is the type.
pub fn parse_params(signature: &str) -> Vec<Param> {
    let mut params = Vec::new();
    for part in split_top_level(signature) {
        if part.is_empty() {
            continue;
        }
        // A top-level `=` is a Kotlin default; `=` inside annotation
        // parentheses is not top level and stays part of the declaration.
        let (declaration, default) = match find_top_level(&part, '=') {
            Some(index) => (
                part[..index].trim(),
                Some(part[index + 1..].trim().to_string()),
            ),
            None => (part.as_str(), None),
        };
        if let Some(colon) = find_top_level(declaration, ':') {
            params.push(Param {
                name: declaration[..colon].trim().to_string(),
                ty: declaration[colon + 1..].trim().to_string(),
                default,
            });
        } else {
            // Java: the last word is the name, so generics containing spaces
            // (`Map<String, Int> map`) stay in the type.
            let mut words = declaration.rsplitn(2, char::is_whitespace);
            let name = words.next().unwrap_or("").trim().to_string();
            let ty = words.next().unwrap_or("").trim().to_string();
            // Java has no parameter defaults.
            params.push(Param {
                name,
                ty,
                default: None,
            });
        }
    }
    params
}

/// Apply a structural change, returning the new parameter list.
///
/// Indices are clamped rather than rejected so a preview requested from a
/// stale list still shows the closest sensible result.
pub fn apply_params(params: &[Param], change: &Change) -> Vec<Param> {
    let mut out = params.to_vec();
    match change {
        Change::Add(param, index) => {
            let at = (*index).min(out.len());
            out.insert(at, param.clone());
        }
        Change::Remove(index) => {
            if *index < out.len() {
                out.remove(*index);
            }
        }
        Change::Reorder(from, to) => {
            if *from < out.len() {
                let param = out.remove(*from);
                let at = (*to).min(out.len());
                out.insert(at, param);
            }
        }
    }
    out
}

/// Whether the parameter text is Kotlin-style (`name: Type`).
///
/// The `name:` marker separates the two grammars. An empty list defaults to
/// Kotlin because only Kotlin can express a default value.
fn signature_is_kotlin(signature: &str) -> bool {
    if signature.trim().is_empty() {
        return true;
    }
    split_top_level(signature)
        .iter()
        .any(|part| find_top_level(part, ':').is_some())
}

/// Format one parameter back into source text.
fn format_param(param: &Param, kotlin: bool) -> String {
    if kotlin {
        let mut text = if param.ty.is_empty() {
            param.name.clone()
        } else {
            format!("{}: {}", param.name, param.ty)
        };
        if let Some(default) = &param.default {
            text.push_str(" = ");
            text.push_str(default);
        }
        text
    } else if param.ty.is_empty() {
        param.name.clone()
    } else {
        format!("{} {}", param.ty, param.name)
    }
}

/// Rewrite a declaration's parameter text, keeping its Kotlin/Java style.
pub fn rewrite_signature(signature: &str, change: &Change) -> String {
    let params = apply_params(&parse_params(signature), change);
    let kotlin = signature_is_kotlin(signature);
    params
        .iter()
        .map(|param| format_param(param, kotlin))
        .collect::<Vec<_>>()
        .join(", ")
}

/// Byte offset of a `method(` occurrence whose name is a whole identifier.
fn call_start(line: &str, method: &str) -> Option<usize> {
    for (start, _) in line.match_indices(method) {
        let before = line[..start].chars().next_back();
        if before.map_or(false, |ch| ch.is_alphanumeric() || ch == '_') {
            // `mygreet(` is not a call to `greet`.
            continue;
        }
        if line[start + method.len()..].starts_with('(') {
            return Some(start);
        }
    }
    None
}

/// Whether the occurrence is the declaration, not a call.
///
/// `fun foo(...)`, `void foo(...)` and `type foo(...)` declare even when
/// modifiers precede them; a call never has one of those words right before
/// the method name.
fn is_declaration(line: &str, method_start: usize) -> bool {
    let previous_word = line[..method_start]
        .split_whitespace()
        .next_back()
        .unwrap_or("");
    matches!(previous_word, "fun" | "void" | "type") || previous_word.starts_with("fun<")
}

/// Byte offset of the `)` matching the `(` at `open`, skipping string literals.
fn matching_paren(line: &str, open: usize) -> Option<usize> {
    let mut depth = 0usize;
    let mut quote: Option<char> = None;
    let mut escaped = false;
    for (offset, ch) in line[open..].char_indices() {
        if let Some(q) = quote {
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
            '"' | '\'' => quote = Some(ch),
            '(' => depth += 1,
            ')' => {
                depth -= 1;
                if depth == 0 {
                    return Some(open + offset);
                }
            }
            _ => {}
        }
    }
    None
}

/// Arguments between a call's parentheses, with nested calls kept together.
fn split_args(text: &str) -> Vec<String> {
    if text.trim().is_empty() {
        return Vec::new();
    }
    split_top_level(text)
        .into_iter()
        .filter(|part| !part.is_empty())
        .collect()
}

/// Coarse type of a literal argument, or `None` for an arbitrary expression.
///
/// Only literals carry a type in plain text; an identifier or a call is left
/// unknown and therefore treated as compatible with every parameter.
fn literal_type(expr: &str) -> Option<&'static str> {
    let text = expr.trim();
    if text.len() >= 2 && text.starts_with('"') && text.ends_with('"') {
        return Some("String");
    }
    if text.len() >= 3 && text.starts_with('\'') && text.ends_with('\'') {
        return Some("Char");
    }
    match text {
        "true" | "false" => return Some("Boolean"),
        "null" => return Some("Null"),
        _ => {}
    }
    let body = text
        .strip_prefix('-')
        .or_else(|| text.strip_prefix('+'))
        .unwrap_or(text);
    if !body.starts_with(|ch: char| ch.is_ascii_digit()) {
        return None;
    }
    // A numeric literal is digits with separators, an optional fraction or
    // exponent, and at most one type suffix. Anything else (`1.toString()`)
    // is an expression, not a literal.
    let mut has_dot = false;
    let mut has_exp = false;
    let mut suffix = None;
    for (index, ch) in body.char_indices() {
        match ch {
            '0'..='9' | '_' => {}
            '.' if !has_dot && !has_exp => has_dot = true,
            'e' | 'E' if !has_exp && index > 0 => has_exp = true,
            '+' | '-' if has_exp => {}
            'L' | 'l' | 'F' | 'f' | 'D' | 'd' if index + 1 == body.len() => suffix = Some(ch),
            _ => return None,
        }
    }
    Some(match suffix {
        Some('L') | Some('l') => "Long",
        Some('F') | Some('f') => "Float",
        Some('D') | Some('d') => "Double",
        _ if has_dot || has_exp => "Double",
        _ => "Int",
    })
}

/// Base type name of a parameter type, without nullability, generics or a
/// package prefix: `Map<String, Int>?` becomes `map`.
fn type_family(ty: &str) -> String {
    let mut base = ty.trim().trim_end_matches('?');
    if let Some(index) = base.find('<') {
        base = &base[..index];
    }
    let base = base.trim_end_matches("[]").trim();
    base.rsplit('.')
        .next()
        .unwrap_or(base)
        .trim()
        .to_ascii_lowercase()
}

/// Canonical family of a built-in type name, `None` for user types.
///
/// Kotlin and Java spell the same type differently (`Int`/`int`,
/// `Boolean`/`boolean`), so both sides are compared through this table.
fn canonical_family(name: &str) -> Option<&'static str> {
    match name {
        "int" | "integer" => Some("int"),
        "long" => Some("long"),
        "short" => Some("short"),
        "byte" => Some("byte"),
        "double" => Some("double"),
        "float" => Some("float"),
        "boolean" | "bool" => Some("boolean"),
        "string" => Some("string"),
        "char" | "character" => Some("char"),
        "unit" | "void" => Some("unit"),
        _ => None,
    }
}

/// Whether a literal argument can be passed to a parameter of type `param_ty`.
///
/// Unknown expressions and user-defined types stay compatible: without type
/// resolution a false negative would silently drop a real call site.
fn arg_compatible(arg: &str, param_ty: &str) -> bool {
    let Some(actual) = literal_type(arg) else {
        return true;
    };
    let Some(expected) = canonical_family(&type_family(param_ty)) else {
        return true;
    };
    let actual = actual.to_ascii_lowercase();
    if actual == "null" {
        // `null` fits references and boxed types, never primitives.
        return !matches!(
            expected,
            "int" | "long" | "short" | "byte" | "double" | "float" | "boolean" | "char" | "unit"
        );
    }
    match canonical_family(&actual) {
        Some(actual) => actual == expected,
        None => true,
    }
}

/// Whether any argument is a `name = value` named argument.
///
/// Named arguments cannot be bound positionally, so such a call is left alone
/// instead of being rewritten with its values in the wrong slots.
fn has_named_args(args: &[String]) -> bool {
    args.iter().any(|arg| {
        let Some(index) = find_top_level(arg, '=') else {
            return false;
        };
        let name = arg[..index].trim();
        let value = arg[index + 1..].trim_start();
        !name.is_empty()
            && name.chars().all(|ch| ch.is_alphanumeric() || ch == '_')
            && !value.starts_with('=')
    })
}

/// Why a call's arguments do not fit a declaration, or `None` when they do.
fn mismatch_reason(args: &[String], params: &[Param]) -> Option<String> {
    let (required, max) = arity(params);
    if args.len() < required || args.len() > max {
        return Some(format!(
            "argument count {} does not fit {}..={}",
            args.len(),
            required,
            max
        ));
    }
    if has_named_args(args) {
        return Some("named arguments cannot be bound positionally".to_string());
    }
    for (index, arg) in args.iter().enumerate() {
        let Some(param) = params.get(index) else {
            break;
        };
        if !arg_compatible(arg, &param.ty) {
            return Some(format!(
                "argument {} is not compatible with parameter `{}: {}`",
                index + 1,
                param.name,
                param.ty
            ));
        }
    }
    None
}

/// Whether a call's arguments fit a declaration by count, defaults and
/// literal types.
fn call_args_match(args: &[String], params: &[Param]) -> bool {
    mismatch_reason(args, params).is_none()
}

/// Apply the same structural change to call arguments.
///
/// There is no type information at a call site, so an added parameter is
/// spelled with its default when it has one and with its name otherwise.
fn apply_args(args: &[String], change: &Change) -> Vec<String> {
    let mut out = args.to_vec();
    match change {
        Change::Add(param, index) => {
            let value = param
                .default
                .clone()
                .unwrap_or_else(|| param.name.clone());
            let at = (*index).min(out.len());
            out.insert(at, value);
        }
        Change::Remove(index) => {
            if *index < out.len() {
                out.remove(*index);
            }
        }
        Change::Reorder(from, to) => {
            if *from < out.len() {
                let value = out.remove(*from);
                let at = (*to).min(out.len());
                out.insert(at, value);
            }
        }
    }
    out
}

/// Rewrite a call's arguments with the declaration's parameters in hand.
///
/// Explicit arguments bind to the leading parameters; parameters a call omits
/// keep their defaults. The change is applied to those bindings, so moving or
/// removing a parameter the call never passed still rewrites the call
/// correctly: a value is materialised only when a later explicit argument
/// would otherwise shift under it, and a value that stays implicit is dropped
/// again so the call keeps relying on the default.
fn apply_args_bound(args: &[String], params: &[Param], change: &Change) -> Vec<String> {
    let bound: Vec<(String, bool)> = params
        .iter()
        .enumerate()
        .map(|(index, param)| match args.get(index) {
            Some(arg) => (arg.clone(), true),
            None => (
                param.default.clone().unwrap_or_else(|| param.name.clone()),
                false,
            ),
        })
        .collect();
    // Each slot remembers the parameter it came from so the binding travels
    // with the parameter through the change.
    let mut slots: Vec<(Param, Option<usize>)> = params
        .iter()
        .cloned()
        .zip(0..params.len())
        .map(|(param, index)| (param, Some(index)))
        .collect();
    match change {
        Change::Add(param, index) => {
            let at = (*index).min(slots.len());
            slots.insert(at, (param.clone(), None));
        }
        Change::Remove(index) => {
            if *index < slots.len() {
                slots.remove(*index);
            }
        }
        Change::Reorder(from, to) => {
            if *from < slots.len() {
                let slot = slots.remove(*from);
                let at = (*to).min(slots.len());
                slots.insert(at, slot);
            }
        }
    }
    let mut out: Vec<(String, bool)> = slots
        .iter()
        .map(|(param, old)| match old {
            Some(index) => bound[*index].clone(),
            None => (
                param.default.clone().unwrap_or_else(|| param.name.clone()),
                true,
            ),
        })
        .collect();
    // A trailing value that is still the parameter's default stays implicit.
    while let Some((value, explicit)) = out.last() {
        let index = out.len() - 1;
        if *explicit || slots[index].0.default.as_deref() != Some(value.as_str()) {
            break;
        }
        out.pop();
    }
    out.into_iter().map(|(value, _)| value).collect()
}

/// Preview every call to `method` with `change` applied.
///
/// Lines are scanned as text: a line containing `method(` is a candidate, the
/// declaration is skipped, and the arguments between the matching parentheses
/// are rewritten. Results are sorted by `(path, line)` so the preview list is
/// stable regardless of the order files were supplied in.
pub fn preview_calls(
    files: &[(String, &str)],
    method: &str,
    change: &Change,
) -> Vec<CallPreview> {
    preview_matching(files, method, change, "", None)
}

/// Shared line scan behind [`preview_calls`] and [`preview_calls_safe`].
///
/// `skip_line` is a declaration line that must never be previewed. With
/// `params` the arguments are additionally checked against the declaration
/// (types, defaults, named arguments) and rewritten with default awareness;
/// without it every same-name call is taken at face value.
fn preview_matching(
    files: &[(String, &str)],
    method: &str,
    change: &Change,
    skip_line: &str,
    params: Option<&[Param]>,
) -> Vec<CallPreview> {
    let mut previews = Vec::new();
    if method.is_empty() {
        return previews;
    }
    for (path, text) in files {
        for (index, line) in text.lines().enumerate() {
            if !skip_line.is_empty() && line.trim() == skip_line {
                continue;
            }
            let Some(start) = call_start(line, method) else {
                continue;
            };
            if is_declaration(line, start) {
                continue;
            }
            let open = start + method.len();
            let Some(close) = matching_paren(line, open) else {
                continue;
            };
            let args = split_args(&line[open + 1..close]);
            if let Some(params) = params {
                if !call_args_match(&args, params) {
                    continue;
                }
            }
            let rewritten = match params {
                Some(params) => apply_args_bound(&args, params, change),
                None => apply_args(&args, change),
            };
            let after = format!(
                "{}({}){}",
                &line[..open],
                rewritten.join(", "),
                &line[close + 1..]
            );
            previews.push(CallPreview {
                path: path.clone(),
                line: index + 1,
                before: line.to_string(),
                after,
                skipped: None,
            });
        }
    }
    previews.sort_by(|a, b| a.path.cmp(&b.path).then(a.line.cmp(&b.line)));
    previews
}

/// Parse the parameter list of a declaration line.
///
/// The declaration's parentheses are the first group whose closing `)` is
/// followed by a body, a return type, a `where`/`throws` clause, a comment, a
/// terminator or the end of the line. Annotation arguments, control statements
/// and call expressions are rejected on the way, so
/// `@Suppress("x") fun greet(a: Int) {` parses `a` while `val x = greet(1)`
/// parses nothing. Returns `None` when the line has no parameter list.
pub fn declaration_params(decl_line: &str) -> Option<Vec<Param>> {
    for open in open_parens(decl_line) {
        let Some(close) = matching_paren(decl_line, open) else {
            continue;
        };
        let name = identifier_before(decl_line, open);
        if name.is_empty() || is_statement_keyword(name) {
            continue;
        }
        if !prefix_allows_declaration(&decl_line[..open - name.len()]) {
            continue;
        }
        let inside = &decl_line[open + 1..close];
        if !looks_like_params(inside) {
            continue;
        }
        if inside.trim().is_empty() && decl_line[..open - name.len()].trim().is_empty() {
            // `greet()` alone is a call, not a declaration.
            continue;
        }
        let tail = decl_line[close + 1..].trim_start();
        let declared = tail.is_empty()
            || tail.starts_with('{')
            || tail.starts_with('=')
            || tail.starts_with(':')
            || tail.starts_with(';')
            || tail.starts_with("//")
            || tail.starts_with("/*")
            || tail.starts_with("where")
            || tail.starts_with("throws");
        if declared {
            return Some(parse_params(inside));
        }
    }
    None
}

/// Resolve a method's declaration header as `(path, line, header)`.
///
/// When `near` names a file and line (the caret), the declaration in that file
/// closest to the line wins, so two overloads in one file resolve to the one
/// being edited. Without a usable hint the first declaration in file order is
/// returned. The header is trimmed and can be passed to
/// [`preview_calls_safe`] or [`skipped_with_reasons`].
pub fn find_declaration(
    files: &[(String, &str)],
    method: &str,
    near: Option<(&str, usize)>,
) -> Option<(String, usize, String)> {
    if method.is_empty() {
        return None;
    }
    let mut declarations = Vec::new();
    for (path, text) in files {
        for (index, line) in text.lines().enumerate() {
            let Some(start) = call_start(line, method) else {
                continue;
            };
            if !is_declaration(line, start) || declaration_params(line).is_none() {
                continue;
            }
            declarations.push((path.clone(), index + 1, line.trim().to_string()));
        }
    }
    if let Some((path, line)) = near {
        let mut best: Option<&(String, usize, String)> = None;
        let mut best_distance = usize::MAX;
        for declaration in &declarations {
            if declaration.0 != path {
                continue;
            }
            let distance = declaration.1.abs_diff(line);
            if distance < best_distance {
                best_distance = distance;
                best = Some(declaration);
            }
        }
        if let Some(declaration) = best {
            return Some(declaration.clone());
        }
    }
    declarations.into_iter().next()
}

/// The argument range a parameter list accepts: one argument per required
/// parameter at the minimum and one per parameter at the maximum, because a
/// call may omit parameters that have defaults.
fn arity(params: &[Param]) -> (usize, usize) {
    let required = params
        .iter()
        .filter(|param| param.default.is_none())
        .count();
    (required, params.len())
}

/// Whether a call's argument count fits a declaration's parameters.
///
/// The count must be between the number of required parameters and the total,
/// so a call that relies on defaults still matches and one with too many
/// arguments does not.
pub fn call_matches(call: &str, params: &[Param]) -> bool {
    let (required, max) = arity(params);
    let Some(open) = open_parens(call).first().copied() else {
        return required == 0;
    };
    let Some(close) = matching_paren(call, open) else {
        return false;
    };
    let count = split_args(&call[open + 1..close]).len();
    count >= required && count <= max
}

/// Preview only the calls that fit `declaration`.
///
/// The declaration is parsed with [`declaration_params`] and a same-name call
/// is kept only when its argument count fits the parameters and every literal
/// argument type is compatible, so an unrelated same-name method (another
/// overload) is not rewritten. Calls with named arguments are skipped because
/// they cannot be bound positionally. Defaults are respected: a call may omit
/// trailing defaulted parameters, and a rewrite that moves a parameter across
/// an omitted default materialises the value it used to get implicitly. The
/// declaration line itself is never previewed. A declaration without a
/// parsable parameter list is treated as taking no parameters, which keeps the
/// preview conservative.
pub fn preview_calls_safe(
    files: &[(String, &str)],
    method: &str,
    declaration: &str,
    change: &Change,
) -> Vec<CallPreview> {
    let params = declaration_params(declaration).unwrap_or_default();
    preview_matching(files, method, change, declaration.trim(), Some(&params))
}

/// Same-name call sites that [`preview_calls_safe`] would skip, as
/// `(path, line)` pairs sorted by path and line.
///
/// A call is skipped when its argument count does not fit the declaration's
/// parameters, a literal argument type conflicts, or it uses named arguments:
/// another overload, or an unrelated method that happens to share the name.
/// Declaration lines are not reported, and an unparsable declaration is
/// treated as taking no parameters. Use [`skipped_with_reasons`] when the
/// preview needs to explain each skip.
pub fn skipped(
    files: &[(String, &str)],
    method: &str,
    declaration: &str,
) -> Vec<(String, usize)> {
    skipped_with_reasons(files, method, declaration)
        .into_iter()
        .map(|site| (site.path, site.line))
        .collect()
}

/// Same-name call sites that [`preview_calls_safe`] would skip, each with the
/// line and a reason, sorted by path and line.
pub fn skipped_with_reasons(
    files: &[(String, &str)],
    method: &str,
    declaration: &str,
) -> Vec<SkippedCall> {
    let params = declaration_params(declaration).unwrap_or_default();
    let declared = declaration.trim();
    let mut out = Vec::new();
    if method.is_empty() {
        return out;
    }
    for (path, text) in files {
        for (index, line) in text.lines().enumerate() {
            if !declared.is_empty() && line.trim() == declared {
                continue;
            }
            let Some(start) = call_start(line, method) else {
                continue;
            };
            if is_declaration(line, start) {
                continue;
            }
            let open = start + method.len();
            let Some(close) = matching_paren(line, open) else {
                continue;
            };
            let args = split_args(&line[open + 1..close]);
            if let Some(reason) = mismatch_reason(&args, &params) {
                out.push(SkippedCall {
                    path: path.clone(),
                    line: index + 1,
                    before: line.to_string(),
                    reason,
                });
            }
        }
    }
    out.sort_by(|a, b| a.path.cmp(&b.path).then(a.line.cmp(&b.line)));
    out
}

/// Byte offsets of every `(` outside a string literal, in source order.
fn open_parens(line: &str) -> Vec<usize> {
    let mut positions = Vec::new();
    let mut quote: Option<char> = None;
    let mut escaped = false;
    for (index, ch) in line.char_indices() {
        if let Some(q) = quote {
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
            '"' | '\'' => quote = Some(ch),
            '(' => positions.push(index),
            _ => {}
        }
    }
    positions
}

/// The identifier ending at `end`, or `""` when the text before it is not one.
fn identifier_before(line: &str, end: usize) -> &str {
    let prefix = &line[..end];
    let start = prefix
        .char_indices()
        .rev()
        .find(|(_, ch)| !(ch.is_alphanumeric() || *ch == '_'))
        .map_or(0, |(index, ch)| index + ch.len_utf8());
    &prefix[start..]
}

/// Words that open a statement or expression, never a declaration.
fn is_statement_keyword(word: &str) -> bool {
    matches!(
        word,
        "if" | "while" | "when" | "for" | "switch" | "catch" | "return" | "else" | "do" | "try"
    )
}

/// Whether the text before a candidate name can precede a declaration.
///
/// A receiver dot, an assignment, an operator or a colon means the
/// parenthesis belongs to a call or an expression, and a statement keyword
/// means it belongs to a control statement.
fn prefix_allows_declaration(prefix: &str) -> bool {
    let trimmed = prefix.trim_end();
    if matches!(
        trimmed.chars().next_back(),
        Some('.') | Some('=')
            | Some('(')
            | Some(',')
            | Some('!')
            | Some('+')
            | Some('-')
            | Some('*')
            | Some('/')
            | Some('&')
            | Some('|')
            | Some('?')
            | Some(':')
    ) {
        return false;
    }
    let last_word = trimmed.split_whitespace().next_back().unwrap_or("");
    !matches!(
        last_word,
        "return" | "throw" | "yield" | "in" | "is" | "else" | "case"
    )
}

/// Whether parameter text reads like a declaration (`name: Type`, `Type name`)
/// instead of bare call arguments.
fn looks_like_params(text: &str) -> bool {
    split_top_level(text).iter().all(|part| {
        part.is_empty()
            || find_top_level(part, ':').is_some()
            || part.split_whitespace().count() > 1
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn param(name: &str, ty: &str) -> Param {
        Param {
            name: name.to_string(),
            ty: ty.to_string(),
            default: None,
        }
    }

    fn names(params: &[Param]) -> Vec<&str> {
        params.iter().map(|p| p.name.as_str()).collect()
    }

    #[test]
    fn parses_kotlin_params_with_default() {
        let params = parse_params("a: Int, b: String = \"x\"");
        assert_eq!(
            params,
            vec![
                Param {
                    name: "a".to_string(),
                    ty: "Int".to_string(),
                    default: None,
                },
                Param {
                    name: "b".to_string(),
                    ty: "String".to_string(),
                    default: Some("\"x\"".to_string()),
                },
            ]
        );
    }

    #[test]
    fn parses_java_params() {
        let params = parse_params("int a, String b");
        assert_eq!(params, vec![param("a", "int"), param("b", "String")]);
    }

    #[test]
    fn splits_only_top_level_commas() {
        let params = parse_params("map: Map<String, List<Int>>, fn: (Int, String) -> Unit");
        assert_eq!(params.len(), 2);
        assert_eq!(params[0].ty, "Map<String, List<Int>>");
        assert_eq!(params[1].ty, "(Int, String) -> Unit");

        // Java generics keep their comma too.
        let java = parse_params("Map<String, Integer> map");
        assert_eq!(java, vec![param("map", "Map<String, Integer>")]);
    }

    #[test]
    fn adds_a_param_at_an_index() {
        let params = parse_params("a: Int, b: String");
        let changed = apply_params(&params, &Change::Add(param("c", "Long"), 1));
        assert_eq!(names(&changed), vec!["a", "c", "b"]);
    }

    #[test]
    fn removes_a_param() {
        let params = parse_params("a: Int, b: String, c: Long");
        let changed = apply_params(&params, &Change::Remove(1));
        assert_eq!(names(&changed), vec!["a", "c"]);
    }

    #[test]
    fn reorders_a_param() {
        let params = parse_params("a: Int, b: String, c: Long");
        let changed = apply_params(&params, &Change::Reorder(0, 2));
        assert_eq!(names(&changed), vec!["b", "c", "a"]);
        let back = apply_params(&changed, &Change::Reorder(2, 0));
        assert_eq!(names(&back), vec!["a", "b", "c"]);
    }

    #[test]
    fn clamps_out_of_range_indices() {
        let params = parse_params("a: Int");
        let added = apply_params(&params, &Change::Add(param("z", "Unit"), 99));
        assert_eq!(names(&added), vec!["a", "z"]);
        assert_eq!(apply_params(&params, &Change::Remove(99)), params);
        let moved = apply_params(&params, &Change::Reorder(0, 99));
        assert_eq!(names(&moved), vec!["a"]);
        assert_eq!(apply_params(&params, &Change::Reorder(99, 0)), params);

        // An empty list has nothing to clamp against.
        let empty = apply_params(&[], &Change::Add(param("first", "Int"), 42));
        assert_eq!(names(&empty), vec!["first"]);
    }

    #[test]
    fn rewrites_the_signature_in_the_original_style() {
        let add = Change::Add(
            Param {
                name: "c".to_string(),
                ty: "Boolean".to_string(),
                default: Some("false".to_string()),
            },
            2,
        );
        assert_eq!(
            rewrite_signature("a: Int, b: String = \"x\"", &add),
            "a: Int, b: String = \"x\", c: Boolean = false"
        );
        assert_eq!(
            rewrite_signature("int a, String b", &Change::Remove(0)),
            "String b"
        );
    }

    #[test]
    fn previews_every_call_site_sorted_by_path_and_line() {
        let files = vec![
            ("B.kt".to_string(), "fun run() {\n    greet(\"b\")\n}\n"),
            (
                "A.kt".to_string(),
                "fun greet(name: String) {\n    greet(\"a\")\n}\n",
            ),
        ];
        let change = Change::Add(
            Param {
                name: "times".to_string(),
                ty: "Int".to_string(),
                default: Some("1".to_string()),
            },
            1,
        );
        let previews = preview_calls(&files, "greet", &change);
        assert_eq!(previews.len(), 2);
        assert_eq!(previews[0].path, "A.kt");
        assert_eq!(previews[0].line, 2);
        assert_eq!(previews[0].before, "    greet(\"a\")");
        assert_eq!(previews[0].after, "    greet(\"a\", 1)");
        assert_eq!(previews[1].path, "B.kt");
        assert_eq!(previews[1].line, 2);
        assert_eq!(previews[1].after, "    greet(\"b\", 1)");
    }

    #[test]
    fn skips_declaration_lines() {
        let files = vec![(
            "A.kt".to_string(),
            "fun greet(name: String) {\n    greet(\"x\")\n}\n",
        )];
        let previews = preview_calls(&files, "greet", &Change::Remove(0));
        assert_eq!(previews.len(), 1);
        assert_eq!(previews[0].line, 2);

        let files = vec![(
            "A.java".to_string(),
            "public void greet(String name) {\n    greet(\"x\");\n}\n",
        )];
        let previews = preview_calls(&files, "greet", &Change::Remove(0));
        assert_eq!(previews.len(), 1);
        assert_eq!(previews[0].line, 2);
    }

    #[test]
    fn keeps_nested_call_parentheses_together() {
        let files = vec![("A.kt".to_string(), "val x = greet(inner(1, 2), 3)\n")];
        let previews = preview_calls(&files, "greet", &Change::Remove(1));
        assert_eq!(previews.len(), 1);
        assert_eq!(previews[0].after, "val x = greet(inner(1, 2))");
    }

    #[test]
    fn ignores_longer_identifiers_and_unclosed_calls() {
        let files = vec![("A.kt".to_string(), "mygreet(1)\ngreet(1\n")];
        let previews = preview_calls(&files, "greet", &Change::Remove(0));
        assert!(previews.is_empty());
    }

    #[test]
    fn declaration_params_reads_kotlin_and_java_headers() {
        let kotlin = declaration_params("fun greet(name: String, times: Int = 1) {").unwrap();
        assert_eq!(names(&kotlin), vec!["name", "times"]);
        assert_eq!(kotlin[1].default.as_deref(), Some("1"));

        assert_eq!(
            declaration_params("public void greet(String name) {").unwrap(),
            vec![param("name", "String")]
        );

        let generic = declaration_params("fun <T> map(items: List<T>): List<T> {").unwrap();
        assert_eq!(names(&generic), vec!["items"]);

        assert_eq!(declaration_params("fun ping()").unwrap(), Vec::new());
    }

    #[test]
    fn declaration_params_ignores_annotations_and_calls() {
        let annotated = declaration_params("@Suppress(\"unused\") fun greet(a: Int) {").unwrap();
        assert_eq!(names(&annotated), vec!["a"]);

        assert!(declaration_params("val x = greet(1)").is_none());
        assert!(declaration_params("if (ready) {").is_none());
        assert!(declaration_params("greet()").is_none());
        assert!(declaration_params("greet(").is_none());
        assert!(declaration_params("no parentheses here").is_none());
    }

    #[test]
    fn call_matches_respects_defaults_and_nesting() {
        let params = parse_params("name: String, times: Int = 1");
        assert!(call_matches("greet(\"a\")", &params));
        assert!(call_matches("greet(\"a\", 2)", &params));
        assert!(!call_matches("greet()", &params));
        assert!(!call_matches("greet(\"a\", 2, 3)", &params));

        let nested = parse_params("a: Int, b: Int");
        assert!(call_matches("greet(inner(1, 2), 3)", &nested));
        assert!(call_matches("greet(\"a,b\", 3)", &nested));
        assert!(!call_matches("greet(inner(1, 2))", &nested));
        assert!(!call_matches("greet(1)", &nested));
        assert!(call_matches("greet(1, 2)", &nested));
    }

    #[test]
    fn preview_calls_safe_skips_unrelated_overloads() {
        let files = vec![(
            "A.kt".to_string(),
            "fun greet(name: String) {\n    greet(\"a\")\n}\n\nfun greet(name: String, times: Int) {\n    greet(\"b\", 2)\n}\n",
        )];
        let previews = preview_calls_safe(
            &files,
            "greet",
            "fun greet(name: String) {",
            &Change::Remove(0),
        );
        assert_eq!(previews.len(), 1);
        assert_eq!(previews[0].line, 2);
        assert_eq!(previews[0].after, "    greet()");
    }

    #[test]
    fn preview_calls_safe_accepts_calls_that_use_defaults() {
        let files = vec![(
            "A.kt".to_string(),
            "fun greet(name: String, times: Int = 1) {\n    greet(\"a\")\n    greet(\"b\", 2)\n    greet(\"c\", 2, 3)\n}\n",
        )];
        let previews = preview_calls_safe(
            &files,
            "greet",
            "fun greet(name: String, times: Int = 1) {",
            &Change::Remove(0),
        );
        assert_eq!(previews.len(), 2);
        assert_eq!(previews[0].line, 2);
        assert_eq!(previews[1].line, 3);
    }

    #[test]
    fn preview_calls_safe_never_previews_the_declaration_line() {
        let files = vec![(
            "A.java".to_string(),
            "public String greet(int a) {\n    return greet(a);\n}\n",
        )];
        let previews = preview_calls_safe(
            &files,
            "greet",
            "public String greet(int a) {",
            &Change::Remove(0),
        );
        assert_eq!(previews.len(), 1);
        assert_eq!(previews[0].line, 2);
        assert_eq!(previews[0].after, "    return greet();");
    }

    #[test]
    fn skipped_lists_calls_to_other_overloads_sorted() {
        let files = vec![
            (
                "B.kt".to_string(),
                "fun greet(name: String) {\n    greet(\"a\")\n    greet(\"b\", 2)\n}\n",
            ),
            (
                "A.kt".to_string(),
                "fun greet(name: String, times: Int) {\n    greet(\"b\", 2)\n    greet(\"c\")\n}\n",
            ),
        ];
        assert_eq!(
            skipped(&files, "greet", "fun greet(name: String) {"),
            vec![("A.kt".to_string(), 2), ("B.kt".to_string(), 3)]
        );
    }

    #[test]
    fn skipped_keeps_calls_that_fit_defaults() {
        let files = vec![(
            "A.kt".to_string(),
            "fun greet(name: String, times: Int = 1) {\n    greet(\"a\")\n    greet(\"b\", 2)\n    greet(\"c\", 2, 3)\n}\n",
        )];
        assert_eq!(
            skipped(&files, "greet", "fun greet(name: String, times: Int = 1) {"),
            vec![("A.kt".to_string(), 4)]
        );
    }

    #[test]
    fn infers_literal_types_for_overload_matching() {
        assert_eq!(literal_type("\"x\""), Some("String"));
        assert_eq!(literal_type("'x'"), Some("Char"));
        assert_eq!(literal_type("true"), Some("Boolean"));
        assert_eq!(literal_type("null"), Some("Null"));
        assert_eq!(literal_type("42"), Some("Int"));
        assert_eq!(literal_type("-7L"), Some("Long"));
        assert_eq!(literal_type("1.5"), Some("Double"));
        assert_eq!(literal_type("2f"), Some("Float"));
        assert_eq!(literal_type("userName"), None);
        assert_eq!(literal_type("1 + 2"), None);
        assert_eq!(literal_type("1.toString()"), None);
    }

    #[test]
    fn separates_same_arity_overloads_by_literal_type() {
        let files = vec![(
            "A.kt".to_string(),
            "fun ping(value: String) {\n    ping(\"text\")\n    ping(42)\n}\n",
        )];
        let strings = preview_calls_safe(
            &files,
            "ping",
            "fun ping(value: String) {",
            &Change::Remove(0),
        );
        assert_eq!(strings.len(), 1);
        assert_eq!(strings[0].line, 2);

        let ints =
            preview_calls_safe(&files, "ping", "fun ping(value: Int) {", &Change::Remove(0));
        assert_eq!(ints.len(), 1);
        assert_eq!(ints[0].line, 3);

        assert_eq!(
            skipped(&files, "ping", "fun ping(value: String) {"),
            vec![("A.kt".to_string(), 3)]
        );
    }

    #[test]
    fn keeps_calls_with_unknown_expression_types() {
        let files = vec![(
            "A.kt".to_string(),
            "fun ping(value: String) {\n    ping(userName)\n    ping(load())\n}\n",
        )];
        let previews = preview_calls_safe(
            &files,
            "ping",
            "fun ping(value: String) {",
            &Change::Remove(0),
        );
        assert_eq!(previews.len(), 2);
        assert!(skipped(&files, "ping", "fun ping(value: String) {").is_empty());
    }

    #[test]
    fn matches_java_and_kotlin_primitive_spellings() {
        let java = vec![(
            "A.java".to_string(),
            "public void ping(int n) {\n    ping(1);\n}\n",
        )];
        assert_eq!(
            preview_calls_safe(&java, "ping", "public void ping(int n) {", &Change::Remove(0)).len(),
            1
        );
        let kotlin = vec![(
            "A.kt".to_string(),
            "fun ping(n: Int) {\n    ping(1)\n}\n",
        )];
        assert_eq!(
            preview_calls_safe(&kotlin, "ping", "fun ping(n: Int) {", &Change::Remove(0)).len(),
            1
        );
    }

    #[test]
    fn null_matches_references_but_not_primitives() {
        let references = vec![(
            "A.java".to_string(),
            "public void put(String value) {\n    put(null);\n}\n",
        )];
        assert_eq!(
            preview_calls_safe(
                &references,
                "put",
                "public void put(String value) {",
                &Change::Remove(0)
            )
            .len(),
            1
        );
        let primitive = vec![(
            "A.java".to_string(),
            "public void put(int value) {\n    put(null);\n}\n",
        )];
        assert!(preview_calls_safe(
            &primitive,
            "put",
            "public void put(int value) {",
            &Change::Remove(0)
        )
        .is_empty());
        assert_eq!(
            skipped(&primitive, "put", "public void put(int value) {"),
            vec![("A.java".to_string(), 2)]
        );
    }

    #[test]
    fn skips_named_arguments_instead_of_misbinding_them() {
        let files = vec![(
            "A.kt".to_string(),
            "fun ping(a: Int, b: Int = 2) {\n    ping(b = 3)\n}\n",
        )];
        assert!(preview_calls_safe(
            &files,
            "ping",
            "fun ping(a: Int, b: Int = 2) {",
            &Change::Remove(0)
        )
        .is_empty());
        assert_eq!(
            skipped(&files, "ping", "fun ping(a: Int, b: Int = 2) {"),
            vec![("A.kt".to_string(), 2)]
        );
    }

    #[test]
    fn reorders_arguments_at_call_sites() {
        let files = vec![(
            "A.kt".to_string(),
            "fun move(a: Int, b: String) {\n    move(1, \"x\")\n}\n",
        )];
        let previews = preview_calls_safe(
            &files,
            "move",
            "fun move(a: Int, b: String) {",
            &Change::Reorder(1, 0),
        );
        assert_eq!(previews.len(), 1);
        assert_eq!(previews[0].before, "    move(1, \"x\")");
        assert_eq!(previews[0].after, "    move(\"x\", 1)");
    }

    #[test]
    fn reorder_across_an_omitted_default_materialises_it() {
        let files = vec![(
            "A.kt".to_string(),
            "fun greet(name: String, times: Int = 1) {\n    greet(\"a\")\n}\n",
        )];
        let previews = preview_calls_safe(
            &files,
            "greet",
            "fun greet(name: String, times: Int = 1) {",
            &Change::Reorder(1, 0),
        );
        assert_eq!(previews.len(), 1);
        // `times` moves before `name`, so the default it used to get
        // implicitly has to be passed explicitly to keep the meaning.
        assert_eq!(previews[0].after, "    greet(1, \"a\")");
    }

    #[test]
    fn removes_a_parameter_the_call_omitted() {
        let files = vec![(
            "A.kt".to_string(),
            "fun greet(name: String, times: Int = 1) {\n    greet(\"a\")\n}\n",
        )];
        let previews = preview_calls_safe(
            &files,
            "greet",
            "fun greet(name: String, times: Int = 1) {",
            &Change::Remove(0),
        );
        assert_eq!(previews.len(), 1);
        // `times` still gets its default implicitly.
        assert_eq!(previews[0].after, "    greet()");
    }

    #[test]
    fn adds_a_defaulted_parameter_to_a_default_using_call() {
        let files = vec![(
            "A.kt".to_string(),
            "fun greet(name: String, times: Int = 1) {\n    greet(\"a\")\n}\n",
        )];
        let change = Change::Add(
            Param {
                name: "loud".to_string(),
                ty: "Boolean".to_string(),
                default: Some("false".to_string()),
            },
            1,
        );
        let previews = preview_calls_safe(
            &files,
            "greet",
            "fun greet(name: String, times: Int = 1) {",
            &change,
        );
        assert_eq!(previews.len(), 1);
        assert_eq!(previews[0].after, "    greet(\"a\", false)");
    }

    #[test]
    fn find_declaration_prefers_the_overload_nearest_the_caret() {
        let files = vec![(
            "A.kt".to_string(),
            "fun ping(value: String) {\n    ping(\"x\")\n}\n\nfun ping(value: Int) {\n    ping(1)\n}\n",
        )];
        let first = find_declaration(&files, "ping", None).unwrap();
        assert_eq!(first.1, 1);

        let second = find_declaration(&files, "ping", Some(("A.kt", 6))).unwrap();
        assert_eq!(second.1, 5);
        assert_eq!(second.2, "fun ping(value: Int) {");

        assert!(find_declaration(&files, "missing", None).is_none());
    }

    #[test]
    fn skipped_with_reasons_explains_count_type_and_named_skips() {
        let files = vec![(
            "A.kt".to_string(),
            "fun ping(value: String) {\n    ping(\"x\")\n    ping(1)\n    ping(\"x\", 2)\n    ping(value = \"x\")\n}\n",
        )];
        let skips = skipped_with_reasons(&files, "ping", "fun ping(value: String) {");
        assert_eq!(skips.len(), 3);
        assert_eq!(skips[0].line, 3);
        assert!(skips[0].reason.contains("not compatible"));
        assert_eq!(skips[1].line, 4);
        assert!(skips[1].reason.contains("argument count"));
        assert_eq!(skips[2].line, 5);
        assert!(skips[2].reason.contains("named arguments"));
    }
}
