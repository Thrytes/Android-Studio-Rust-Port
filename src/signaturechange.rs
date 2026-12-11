//! Change Signature: edit a method's parameters and preview the affected calls.
//!
//! Android Studio's Change Signature refactoring edits one declaration and then
//! rewrites every call site. A full implementation resolves symbols; this module
//! keeps the text half: parse a parameter list, apply a structural change, and
//! show each call line before and after. Kotlin writes `name: Type` while Java
//! writes `Type name`, and only Kotlin parameters can carry a default.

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
    let mut previews = Vec::new();
    if method.is_empty() {
        return previews;
    }
    for (path, text) in files {
        for (index, line) in text.lines().enumerate() {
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
            let rewritten = apply_args(&args, change);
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
            });
        }
    }
    previews.sort_by(|a, b| a.path.cmp(&b.path).then(a.line.cmp(&b.line)));
    previews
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
}
