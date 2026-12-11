//! Compose preview discovery: find `@Preview` functions and describe the job.
//!
//! Foundation for the compiled Compose preview (catalog item RS-141). This
//! module only reads Kotlin source text: it locates `@Preview`-annotated
//! `@Composable` functions, parses their annotation arguments and turns them
//! into a device size, a UI mode and a one-line render plan.
//!
//! There is no renderer here yet. Nothing inflates the composable, measures it
//! or draws pixels; [`render_plan`] describes what a future render job would
//! have to do and is the only output a preview surface can consume today.

/// One parsed `@Preview` annotation.
///
/// `name` is the annotation as written (`@Preview`, `@PreviewLightDark`, ...)
/// and `params` keeps each argument as a raw `key = value` pair.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PreviewAnnotation {
    /// Annotation text without the parameter list.
    pub name: String,
    /// Arguments in source order, values kept raw (quotes included).
    pub params: Vec<(String, String)>,
}

/// Parse a line that starts with `@Preview`.
///
/// The parameter list is split on top-level commas only, so a comma inside a
/// quoted value or a nested call stays with its parameter. Values are kept raw
/// (quotes included) because `device` specs are themselves comma-separated
/// strings. Returns `None` for any line that does not start with `@Preview`.
pub fn parse_annotation(line: &str) -> Option<PreviewAnnotation> {
    let line = line.trim();
    if !line.starts_with("@Preview") {
        return None;
    }

    // The name ends at the parameter list or at trailing whitespace/comment.
    let name_end = line
        .find(|ch: char| ch == '(' || ch.is_whitespace())
        .unwrap_or(line.len());
    let name = line[..name_end].to_string();

    let mut params = Vec::new();
    if let Some(open) = line.find('(') {
        for part in split_top_level(annotation_body(&line[open + 1..])) {
            let part = part.trim();
            if part.is_empty() {
                continue;
            }
            match part.find('=') {
                Some(eq) => params.push((
                    part[..eq].trim().to_string(),
                    part[eq + 1..].trim().to_string(),
                )),
                // A bare flag is not a `key = value` pair, but dropping it
                // would silently lose information; keep it with no value.
                None => params.push((part.to_string(), String::new())),
            }
        }
    }

    Some(PreviewAnnotation { name, params })
}

/// One `@Preview` annotation bound to the composable it decorates.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PreviewTarget {
    /// Name of the annotated function.
    pub function: String,
    /// Source path exactly as the caller supplied it.
    pub path: String,
    /// 1-based line of the annotation.
    pub line: usize,
    /// The annotation that produced this target.
    pub annotation: PreviewAnnotation,
}

/// Find every preview target in `text`.
///
/// A `@Preview...` annotation is a target when `@Composable` and a
/// `fun name(` declaration appear within the next three lines. One target is
/// produced per annotation, so a function carrying two annotations yields two
/// targets. Annotations without a composable function are ignored.
pub fn targets(path: &str, text: &str) -> Vec<PreviewTarget> {
    let lines: Vec<&str> = text.lines().collect();
    let mut found = Vec::new();
    let mut index = 0;

    while index < lines.len() {
        let line = lines[index].trim();
        if !line.starts_with("@Preview") {
            index += 1;
            continue;
        }

        // Kotlin allows the argument list to wrap; join until the parentheses
        // balance so a multi-line annotation is still parsed as one unit.
        let mut annotation_text = line.to_string();
        let mut end = index;
        while open_parens(&annotation_text) > 0 && end + 1 < lines.len() {
            end += 1;
            annotation_text.push(' ');
            annotation_text.push_str(lines[end].trim());
        }

        let Some(annotation) = parse_annotation(&annotation_text) else {
            index = end + 1;
            continue;
        };

        let mut composable = false;
        let mut function = None;
        for candidate in lines.iter().skip(end + 1).take(3) {
            let candidate = candidate.trim();
            if candidate.starts_with("@Composable") {
                composable = true;
            }
            if function.is_none() {
                function = function_name(candidate);
            }
        }

        if composable {
            if let Some(function) = function {
                found.push(PreviewTarget {
                    function,
                    path: path.to_string(),
                    line: index + 1,
                    annotation,
                });
            }
        }
        index = end + 1;
    }

    found
}

/// A single line describing the render job for `target`.
///
/// The format is stable because preview tooling and tests match on it:
/// `render MainScreen (360x640) from app/src/Main.kt:12 [@Preview(showBackground = true)]`.
/// It names the job only; no rendering happens here.
pub fn render_plan(target: &PreviewTarget) -> String {
    let (width, height) = device_spec(&target.annotation);
    format!(
        "render {} ({}x{}) from {}:{} [{}]",
        target.function,
        width,
        height,
        target.path,
        target.line,
        annotation_text(&target.annotation)
    )
}

/// The preview surface size in dp.
///
/// `device = "spec:width=411dp,height=891dp"` wins when both dimensions can be
/// read from it; otherwise `widthDp`/`heightDp` override the (360, 640) phone
/// default one dimension at a time.
pub fn device_spec(annotation: &PreviewAnnotation) -> (u32, u32) {
    if let Some(size) = param(annotation, "device").and_then(spec_size) {
        return size;
    }
    let width = param(annotation, "widthDp")
        .and_then(parse_dp)
        .unwrap_or(360);
    let height = param(annotation, "heightDp")
        .and_then(parse_dp)
        .unwrap_or(640);
    (width, height)
}

/// `"night"` when the annotation asks for night mode, `"normal"` otherwise.
///
/// Any `uiMode` value mentioning night counts, so both `uiMode = "night"` and
/// framework constants such as `UI_MODE_NIGHT_YES` select the dark surface.
pub fn ui_mode(annotation: &PreviewAnnotation) -> String {
    match param(annotation, "uiMode") {
        Some(value) if unquote(value).to_ascii_lowercase().contains("night") => "night".to_string(),
        _ => "normal".to_string(),
    }
}

/// The text inside the annotation parentheses, stopping at the matching `)`.
fn annotation_body(text: &str) -> &str {
    let mut depth = 1usize;
    let mut quote: Option<char> = None;
    let mut escaped = false;

    for (index, ch) in text.char_indices() {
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
                    return &text[..index];
                }
            }
            _ => {}
        }
    }
    text
}

/// Split on commas that are not nested and not inside a quoted string.
fn split_top_level(text: &str) -> Vec<&str> {
    let mut parts = Vec::new();
    let mut start = 0;
    let mut depth = 0usize;
    let mut quote: Option<char> = None;
    let mut escaped = false;

    for (index, ch) in text.char_indices() {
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
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => depth = depth.saturating_sub(1),
            ',' if depth == 0 => {
                parts.push(&text[start..index]);
                start = index + 1;
            }
            _ => {}
        }
    }
    parts.push(&text[start..]);
    parts
}

/// Number of unclosed `(` in `text`, ignoring parentheses inside quotes.
fn open_parens(text: &str) -> usize {
    let mut depth = 0usize;
    let mut quote: Option<char> = None;
    let mut escaped = false;

    for ch in text.chars() {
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
            ')' => depth = depth.saturating_sub(1),
            _ => {}
        }
    }
    depth
}

/// The name declared by `fun name(` on this line, if any.
///
/// Modifiers (`private fun`), type parameters (`fun <T> name`) and extension
/// receivers (`fun String.name`) are tolerated because preview functions are
/// ordinary Kotlin declarations.
fn function_name(line: &str) -> Option<String> {
    let mut tokens = line.split_whitespace();
    while let Some(word) = tokens.next() {
        if word != "fun" {
            continue;
        }
        let mut next = tokens.next()?;
        // Skip type parameters, which may be spread over several tokens.
        while next.starts_with('<') && !next.ends_with('>') {
            next = tokens.next()?;
        }
        if next.starts_with('<') {
            next = tokens.next()?;
        }
        let open = next.find('(')?;
        let name = &next[..open];
        if name.is_empty() {
            return None;
        }
        // An extension receiver (`String.name`) is not part of the function name.
        return Some(name.rsplit('.').next().unwrap_or(name).to_string());
    }
    None
}

/// First parameter named `key`, matched exactly.
fn param<'a>(annotation: &'a PreviewAnnotation, key: &str) -> Option<&'a str> {
    annotation
        .params
        .iter()
        .find(|(name, _)| name == key)
        .map(|(_, value)| value.as_str())
}

/// Strip one layer of matching quotes from a raw annotation value.
fn unquote(value: &str) -> &str {
    let value = value.trim();
    for quote in ['"', '\''] {
        if let Some(inner) = value
            .strip_prefix(quote)
            .and_then(|inner| inner.strip_suffix(quote))
        {
            return inner;
        }
    }
    value
}

/// `spec:width=411dp,height=891dp` -> `(411, 891)`.
fn spec_size(spec: &str) -> Option<(u32, u32)> {
    let spec = unquote(spec);
    Some((spec_value(spec, "width=")?, spec_value(spec, "height=")?))
}

/// The leading integer after `key` in a `k=v,k=v` spec string.
fn spec_value(spec: &str, key: &str) -> Option<u32> {
    let rest = spec.split(key).nth(1)?;
    let digits: String = rest.chars().take_while(|ch| ch.is_ascii_digit()).collect();
    digits.parse().ok()
}

/// Parse a dp parameter, tolerating quotes and a trailing unit.
fn parse_dp(value: &str) -> Option<u32> {
    let value = unquote(value);
    let digits: String = value.chars().take_while(|ch| ch.is_ascii_digit()).collect();
    digits.parse().ok()
}

/// The annotation as written, with its parameters reconstructed.
fn annotation_text(annotation: &PreviewAnnotation) -> String {
    if annotation.params.is_empty() {
        return annotation.name.clone();
    }
    let params: Vec<String> = annotation
        .params
        .iter()
        .map(|(key, value)| {
            if value.is_empty() {
                key.clone()
            } else {
                format!("{key} = {value}")
            }
        })
        .collect();
    format!("{}({})", annotation.name, params.join(", "))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_annotation_with_params() {
        let annotation = parse_annotation("@Preview(showBackground = true)").unwrap();
        assert_eq!(annotation.name, "@Preview");
        assert_eq!(
            annotation.params,
            vec![("showBackground".to_string(), "true".to_string())]
        );
    }

    #[test]
    fn splits_multiple_params_on_top_level_commas() {
        let annotation = parse_annotation(
            r#"@Preview(name = "Home, main", device = "spec:width=411dp,height=891dp", showBackground = true)"#,
        )
        .unwrap();
        assert_eq!(annotation.params.len(), 3);
        assert_eq!(
            annotation.params[0],
            ("name".to_string(), "\"Home, main\"".to_string())
        );
        assert_eq!(
            annotation.params[1],
            (
                "device".to_string(),
                "\"spec:width=411dp,height=891dp\"".to_string()
            )
        );
        assert_eq!(annotation.params[2].0, "showBackground");
    }

    #[test]
    fn parses_annotation_without_params() {
        let annotation = parse_annotation("  @PreviewLightDark").unwrap();
        assert_eq!(annotation.name, "@PreviewLightDark");
        assert!(annotation.params.is_empty());
    }

    #[test]
    fn ignores_lines_that_are_not_previews() {
        assert_eq!(parse_annotation("@Composable"), None);
        assert_eq!(parse_annotation("fun main() {}"), None);
        assert_eq!(parse_annotation("// @Preview"), None);
    }

    #[test]
    fn targets_finds_each_preview_function() {
        let text = "\
@Preview(showBackground = true)
@Composable
fun MainScreen() {
}

@Preview
@Composable
fun DetailScreen() {
}
";
        let found = targets("app/src/Main.kt", text);
        assert_eq!(found.len(), 2);
        assert_eq!(found[0].function, "MainScreen");
        assert_eq!(found[0].path, "app/src/Main.kt");
        assert_eq!(found[0].line, 1);
        assert_eq!(found[1].function, "DetailScreen");
        assert_eq!(found[1].line, 6);
    }

    #[test]
    fn two_annotations_on_one_function_yield_two_targets() {
        let text = "\
@Preview
@PreviewLightDark
@Composable
fun Themed() {
}
";
        let found = targets("Theme.kt", text);
        assert_eq!(found.len(), 2);
        assert_eq!(found[0].function, "Themed");
        assert_eq!(found[0].annotation.name, "@Preview");
        assert_eq!(found[1].function, "Themed");
        assert_eq!(found[1].annotation.name, "@PreviewLightDark");
    }

    #[test]
    fn annotation_without_composable_is_ignored() {
        let text = "\
@Preview
fun NotComposable() {
}
";
        assert!(targets("Plain.kt", text).is_empty());
    }

    #[test]
    fn device_spec_reads_the_spec_string() {
        let annotation =
            parse_annotation(r#"@Preview(device = "spec:width=411dp,height=891dp")"#).unwrap();
        assert_eq!(device_spec(&annotation), (411, 891));
    }

    #[test]
    fn device_spec_reads_width_and_height_dp() {
        let annotation = parse_annotation("@Preview(widthDp = 320, heightDp = 480)").unwrap();
        assert_eq!(device_spec(&annotation), (320, 480));
    }

    #[test]
    fn device_spec_defaults_to_a_phone() {
        let annotation = parse_annotation("@Preview").unwrap();
        assert_eq!(device_spec(&annotation), (360, 640));
    }

    #[test]
    fn ui_mode_reads_night_and_normal() {
        let night = parse_annotation(r#"@Preview(uiMode = "night")"#).unwrap();
        assert_eq!(ui_mode(&night), "night");

        let normal = parse_annotation(r#"@Preview(uiMode = "normal")"#).unwrap();
        assert_eq!(ui_mode(&normal), "normal");

        let unset = parse_annotation("@Preview").unwrap();
        assert_eq!(ui_mode(&unset), "normal");
    }

    #[test]
    fn render_plan_names_function_size_and_source() {
        let target = PreviewTarget {
            function: "MainScreen".to_string(),
            path: "app/src/Main.kt".to_string(),
            line: 12,
            annotation: parse_annotation("@Preview(showBackground = true)").unwrap(),
        };
        let plan = render_plan(&target);
        assert!(plan.contains("MainScreen"));
        assert!(plan.contains("360x640"));
        assert_eq!(
            plan,
            "render MainScreen (360x640) from app/src/Main.kt:12 [@Preview(showBackground = true)]"
        );
    }
}
