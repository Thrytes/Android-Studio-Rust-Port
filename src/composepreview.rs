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
//!
//! [`pipeline`] makes the missing host stages explicit instead of pretending a
//! preview can be drawn: compiling the composable needs an external Kotlin
//! compiler and drawing it needs the Compose runtime, so [`can_render`] stays
//! `false` until those stages exist.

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
                // `@PreviewLightDark` draws the same function twice, once per
                // surface. Expanding it here means the list shows both files
                // and the night entry resolves values-night resources.
                let mut dark = annotation.clone();
                let light_dark = annotation.name.contains("LightDark");
                found.push(PreviewTarget {
                    function: function.clone(),
                    path: path.to_string(),
                    line: index + 1,
                    annotation,
                });
                if light_dark {
                    // The dark half is night whatever the use site says: an
                    // existing uiMode is replaced, not appended, because
                    // `param` reads the first entry.
                    match dark.params.iter_mut().find(|(key, _)| key == "uiMode") {
                        Some(slot) => slot.1 = "\"night\"".to_string(),
                        None => dark
                            .params
                            .push(("uiMode".to_string(), "\"night\"".to_string())),
                    }
                    found.push(PreviewTarget {
                        function,
                        path: path.to_string(),
                        line: index + 1,
                        annotation: dark,
                    });
                }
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

/// State of one stage of the host preview pipeline.
///
/// `BlockedExternal` means the stage itself is not implemented here and needs
/// a tool outside this project; `Missing` means an input the stage needs could
/// not be found in the project files.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StepState {
    /// The stage can run with the information available.
    Ready,
    /// The stage cannot run until an external tool exists.
    BlockedExternal(String),
    /// The stage lacks an input it expected to find.
    Missing(String),
}

/// The host pipeline for one preview target, in execution order.
///
/// `project_files` is `(path, source text)` for every file the caller wants to
/// search. Annotation parsing always succeeds because the target already
/// carries a parsed annotation. Composable resolution succeeds only when the
/// target function is declared in one of the files. Compilation and rendering
/// are honestly reported as blocked: this project has no Kotlin compiler and
/// no Compose runtime on the host.
pub fn pipeline(
    target: &PreviewTarget,
    project_files: &[(String, String)],
) -> Vec<(String, StepState)> {
    let resolved = project_files
        .iter()
        .any(|(_, text)| declares_function(text, &target.function));

    vec![
        ("parse annotations".to_string(), StepState::Ready),
        (
            "resolve composables".to_string(),
            if resolved {
                StepState::Ready
            } else {
                StepState::Missing(format!("composable {}", target.function))
            },
        ),
        (
            "compile to class".to_string(),
            StepState::BlockedExternal("kotlin compiler".to_string()),
        ),
        (
            "render".to_string(),
            StepState::BlockedExternal("compose runtime".to_string()),
        ),
    ]
}

/// Whether every pipeline stage for `target` is ready.
///
/// Always `false` today: the compile and render stages are blocked. This is
/// the guard a preview surface must check before claiming it can draw.
pub fn can_render(target: &PreviewTarget, project_files: &[(String, String)]) -> bool {
    pipeline(target, project_files)
        .iter()
        .all(|(_, state)| matches!(state, StepState::Ready))
}

/// One `R.kind.name` resource reference used by a preview.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PreviewResource {
    /// Resource kind, e.g. `string`, `color` or `dimen`.
    pub kind: String,
    /// Resource name without the `R.kind.` prefix.
    pub name: String,
    /// Value from the qualifying values file, `None` when none defines it.
    pub value: Option<String>,
    /// Path of the file the value came from.
    pub origin: Option<String>,
}

/// Resource references used by the preview function, resolved for its mode.
///
/// The body of `target.function` is scanned for `R.<kind>.<name>` references
/// (comments and strings are skipped), then each one is read from the
/// project's values resources: a night preview prefers `values-night` (and
/// `values-night-vNN`) and falls back to plain `values`, a normal preview only
/// accepts non-night files. References keep first-use order; one that no file
/// defines is returned with `value: None` so the preview can report it instead
/// of drawing the wrong text.
pub fn preview_resources(
    target: &PreviewTarget,
    project_files: &[(String, String)],
) -> Vec<PreviewResource> {
    let night = ui_mode(&target.annotation) == "night";
    let mut references: Vec<(String, String)> = Vec::new();
    for (_, text) in project_files {
        let Some(body) = function_body(text, &target.function) else {
            continue;
        };
        for reference in r_references(body) {
            if !references.contains(&reference) {
                references.push(reference);
            }
        }
    }
    references
        .into_iter()
        .map(|(kind, name)| {
            let resolved = resource_value(&kind, &name, project_files, night);
            PreviewResource {
                value: resolved.as_ref().map(|(value, _)| value.clone()),
                origin: resolved.map(|(_, path)| path),
                kind,
                name,
            }
        })
        .collect()
}

/// Everything a host renderer needs for one preview, without drawing it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RenderRequest {
    /// Stable one-line plan from [`render_plan`].
    pub plan: String,
    /// Surface width in dp.
    pub width: u32,
    /// Surface height in dp.
    pub height: u32,
    /// `normal` or `night`.
    pub ui_mode: String,
    /// Resources the function references, resolved for `ui_mode`.
    pub resources: Vec<PreviewResource>,
    /// `R.kind.name` references no values file defined.
    pub unresolved: Vec<String>,
    /// False while any pipeline stage or resource is missing.
    pub ready: bool,
}

/// Assemble the render request for `target` from the project files.
///
/// This is the largest part of the host pipeline that can be built without a
/// Kotlin compiler or the Compose runtime: size, mode, plan and resources are
/// all resolved. `ready` stays false until [`can_render`] is true and every
/// resource resolved.
pub fn render_request(target: &PreviewTarget, project_files: &[(String, String)]) -> RenderRequest {
    let (width, height) = device_spec(&target.annotation);
    let resources = preview_resources(target, project_files);
    let unresolved: Vec<String> = resources
        .iter()
        .filter(|resource| resource.value.is_none())
        .map(|resource| format!("R.{}.{}", resource.kind, resource.name))
        .collect();
    RenderRequest {
        plan: render_plan(target),
        width,
        height,
        ui_mode: ui_mode(&target.annotation),
        ready: can_render(target, project_files) && unresolved.is_empty(),
        resources,
        unresolved,
    }
}

/// One line describing a preview target: function, surface, mode and source.
///
/// The format is stable: `MainScreen (360x640, normal) from app/src/Main.kt:12`.
pub fn summary(target: &PreviewTarget) -> String {
    let (width, height) = device_spec(&target.annotation);
    format!(
        "{} ({}x{}, {}) from {}:{}",
        target.function,
        width,
        height,
        ui_mode(&target.annotation),
        target.path,
        target.line
    )
}

/// Whether `text` declares a function named `function`.
fn declares_function(text: &str, function: &str) -> bool {
    text.lines()
        .any(|line| function_name(line).as_deref() == Some(function))
}

/// Source of `function` from its declaration line to its closing brace.
///
/// Strings and comments are skipped while matching braces, so a `}` in a
/// string does not end the body early. An expression-bodied declaration has no
/// brace and yields its declaration line only.
fn function_body<'a>(text: &'a str, function: &str) -> Option<&'a str> {
    let mut offset = 0usize;
    let mut start = None;
    for line in text.split_inclusive('\n') {
        if function_name(line).as_deref() == Some(function) {
            start = Some(offset);
            break;
        }
        offset += line.len();
    }
    let body = &text[start?..];

    let mut depth = 0i32;
    let mut opened = false;
    let mut quote: Option<char> = None;
    let mut escaped = false;
    let mut line_comment = false;
    let mut block_comment = false;
    let mut chars = body.char_indices().peekable();
    while let Some((index, ch)) = chars.next() {
        let next = chars.peek().map(|(_, ch)| *ch);
        if line_comment {
            if ch == '\n' {
                line_comment = false;
            }
            continue;
        }
        if block_comment {
            if ch == '*' && next == Some('/') {
                chars.next();
                block_comment = false;
            }
            continue;
        }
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
            '/' if next == Some('/') => {
                chars.next();
                line_comment = true;
            }
            '/' if next == Some('*') => {
                chars.next();
                block_comment = true;
            }
            '{' => {
                depth += 1;
                opened = true;
            }
            '}' => {
                depth -= 1;
                if opened && depth == 0 {
                    return Some(&body[..index + ch.len_utf8()]);
                }
            }
            _ => {}
        }
    }
    if opened {
        Some(body)
    } else {
        // Expression body: stop at the end of the declaration line.
        Some(&body[..body.find('\n').map(|index| index + 1).unwrap_or(body.len())])
    }
}

/// Identifier prefix of `text`: Kotlin names are letters, digits and `_`.
fn take_identifier(text: &str) -> &str {
    let end = text
        .find(|ch: char| !(ch.is_alphanumeric() || ch == '_'))
        .unwrap_or(text.len());
    &text[..end]
}

/// `R.<kind>.<name>` references in `source`, de-duplicated, in first-use order.
fn r_references(source: &str) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = Vec::new();
    let mut from = 0;
    while let Some(found) = source[from..].find("R.") {
        let at = from + found;
        let boundary = source[..at]
            .chars()
            .next_back()
            .is_none_or(|ch| !(ch.is_alphanumeric() || ch == '_'));
        let after = &source[at + 2..];
        let kind = take_identifier(after);
        let rest = &after[kind.len()..];
        if boundary && !kind.is_empty() && rest.starts_with('.') {
            let name = take_identifier(&rest[1..]);
            if !name.is_empty() && !out.iter().any(|(k, n)| k == kind && n == name) {
                out.push((kind.to_string(), name.to_string()));
            }
        }
        from = at + 2;
    }
    out
}

/// Resolve one resource for the preview mode: highest qualifier wins.
fn resource_value(
    kind: &str,
    name: &str,
    files: &[(String, String)],
    night: bool,
) -> Option<(String, String)> {
    let mut best: Option<(usize, String, String)> = None;
    for (path, text) in files {
        let Some(priority) = values_priority(path, night) else {
            continue;
        };
        for (entry_kind, entry_name, value) in values_entries(text) {
            if entry_kind != kind || entry_name != name {
                continue;
            }
            // Later files win a tie, matching Android's last-definition rule.
            if best.as_ref().is_none_or(|(known, _, _)| priority >= *known) {
                best = Some((priority, value.clone(), path.clone()));
            }
        }
    }
    best.map(|(_, value, path)| (value, path))
}

/// How well a values file fits the preview mode; `None` when it cannot.
///
/// Night previews prefer night-qualified directories, normal previews reject
/// them. Plain `values` beats other qualifiers (`values-v31`, `values-land`)
/// because the preview picks no API level, orientation or locale.
fn values_priority(path: &str, night: bool) -> Option<usize> {
    let normalized = path.replace('\\', "/");
    let directory = normalized.rsplit_once('/')?.0;
    let segment = directory.rsplit('/').next()?.to_ascii_lowercase();
    if !segment.starts_with("values") {
        return None;
    }
    let is_night = mentions_night(&segment);
    if night {
        Some(if is_night {
            2
        } else if segment == "values" {
            1
        } else {
            0
        })
    } else if is_night {
        None
    } else if segment == "values" {
        Some(2)
    } else {
        Some(1)
    }
}

/// `(kind, name, value)` entries of one values XML file.
///
/// Handles `<string name="x">v</string>` and `<item type="string" name="x">v</item>`,
/// self-closing entries and XML entities. Nested markup inside a value is kept
/// as written; the preview only needs scalar values.
fn values_entries(text: &str) -> Vec<(String, String, String)> {
    let mut out = Vec::new();
    let mut rest = text;
    while let Some(start) = rest.find('<') {
        let after = &rest[start..];
        if after.starts_with("</") || after.starts_with("<!") || after.starts_with("<?") {
            let Some(end) = after.find('>') else { break };
            rest = &after[end + 1..];
            continue;
        }
        let Some(end) = tag_end(after) else { break };
        let tag = &after[..=end];
        let element = element_name(tag);
        let kind = if element == "item" {
            attr(tag, "type")
        } else {
            Some(element)
        };
        let (Some(name), Some(kind)) = (attr(tag, "name"), kind) else {
            rest = &after[end + 1..];
            continue;
        };
        if tag.trim_end().ends_with("/>") {
            out.push((kind.to_string(), name.to_string(), String::new()));
            rest = &after[end + 1..];
            continue;
        }
        let close = format!("</{element}>");
        let Some(offset) = after[end + 1..].find(&close) else {
            rest = &after[end + 1..];
            continue;
        };
        let content = &after[end + 1..end + 1 + offset];
        out.push((
            kind.to_string(),
            name.to_string(),
            unescape_xml(content.trim()),
        ));
        rest = &after[end + 1 + offset + close.len()..];
    }
    out
}

/// Index of the `>` closing a tag, ignoring `>` inside quoted values.
fn tag_end(text: &str) -> Option<usize> {
    let mut quote: Option<char> = None;
    for (index, ch) in text.char_indices() {
        match quote {
            Some(open) if ch == open => quote = None,
            Some(_) => {}
            None => match ch {
                '"' | '\'' => quote = Some(ch),
                '>' => return Some(index),
                _ => {}
            },
        }
    }
    None
}

/// Element name at the start of a tag.
fn element_name(tag: &str) -> &str {
    let body = tag.trim_start_matches('<').trim_start();
    let end = body
        .find(|ch: char| ch.is_whitespace() || ch == '/' || ch == '>')
        .unwrap_or(body.len());
    &body[..end]
}

/// Value of a double-quoted attribute in a tag.
fn attr<'a>(tag: &'a str, name: &str) -> Option<&'a str> {
    let needle = format!("{name}=\"");
    let start = tag.find(&needle)? + needle.len();
    let rest = &tag[start..];
    let end = rest.find('"')?;
    Some(&rest[..end])
}

/// Undo the five predefined XML entities.
fn unescape_xml(text: &str) -> String {
    text.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&amp;", "&")
}

/// The preview surface size in dp.
///
/// Delegates to [`crate::previewdims::of`] so the preview panel, the annotation
/// parser and the dimension helpers share one rule: the device spec (or the
/// `(360, 640)` phone profile) supplies the base size, then explicit
/// `widthDp`/`heightDp` override it one dimension at a time.
pub fn device_spec(annotation: &PreviewAnnotation) -> (u32, u32) {
    crate::previewdims::of(&annotation.params, (360, 640))
}

/// `"night"` when the annotation asks for night mode, `"normal"` otherwise.
///
/// Any `uiMode` value mentioning night counts, so both `uiMode = "night"` and
/// framework constants such as `UI_MODE_NIGHT_YES` select the dark surface.
pub fn ui_mode(annotation: &PreviewAnnotation) -> String {
    match param(annotation, "uiMode") {
        Some(value) if mentions_night(unquote(value)) => "night".to_string(),
        _ => "normal".to_string(),
    }
}

/// Whether a uiMode value or resource qualifier selects night.
///
/// `UI_MODE_NIGHT_YES` and `night` do, while `UI_MODE_NIGHT_NO` and
/// `notnight` explicitly select the day theme and must not be read as night
/// just because they contain the word.
fn mentions_night(text: &str) -> bool {
    let text = text.to_ascii_lowercase();
    text.contains("night") && !text.contains("notnight") && !text.contains("night_no")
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
        // @Preview, then the light and night halves of @PreviewLightDark.
        assert_eq!(found.len(), 3);
        assert_eq!(found[0].function, "Themed");
        assert_eq!(found[0].annotation.name, "@Preview");
        assert_eq!(found[1].function, "Themed");
        assert_eq!(found[1].annotation.name, "@PreviewLightDark");
        assert_eq!(ui_mode(&found[1].annotation), "normal");
        assert_eq!(found[2].annotation.name, "@PreviewLightDark");
        assert_eq!(ui_mode(&found[2].annotation), "night");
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
    fn explicit_width_dp_overrides_only_the_device_width() {
        let annotation = parse_annotation(
            r#"@Preview(device = "spec:width=411dp,height=891dp", widthDp = 320)"#,
        )
        .unwrap();
        assert_eq!(device_spec(&annotation), (320, 891));
    }

    #[test]
    fn explicit_height_dp_overrides_only_the_device_height() {
        let annotation = parse_annotation(
            r#"@Preview(device = "spec:width=411dp,height=891dp", heightDp = 480)"#,
        )
        .unwrap();
        assert_eq!(device_spec(&annotation), (411, 480));
    }

    #[test]
    fn full_explicit_pair_wins_over_the_device_size() {
        let annotation = parse_annotation(
            r#"@Preview(device = "spec:width=411dp,height=891dp", widthDp = 320, heightDp = 480)"#,
        )
        .unwrap();
        assert_eq!(device_spec(&annotation), (320, 480));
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

    fn sample_target() -> PreviewTarget {
        PreviewTarget {
            function: "MainScreen".to_string(),
            path: "app/src/Main.kt".to_string(),
            line: 12,
            annotation: parse_annotation("@Preview(showBackground = true)").unwrap(),
        }
    }

    fn project_with_main_screen() -> Vec<(String, String)> {
        vec![(
            "app/src/Main.kt".to_string(),
            "@Composable\nfun MainScreen() {\n}\n".to_string(),
        )]
    }

    #[test]
    fn pipeline_reports_all_four_steps_in_order() {
        let steps = pipeline(&sample_target(), &project_with_main_screen());
        assert_eq!(steps.len(), 4);
        assert_eq!(
            steps[0],
            ("parse annotations".to_string(), StepState::Ready)
        );
        assert_eq!(
            steps[1],
            ("resolve composables".to_string(), StepState::Ready)
        );
        assert_eq!(
            steps[2],
            (
                "compile to class".to_string(),
                StepState::BlockedExternal("kotlin compiler".to_string())
            )
        );
        assert_eq!(
            steps[3],
            (
                "render".to_string(),
                StepState::BlockedExternal("compose runtime".to_string())
            )
        );
    }

    #[test]
    fn pipeline_marks_unresolved_composable_missing() {
        let steps = pipeline(&sample_target(), &[]);
        assert_eq!(
            steps[0],
            ("parse annotations".to_string(), StepState::Ready)
        );
        assert!(
            matches!(&steps[1].1, StepState::Missing(name) if name.contains("MainScreen")),
            "unexpected resolve state: {:?}",
            steps[1].1
        );
        assert!(matches!(&steps[2].1, StepState::BlockedExternal(_)));
        assert!(matches!(&steps[3].1, StepState::BlockedExternal(_)));
    }

    #[test]
    fn pipeline_does_not_resolve_a_different_function() {
        let files = vec![(
            "Other.kt".to_string(),
            "@Composable\nfun DetailScreen() {}\n".to_string(),
        )];
        let steps = pipeline(&sample_target(), &files);
        assert!(matches!(&steps[1].1, StepState::Missing(_)));
    }

    #[test]
    fn can_render_is_false_while_compile_and_render_are_blocked() {
        assert!(!can_render(&sample_target(), &project_with_main_screen()));
        assert!(!can_render(&sample_target(), &[]));
    }

    #[test]
    fn summary_names_function_surface_mode_and_source() {
        let annotation =
            parse_annotation(r#"@Preview(uiMode = "night", widthDp = 320, heightDp = 480)"#)
                .unwrap();
        let target = PreviewTarget {
            function: "MainScreen".to_string(),
            path: "app/src/Main.kt".to_string(),
            line: 12,
            annotation,
        };
        assert_eq!(
            summary(&target),
            "MainScreen (320x480, night) from app/src/Main.kt:12"
        );
    }

    fn preview_target(function: &str, annotation: &str) -> PreviewTarget {
        PreviewTarget {
            function: function.to_string(),
            path: format!("app/src/{function}.kt"),
            line: 1,
            annotation: parse_annotation(annotation).unwrap(),
        }
    }

    #[test]
    fn preview_resources_resolve_for_the_preview_ui_mode() {
        let night = preview_target("MainScreen", r#"@Preview(uiMode = "night")"#);
        let files = vec![
            (
                "app/src/main/res/values/strings.xml".to_string(),
                r#"<resources><string name="app_name">Day</string><string name="greeting">Hi &amp; bye</string></resources>"#.to_string(),
            ),
            (
                "app/src/main/res/values-night/strings.xml".to_string(),
                r#"<resources><string name="app_name">Night</string></resources>"#.to_string(),
            ),
            (
                "app/src/Main.kt".to_string(),
                "@Composable\nfun MainScreen() {\n    Text(stringResource(R.string.app_name))\n    Text(stringResource(R.string.greeting))\n    Text(stringResource(R.string.missing))\n}\n".to_string(),
            ),
        ];
        let resources = preview_resources(&night, &files);
        assert_eq!(resources.len(), 3);
        assert_eq!(resources[0].name, "app_name");
        assert_eq!(resources[0].value.as_deref(), Some("Night"));
        assert_eq!(
            resources[0].origin.as_deref(),
            Some("app/src/main/res/values-night/strings.xml")
        );
        // No night override: plain values is the fallback.
        assert_eq!(resources[1].value.as_deref(), Some("Hi & bye"));
        // A missing resource is reported, not dropped.
        assert_eq!(resources[2].value, None);
        assert_eq!(resources[2].origin, None);
    }

    #[test]
    fn preview_resources_use_day_values_and_only_the_target_function() {
        let day = preview_target("MainScreen", "@Preview");
        let files = vec![
            (
                "res/values/strings.xml".to_string(),
                r#"<resources><string name="app_name">Day</string><string name="other">Other</string></resources>"#.to_string(),
            ),
            (
                "res/values-night/strings.xml".to_string(),
                r#"<resources><string name="app_name">Night</string></resources>"#.to_string(),
            ),
            (
                "Main.kt".to_string(),
                "fun Other() {\n    Text(stringResource(R.string.other))\n}\n\n@Composable\nfun MainScreen() {\n    Text(stringResource(R.string.app_name))\n}\n".to_string(),
            ),
        ];
        let resources = preview_resources(&day, &files);
        assert_eq!(resources.len(), 1);
        assert_eq!(resources[0].name, "app_name");
        assert_eq!(resources[0].value.as_deref(), Some("Day"));

        // A `}` inside a string does not end the function body early.
        let tricky = vec![(
            "Main.kt".to_string(),
            "fun MainScreen() {\n    val s = \"}\"\n    Text(stringResource(R.string.app_name))\n}\nfun Later() {\n    Text(stringResource(R.string.other))\n}\n".to_string(),
        )];
        let resources = preview_resources(&day, &tricky);
        assert_eq!(resources.len(), 1);
        assert_eq!(resources[0].name, "app_name");
    }

    #[test]
    fn preview_resources_read_item_entries_and_night_qualified_dirs() {
        let night = preview_target("MainScreen", r#"@Preview(uiMode = "night")"#);
        let files = vec![
            (
                "res/values/colors.xml".to_string(),
                r#"<resources><item type="color" name="brand">#336699</item></resources>"#
                    .to_string(),
            ),
            (
                "res/values-night-v31/colors.xml".to_string(),
                r#"<resources><item type="color" name="brand">#000000</item></resources>"#
                    .to_string(),
            ),
            (
                "Main.kt".to_string(),
                "fun MainScreen() {\n    Text(colorResource(R.color.brand))\n}\n".to_string(),
            ),
        ];
        let resources = preview_resources(&night, &files);
        assert_eq!(resources[0].value.as_deref(), Some("#000000"));
        assert_eq!(
            resources[0].origin.as_deref(),
            Some("res/values-night-v31/colors.xml")
        );
    }

    #[test]
    fn render_request_bundles_the_resolved_surface_and_stays_not_ready() {
        let target = preview_target(
            "MainScreen",
            r#"@Preview(uiMode = "night", device = "spec:width=411dp,height=891dp")"#,
        );
        let files = vec![
            (
                "res/values/strings.xml".to_string(),
                r#"<resources><string name="app_name">Day</string></resources>"#.to_string(),
            ),
            (
                "Main.kt".to_string(),
                "fun MainScreen() {\n    Text(stringResource(R.string.app_name))\n    Text(stringResource(R.string.missing))\n}\n".to_string(),
            ),
        ];
        let request = render_request(&target, &files);
        assert_eq!(request.ui_mode, "night");
        assert_eq!((request.width, request.height), (411, 891));
        assert!(request.plan.contains("MainScreen"));
        assert_eq!(request.resources.len(), 2);
        assert_eq!(request.unresolved, vec!["R.string.missing".to_string()]);
        // The external Kotlin/Compose host is still missing.
        assert!(!request.ready);
    }

    #[test]
    fn ui_mode_respects_night_no_and_notnight() {
        for value in ["UI_MODE_NIGHT_YES", "\"night\"", "night_yes"] {
            let annotation = parse_annotation(&format!("@Preview(uiMode = {value})")).unwrap();
            assert_eq!(ui_mode(&annotation), "night", "{value}");
        }
        for value in ["UI_MODE_NIGHT_NO", "\"notnight\"", "normal"] {
            let annotation = parse_annotation(&format!("@Preview(uiMode = {value})")).unwrap();
            assert_eq!(ui_mode(&annotation), "normal", "{value}");
        }
    }

    #[test]
    fn notnight_values_file_is_a_day_resource() {
        let day = preview_target("MainScreen", "@Preview");
        let files = vec![
            (
                "res/values-notnight/strings.xml".to_string(),
                r#"<resources><string name="app_name">Dayish</string></resources>"#.to_string(),
            ),
            (
                "Main.kt".to_string(),
                "fun MainScreen() {\n    Text(stringResource(R.string.app_name))\n}\n".to_string(),
            ),
        ];
        let resources = preview_resources(&day, &files);
        assert_eq!(resources[0].value.as_deref(), Some("Dayish"));
    }

    #[test]
    fn light_dark_halves_resolve_different_themed_resources() {
        let text = "\
@PreviewLightDark
@Composable
fun Themed() {
    Text(stringResource(R.string.app_name))
}
";
        let found = targets("Theme.kt", text);
        assert_eq!(found.len(), 2);
        let files = vec![
            (
                "res/values/strings.xml".to_string(),
                r#"<resources><string name="app_name">Day</string></resources>"#.to_string(),
            ),
            (
                "res/values-night/strings.xml".to_string(),
                r#"<resources><string name="app_name">Night</string></resources>"#.to_string(),
            ),
            ("Theme.kt".to_string(), text.to_string()),
        ];
        let day = render_request(&found[0], &files);
        let night = render_request(&found[1], &files);
        assert_eq!(day.ui_mode, "normal");
        assert_eq!(night.ui_mode, "night");
        assert_eq!(day.resources[0].value.as_deref(), Some("Day"));
        assert_eq!(night.resources[0].value.as_deref(), Some("Night"));
        assert_ne!(day.resources[0].origin, night.resources[0].origin);
    }

    #[test]
    fn light_dark_forces_night_on_the_dark_half() {
        let text = "\
@PreviewLightDark(uiMode = \"normal\")
@Composable
fun Themed() {
}
";
        let found = targets("Theme.kt", text);
        assert_eq!(found.len(), 2);
        assert_eq!(ui_mode(&found[0].annotation), "normal");
        assert_eq!(ui_mode(&found[1].annotation), "night");
    }
}
