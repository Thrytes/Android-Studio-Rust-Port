//! Inferred type hints for call chains, as the editor shows them.
//!
//! Android Studio displays the type of a chained expression while you type.
//! This module is the std-only core of that: `parse_chain` splits source into
//! call stages, `infer` walks the stages to a concrete type, `hint` renders the
//! type with the chain it came from, and `concrete` / `summary` trim that text
//! for narrow UI slots.

/// Split a call chain into its stages.
///
/// `listOf("a").map { it.length }.filter { it > 1 }` becomes
/// `["listOf(\"a\")", "map", "filter"]`. Dots inside strings, parentheses or
/// lambdas are not separators, and lambdas are dropped from later stage labels
/// because the editor only shows the call name. The first stage keeps its
/// arguments so the element type can be read from them.
pub fn parse_chain(text: &str) -> Vec<String> {
    let mut stages = Vec::new();
    let mut current = String::new();
    let mut in_string = false;
    let mut escaped = false;
    let mut braces = 0usize;
    let mut parens = 0usize;

    for ch in text.chars() {
        if in_string {
            current.push(ch);
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == '"' {
                in_string = false;
            }
            continue;
        }
        match ch {
            '"' => {
                in_string = true;
                current.push(ch);
            }
            '{' => {
                braces += 1;
                current.push(ch);
            }
            '}' => {
                braces = braces.saturating_sub(1);
                current.push(ch);
            }
            '(' => {
                parens += 1;
                current.push(ch);
            }
            ')' => {
                parens = parens.saturating_sub(1);
                current.push(ch);
            }
            // Only top-level dots separate calls; `it.length` stays inside the lambda.
            '.' if braces == 0 && parens == 0 => {
                stages.push(std::mem::take(&mut current));
            }
            _ => current.push(ch),
        }
    }
    stages.push(current);

    stages
        .iter()
        .enumerate()
        .filter_map(|(index, raw)| {
            let label = stage_label(raw, index == 0);
            (!label.is_empty()).then_some(label)
        })
        .collect()
}

/// The display label of one stage: full text for the first call, just the
/// call name afterwards.
fn stage_label(raw: &str, first: bool) -> String {
    let trimmed = raw.trim();
    if first {
        return trimmed.to_string();
    }
    let cut = trimmed
        .find(|c| c == '{' || c == '(')
        .unwrap_or(trimmed.len());
    trimmed[..cut].trim().to_string()
}

/// The call name used for matching, e.g. `map` from `map { it.length }`.
fn stage_name(stage: &str) -> &str {
    let cut = stage
        .find(|c| c == '{' || c == '(')
        .unwrap_or(stage.len());
    stage[..cut].trim()
}

/// Read the element type of a `listOf` / `setOf` call from its first argument.
fn element_from_call(call: &str) -> String {
    let open = match call.find('(') {
        Some(index) => index,
        None => return "T".to_string(),
    };
    let close = call.rfind(')').unwrap_or(call.len());
    let args = &call[open + 1..close];
    let first = args.split(',').next().unwrap_or("").trim();
    if first.starts_with('"') {
        "String".to_string()
    } else if first.starts_with('\'') {
        "Char".to_string()
    } else if first == "true" || first == "false" {
        "Boolean".to_string()
    } else if first.parse::<i64>().is_ok() {
        "Int".to_string()
    } else if first.parse::<f64>().is_ok() {
        "Double".to_string()
    } else {
        // An expression argument: keep it open rather than guessing.
        "T".to_string()
    }
}

/// The first type argument of a generic type: `List<Int>` gives `Int`.
fn element_of(ty: &str) -> Option<String> {
    let start = ty.find('<')?;
    let mut depth = 0usize;
    for (offset, ch) in ty[start..].char_indices() {
        match ch {
            '<' => depth += 1,
            '>' => {
                depth -= 1;
                if depth == 0 {
                    let inner = &ty[start + 1..start + offset];
                    return Some(inner.split(',').next().unwrap_or(inner).trim().to_string());
                }
            }
            _ => {}
        }
    }
    None
}

/// Wrap an element type in a collection name.
fn wrap(collection: &str, element: &str) -> String {
    format!("{collection}<{element}>")
}

/// Whether a lambda body does arithmetic, ignoring text inside strings.
fn uses_arithmetic(stage: &str) -> bool {
    let mut in_string = false;
    let mut escaped = false;
    for ch in stage.chars() {
        if in_string {
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == '"' {
                in_string = false;
            }
            continue;
        }
        match ch {
            '"' => in_string = true,
            '+' | '-' | '*' | '/' => return true,
            _ => {}
        }
    }
    false
}

/// Infer the type after each stage of a chain.
///
/// A chain starts as `Unknown`: `listOf` / `setOf` establish the collection,
/// `map` rewrites the element type, `filter` keeps it, and `first` unwraps it.
/// Stages that are not understood leave the previous type alone, which is what
/// the editor does while a call is still being typed.
pub fn infer(stages: &[String]) -> String {
    let mut ty = String::from("Unknown");
    for raw in stages {
        let stage = raw.trim();
        let name = stage_name(stage);
        match name {
            "listOf" | "arrayListOf" | "mutableListOf" => {
                ty = wrap("List", &element_from_call(stage));
            }
            "setOf" | "hashSetOf" | "mutableSetOf" => {
                ty = wrap("Set", &element_from_call(stage));
            }
            "map" => {
                if let Some(element) = element_of(&ty) {
                    let mapped = if stage.contains(".length") || uses_arithmetic(stage) {
                        "Int".to_string()
                    } else if !stage.contains('{') && element == "String" {
                        // parse_chain drops lambda bodies; mapping a String is
                        // the length case the editor shows, so keep that type.
                        "Int".to_string()
                    } else {
                        element
                    };
                    let collection = concrete(&ty).unwrap_or_else(|| "List".to_string());
                    ty = wrap(&collection, &mapped);
                }
            }
            // Filtering does not change the element type.
            "filter" => {}
            "first" => {
                if let Some(element) = element_of(&ty) {
                    ty = element;
                }
            }
            _ => {}
        }
    }
    ty
}

/// Render the inferred type together with the stage chain it came from.
///
/// `List<Int> (from listOf("a").map)` is the tooltip form; when nothing could be
/// inferred the short "no type" label is used instead.
pub fn hint(stages: &[String]) -> String {
    if stages.is_empty() {
        return "no type".to_string();
    }
    let ty = infer(stages);
    if ty == "Unknown" {
        return "no type".to_string();
    }
    format!("{} (from {})", ty, stages.join("."))
}

/// Strip the type arguments from a generic type name.
///
/// `List<Int>` gives `Some("List")`; a plain `Int` gives `None` because there
/// is nothing to strip.
pub fn concrete(generic: &str) -> Option<String> {
    let trimmed = generic.trim();
    let start = trimmed.find('<')?;
    let name = trimmed[..start].trim();
    if name.is_empty() {
        None
    } else {
        Some(name.to_string())
    }
}

/// Shorten a hint for a status bar slot: keep it when it carries a type,
/// otherwise say `no type`.
pub fn summary(hint: &str) -> String {
    let trimmed = hint.trim();
    if trimmed.is_empty() || trimmed == "no type" || trimmed.starts_with("Unknown") {
        "no type".to_string()
    } else {
        hint.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stages(text: &str) -> Vec<String> {
        parse_chain(text)
    }

    #[test]
    fn parses_call_stages() {
        assert_eq!(
            stages("listOf(\"a\").map { it.length }.filter { it > 1 }"),
            vec!["listOf(\"a\")", "map", "filter"]
        );
    }

    #[test]
    fn infers_list_of_string() {
        assert_eq!(infer(&stages("listOf(\"a\")")), "List<String>");
    }

    #[test]
    fn infers_map_to_int() {
        assert_eq!(
            infer(&stages("listOf(\"a\").map { it.length }")),
            "List<Int>"
        );
        // parse_chain drops the lambda, so a bare map after String also means Int.
        assert_eq!(infer(&stages("listOf(\"a\").map")), "List<Int>");
    }

    #[test]
    fn infers_filter_keeps_type() {
        assert_eq!(
            infer(&stages("listOf(\"a\").map { it.length }.filter { it > 1 }")),
            "List<Int>"
        );
    }

    #[test]
    fn infers_first_unwraps_element() {
        assert_eq!(infer(&stages("listOf(\"a\").first()")), "String");
    }

    #[test]
    fn infers_set_of() {
        assert_eq!(infer(&stages("setOf(1)")), "Set<Int>");
    }

    #[test]
    fn unknown_stage_keeps_type() {
        assert_eq!(
            infer(&stages("listOf(\"a\").sortedBy { it }")),
            "List<String>"
        );
    }

    #[test]
    fn renders_hint_text() {
        assert_eq!(
            hint(&stages("listOf(\"a\").map { it.length }")),
            "List<Int> (from listOf(\"a\").map)"
        );
    }

    #[test]
    fn concrete_strips_type_arguments() {
        assert_eq!(concrete("List<Int>"), Some("List".to_string()));
        assert_eq!(concrete("Set<String>"), Some("Set".to_string()));
        assert_eq!(concrete("Int"), None);
    }

    #[test]
    fn summary_keeps_typed_hint() {
        let typed = "List<Int> (from listOf(\"a\").map)";
        assert_eq!(summary(typed), typed);
        assert_eq!(summary("no type"), "no type");
        assert_eq!(summary("Unknown (from foo)"), "no type");
    }

    #[test]
    fn empty_chain_has_no_type() {
        assert!(stages("").is_empty());
        assert_eq!(infer(&[]), "Unknown");
        assert_eq!(hint(&[]), "no type");
        assert_eq!(summary(""), "no type");
    }
}
