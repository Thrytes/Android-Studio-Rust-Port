//! Multipreview annotation expansion (catalog item RS-146).
//!
//! A multipreview annotation bundles several `@Preview` configurations under
//! one name: `@PreviewLightDark` renders a composable once in light and once in
//! dark mode. This module expands those bundles, both the predefined AndroidX
//! annotations and custom `annotation class` declarations, into the flat list
//! of configurations a preview surface has to render.
//!
//! Only Kotlin source text is read here. There is no Kotlin compiler and no
//! renderer: parameters are kept as raw `key = value` pairs and interpreted by
//! a later stage.

/// One expanded preview configuration.
///
/// `name` is the annotation that produced it, with a `#N` suffix when one
/// annotation expands to several configurations. `params` keeps the arguments
/// in source order with their values raw (quotes included), because values such
/// as `device` specs are themselves comma-separated strings.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PreviewConfig {
    pub name: String,
    pub params: Vec<(String, String)>,
}

/// Parse an annotation parameter list into `(key, value)` pairs.
///
/// Commas are only separators at the top level, so a quoted `device` spec or a
/// nested call stays with its parameter. Keys are trimmed; values are trimmed
/// but otherwise kept raw (quotes are not removed here).
pub fn parse_params(text: &str) -> Vec<(String, String)> {
    let text = strip_wrapping_parens(text.trim());
    split_top_level(text)
        .into_iter()
        .filter_map(|part| {
            let part = part.trim();
            if part.is_empty() {
                return None;
            }
            Some(match top_level_eq(part) {
                Some(eq) => (
                    part[..eq].trim().to_string(),
                    part[eq + 1..].trim().to_string(),
                ),
                // A bare flag carries no value but dropping it would lose
                // information, so keep it with an empty value.
                None => (part.to_string(), String::new()),
            })
        })
        .collect()
}

/// The configurations a predefined multipreview annotation expands to.
///
/// Returns `None` for names that are not one of the known AndroidX
/// multipreview annotations, so callers can fall back to a plain preview.
pub fn predefined(name: &str) -> Option<Vec<PreviewConfig>> {
    let name = name.trim().trim_start_matches('@');
    let configs = match name {
        // Phone and tablet are the two sizes the preview panel shows first.
        "PreviewScreenSizes" => vec![
            config(name, 1, &[("widthDp", "360"), ("heightDp", "640")]),
            config(name, 2, &[("widthDp", "800"), ("heightDp", "1280")]),
        ],
        "PreviewFontScale" => vec![
            config(name, 1, &[("fontScale", "1.0")]),
            config(name, 2, &[("fontScale", "2.0")]),
        ],
        "PreviewLightDark" => vec![
            config(name, 1, &[("uiMode", "normal")]),
            config(name, 2, &[("uiMode", "night")]),
        ],
        "PreviewDynamicColors" => vec![
            config(name, 1, &[("wallpaper", "on")]),
            config(name, 2, &[("wallpaper", "off")]),
        ],
        _ => return None,
    };
    Some(configs)
}

/// Collect custom multipreview annotations from Kotlin source text.
///
/// An `annotation class` qualifies when it carries `@Preview(...)` entries,
/// either in its brace body or directly above the declaration (the usual
/// Kotlin spelling). The params of every entry are merged in source order with
/// later entries overriding earlier ones, because a custom annotation is a
/// single configuration once expanded.
pub fn custom_annotations(text: &str) -> Vec<(String, Vec<(String, String)>)> {
    let lines: Vec<&str> = text.lines().collect();
    let mut customs = Vec::new();

    for (index, line) in lines.iter().enumerate() {
        let Some(position) = line.find("annotation class ") else {
            continue;
        };
        let name: String = line[position + "annotation class ".len()..]
            .trim_start()
            .chars()
            .take_while(|ch| ch.is_alphanumeric() || *ch == '_')
            .collect();
        if name.is_empty() {
            continue;
        }

        let mut entries = preceding_previews(&lines, index);
        let body = annotation_class_body(&lines, index, position);
        entries.extend(
            preview_annotations(&body)
                .into_iter()
                .map(|(_, params)| params),
        );
        if entries.is_empty() {
            continue;
        }

        let merged = entries
            .iter()
            .fold(Vec::new(), |merged, params| merge_params(&merged, params));
        customs.push((name, merged));
    }

    customs
}

/// Every `@Preview` entry of each custom annotation, kept separate.
///
/// [`custom_annotations`] merges the entries into one configuration; a
/// multipreview annotation is meant to draw several previews, so this form
/// keeps one entry per `@Preview`. Duplicate `(name, params)` pairs are
/// dropped. [`expand`] numbers repeated names (`Name#1`, `Name#2`).
pub fn custom_variants(text: &str) -> Vec<(String, Vec<(String, String)>)> {
    let lines: Vec<&str> = text.lines().collect();
    let mut variants: Vec<(String, Vec<(String, String)>)> = Vec::new();

    for (index, line) in lines.iter().enumerate() {
        let Some(position) = line.find("annotation class ") else {
            continue;
        };
        let name: String = line[position + "annotation class ".len()..]
            .trim_start()
            .chars()
            .take_while(|ch| ch.is_alphanumeric() || *ch == '_')
            .collect();
        if name.is_empty() {
            continue;
        }

        let mut entries = preceding_previews(&lines, index);
        let body = annotation_class_body(&lines, index, position);
        entries.extend(
            preview_annotations(&body)
                .into_iter()
                .map(|(_, params)| params),
        );
        for params in entries {
            if !variants
                .iter()
                .any(|(known, known_params)| *known == name && *known_params == params)
            {
                variants.push((name.clone(), params));
            }
        }
    }
    variants
}

/// [`custom_variants`] across every file of a project, deduplicated.
pub fn collect_variants(files: &[(String, String)]) -> Vec<(String, Vec<(String, String)>)> {
    let mut all: Vec<(String, Vec<(String, String)>)> = Vec::new();
    for (_, text) in files {
        for (name, params) in custom_variants(text) {
            if !all
                .iter()
                .any(|(known, known_params)| *known == name && *known_params == params)
            {
                all.push((name, params));
            }
        }
    }
    all
}

/// Expand one annotation to its configurations.
///
/// A custom annotation wins over a predefined one with the same name. Its
/// params are merged with the params at the use site, and the use site wins on
/// conflicts. Unknown annotations expand to a single plain configuration.
pub fn expand(
    name: &str,
    params: &[(String, String)],
    customs: &[(String, Vec<(String, String)>)],
) -> Vec<PreviewConfig> {
    let base = name.trim().trim_start_matches('@');
    let matches: Vec<&Vec<(String, String)>> = customs
        .iter()
        .filter(|(custom, _)| custom == base)
        .map(|(_, custom_params)| custom_params)
        .collect();

    if !matches.is_empty() {
        // Several definitions can share a name (duplicate files); each one is
        // a variant, so index the names to keep them distinguishable.
        return matches
            .iter()
            .enumerate()
            .map(|(index, custom_params)| PreviewConfig {
                name: if matches.len() == 1 {
                    base.to_string()
                } else {
                    format!("{base}#{}", index + 1)
                },
                params: merge_params(custom_params, params),
            })
            .collect();
    }

    if let Some(mut configs) = predefined(base) {
        for config in &mut configs {
            config.params = merge_params(&config.params, params);
        }
        return configs;
    }

    vec![PreviewConfig {
        name: base.to_string(),
        params: params.to_vec(),
    }]
}

/// Expand every `@Preview...` annotation in `text`, in source order.
///
/// Custom annotation uses declared in the same text are expanded too. Results
/// are deduplicated by `(name, params)` because the same preview is often
/// repeated across files or inside a custom annotation block.
pub fn expand_all(text: &str) -> Vec<PreviewConfig> {
    let customs = custom_annotations(text);
    let names: Vec<String> = customs.iter().map(|(name, _)| name.clone()).collect();
    expand_annotations(text, &customs, &names)
}

/// Expand every preview annotation across a project's files.
///
/// Custom definitions are collected from all files with [`collect_customs`],
/// so an annotation imported from another file expands like a local one.
/// Results are deduplicated by `(name, params)` across the whole project.
pub fn expand_all_across(files: &[(String, String)]) -> Vec<PreviewConfig> {
    let customs = collect_customs(files);
    let names: Vec<String> = customs.iter().map(|(name, _)| name.clone()).collect();
    let mut expanded: Vec<PreviewConfig> = Vec::new();
    for (_, text) in files {
        for config in expand_annotations(text, &customs, &names) {
            if !expanded.contains(&config) {
                expanded.push(config);
            }
        }
    }
    expanded
}

/// Expand `@Preview...` plus every annotation named in `names` in one text.
fn expand_annotations(
    text: &str,
    customs: &[(String, Vec<(String, String)>)],
    names: &[String],
) -> Vec<PreviewConfig> {
    let mut expanded: Vec<PreviewConfig> = Vec::new();
    let annotations = annotations_matching(text, |name| {
        name.starts_with("Preview") || names.iter().any(|known| known == name)
    });
    for (name, params) in annotations {
        for config in expand(&name, &params, customs) {
            if !expanded.contains(&config) {
                expanded.push(config);
            }
        }
    }
    expanded
}

/// Collect custom multipreview annotations from every file of a project.
///
/// `files` holds `(path, source text)` pairs. Definitions are deduplicated by
/// name with the first file winning, so a name imported from another file
/// resolves exactly once regardless of how often it is declared.
pub fn collect_customs(files: &[(String, String)]) -> Vec<(String, Vec<(String, String)>)> {
    let mut customs: Vec<(String, Vec<(String, String)>)> = Vec::new();
    for (_, text) in files {
        for (name, params) in custom_annotations(text) {
            if !customs.iter().any(|(existing, _)| *existing == name) {
                customs.push((name, params));
            }
        }
    }
    customs
}

/// Expand one annotation against the definitions of the whole project.
///
/// Same semantics as [`expand`], but custom annotations declared in any file
/// are visible, which is what an import of a multipreview annotation means.
pub fn expand_across(
    files: &[(String, String)],
    annotation: &str,
    params: &[(String, String)],
) -> Vec<PreviewConfig> {
    expand(annotation, params, &collect_customs(files))
}

/// Whether `annotation` is neither predefined nor defined in any file.
///
/// Only the name is checked: parameters at the use site do not affect
/// resolution. The leading `@` is optional.
pub fn unresolved(files: &[(String, String)], annotation: &str) -> bool {
    let base = annotation.trim().trim_start_matches('@');
    predefined(base).is_none() && !collect_customs(files).iter().any(|(name, _)| name == base)
}

/// One-line count of expanded configurations.
pub fn summary(configs: &[PreviewConfig]) -> String {
    format!("{} preview configuration(s)", configs.len())
}

/// One-line label for a preview header.
///
/// `@PreviewScreenSizes#1 [widthDp=360, heightDp=640]`: the index comes from a
/// `#N` suffix on the name and defaults to 1, so every configuration is
/// addressable even when the name carries no index.
pub fn label(config: &PreviewConfig) -> String {
    let name = config.name.trim_start_matches('@');
    let (base, index) = match name.rsplit_once('#') {
        Some((base, suffix))
            if !suffix.is_empty() && suffix.chars().all(|ch| ch.is_ascii_digit()) =>
        {
            (base, suffix.parse::<usize>().unwrap_or(1))
        }
        _ => (name, 1),
    };
    let params: Vec<String> = config
        .params
        .iter()
        .map(|(key, value)| {
            if value.is_empty() {
                key.clone()
            } else {
                format!("{key}={value}")
            }
        })
        .collect();
    format!("@{base}#{index} [{}]", params.join(", "))
}

/// Build one predefined configuration with an indexed name.
fn config(name: &str, index: usize, params: &[(&str, &str)]) -> PreviewConfig {
    PreviewConfig {
        name: format!("{name}#{index}"),
        params: params
            .iter()
            .map(|(key, value)| (key.to_string(), value.to_string()))
            .collect(),
    }
}

/// Merge `overrides` into `base`, keeping base order and replacing values.
fn merge_params(
    base: &[(String, String)],
    overrides: &[(String, String)],
) -> Vec<(String, String)> {
    let mut merged = base.to_vec();
    for (key, value) in overrides {
        match merged.iter_mut().find(|(existing, _)| existing == key) {
            Some(slot) => slot.1 = value.clone(),
            None => merged.push((key.clone(), value.clone())),
        }
    }
    merged
}

/// Every `@Preview...` annotation in `text` as `(name, params)`.
fn preview_annotations(text: &str) -> Vec<(String, Vec<(String, String)>)> {
    annotations_matching(text, |name| name.starts_with("Preview"))
}

/// Every annotation in `text` whose name `wanted` accepts, as `(name, params)`.
///
/// Lines are joined until the parentheses balance so a wrapped annotation is
/// still parsed as one unit. The leading `@` is dropped from the name. A line
/// whose annotation name is not wanted is skipped without consuming the lines
/// below it.
fn annotations_matching(
    text: &str,
    wanted: impl Fn(&str) -> bool,
) -> Vec<(String, Vec<(String, String)>)> {
    let lines: Vec<&str> = text.lines().collect();
    let mut entries = Vec::new();
    let mut index = 0;

    while index < lines.len() {
        let line = lines[index].trim();
        let Some(rest) = line.strip_prefix('@') else {
            index += 1;
            continue;
        };
        let name_end = rest
            .find(|ch: char| ch == '(' || ch.is_whitespace())
            .unwrap_or(rest.len());
        if !wanted(&rest[..name_end]) {
            index += 1;
            continue;
        }

        let mut annotation = line.to_string();
        let mut end = index;
        while open_parens(&annotation) > 0 && end + 1 < lines.len() {
            end += 1;
            annotation.push(' ');
            annotation.push_str(lines[end].trim());
        }

        if let Some(entry) = parse_preview(&annotation) {
            entries.push(entry);
        }
        index = end + 1;
    }

    entries
}

/// Parse `@Name(...)` into `("Name", params)`.
fn parse_preview(text: &str) -> Option<(String, Vec<(String, String)>)> {
    let rest = text.trim().strip_prefix('@')?;
    let name_end = rest
        .find(|ch: char| ch == '(' || ch.is_whitespace())
        .unwrap_or(rest.len());
    let name = rest[..name_end].to_string();
    let params = match rest[name_end..].find('(') {
        Some(open) => parse_params(annotation_body(&rest[name_end + open + 1..])),
        None => Vec::new(),
    };
    Some((name, params))
}

/// `@Preview` entries immediately above an `annotation class` declaration.
///
/// Kotlin attaches annotations to the declaration that follows them, so the
/// block is read upwards until a line that is not an annotation (or part of
/// one) is found.
fn preceding_previews(lines: &[&str], declaration: usize) -> Vec<Vec<(String, String)>> {
    let mut collected = Vec::new();
    let mut unclosed = 0i32;
    let mut index = declaration;

    while index > 0 {
        index -= 1;
        let line = lines[index].trim();
        if line.is_empty() {
            break;
        }
        if !line.starts_with('@') && unclosed == 0 {
            break;
        }
        collected.push(line);
        unclosed += line.matches(')').count() as i32 - line.matches('(').count() as i32;
        if unclosed < 0 {
            unclosed = 0;
        }
    }

    collected.reverse();
    preview_annotations(&collected.join("\n"))
        .into_iter()
        .map(|(_, params)| params)
        .collect()
}

/// The brace body of an `annotation class` declaration, if it has one.
///
/// The body starts at the first `{` on the declaration line (or on the next
/// non-blank line when that line is only a brace) and ends at its matching `}`.
fn annotation_class_body(lines: &[&str], start: usize, column: usize) -> String {
    let mut open_line = None;
    let mut open_column = 0;

    if let Some(offset) = lines[start][column..].find('{') {
        open_line = Some(start);
        open_column = column + offset;
    } else {
        // Tolerate `annotation class Foo` followed by a brace on its own line.
        let mut candidate = start + 1;
        while candidate < lines.len() && lines[candidate].trim().is_empty() {
            candidate += 1;
        }
        if candidate < lines.len() {
            if let Some(offset) = lines[candidate].find('{') {
                if lines[candidate][..offset].trim().is_empty() {
                    open_line = Some(candidate);
                    open_column = offset;
                }
            }
        }
    }

    let Some(open_line) = open_line else {
        return String::new();
    };

    let mut depth = 0usize;
    let mut quote: Option<char> = None;
    let mut escaped = false;
    let mut body = String::new();

    for (index, line) in lines.iter().enumerate().skip(open_line) {
        let from = if index == open_line { open_column } else { 0 };
        for ch in line[from..].chars() {
            if let Some(q) = quote {
                if escaped {
                    escaped = false;
                } else if ch == '\\' {
                    escaped = true;
                } else if ch == q {
                    quote = None;
                }
                if depth > 0 {
                    body.push(ch);
                }
                continue;
            }
            match ch {
                '"' | '\'' => {
                    quote = Some(ch);
                    if depth > 0 {
                        body.push(ch);
                    }
                }
                '{' => depth += 1,
                '}' => {
                    depth = depth.saturating_sub(1);
                    if depth == 0 {
                        return body;
                    }
                }
                _ => {
                    if depth > 0 {
                        body.push(ch);
                    }
                }
            }
        }
        body.push('\n');
    }

    body
}

/// The text inside a parameter list, stopping at the matching `)`.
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

/// Strip one wrapping pair of parentheses when it encloses the whole text.
fn strip_wrapping_parens(text: &str) -> &str {
    if !text.starts_with('(') || !text.ends_with(')') {
        return text;
    }
    let inner = &text[1..];
    let body = annotation_body(inner);
    if body.len() + 1 == inner.len() {
        body
    } else {
        text
    }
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

/// Split on commas that are not inside quotes or nested brackets.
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

/// Byte index of the first `=` outside quotes and nested brackets.
fn top_level_eq(text: &str) -> Option<usize> {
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
            '=' if depth == 0 => return Some(index),
            _ => {}
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn params(pairs: &[(&str, &str)]) -> Vec<(String, String)> {
        pairs
            .iter()
            .map(|(key, value)| (key.to_string(), value.to_string()))
            .collect()
    }

    #[test]
    fn parses_params_on_top_level_commas() {
        let parsed =
            parse_params(r#"showBackground = true, device = "spec:width=411dp,height=891dp""#);
        assert_eq!(
            parsed,
            vec![
                ("showBackground".to_string(), "true".to_string()),
                (
                    "device".to_string(),
                    "\"spec:width=411dp,height=891dp\"".to_string()
                ),
            ]
        );
    }

    #[test]
    fn parses_params_with_nested_call() {
        let parsed = parse_params(r#"name = "Home", device = device(width = 411, height = 891)"#);
        assert_eq!(parsed.len(), 2);
        assert_eq!(parsed[0], ("name".to_string(), "\"Home\"".to_string()));
        assert_eq!(parsed[1].0, "device");
        assert!(parsed[1].1.contains("height = 891"));
    }

    #[test]
    fn screen_sizes_expand_to_phone_and_tablet() {
        let configs = predefined("PreviewScreenSizes").unwrap();
        assert_eq!(configs.len(), 2);
        assert_eq!(
            configs[0].params,
            params(&[("widthDp", "360"), ("heightDp", "640")])
        );
        assert_eq!(
            configs[1].params,
            params(&[("widthDp", "800"), ("heightDp", "1280")])
        );
    }

    #[test]
    fn light_dark_expands_both_modes() {
        let configs = predefined("PreviewLightDark").unwrap();
        assert_eq!(configs[0].params, params(&[("uiMode", "normal")]));
        assert_eq!(configs[1].params, params(&[("uiMode", "night")]));
    }

    #[test]
    fn unknown_predefined_is_none() {
        assert_eq!(predefined("PreviewNope"), None);
    }

    #[test]
    fn custom_annotation_merges_its_previews() {
        let text = "\
annotation class ThemePreviews {
    @Preview(showBackground = true)
    @Preview(name = \"dark\", uiMode = \"night\")
}
";
        let customs = custom_annotations(text);
        assert_eq!(customs.len(), 1);
        assert_eq!(customs[0].0, "ThemePreviews");
        assert_eq!(
            customs[0].1,
            params(&[
                ("showBackground", "true"),
                ("name", "\"dark\""),
                ("uiMode", "\"night\""),
            ])
        );
    }

    #[test]
    fn custom_annotation_above_declaration_is_parsed() {
        let text = "\
@Preview(showBackground = true)
@Preview(name = \"dark\", uiMode = \"night\")
annotation class ThemePreviews
";
        let customs = custom_annotations(text);
        assert_eq!(customs.len(), 1);
        assert_eq!(customs[0].0, "ThemePreviews");
        assert_eq!(customs[0].1.len(), 3);
    }

    #[test]
    fn expand_custom_lets_use_site_override() {
        let customs = vec![(
            "ThemePreviews".to_string(),
            params(&[("uiMode", "night"), ("name", "dark")]),
        )];
        let configs = expand("ThemePreviews", &params(&[("uiMode", "normal")]), &customs);
        assert_eq!(configs.len(), 1);
        assert_eq!(configs[0].name, "ThemePreviews");
        assert_eq!(
            configs[0].params,
            params(&[("uiMode", "normal"), ("name", "dark")])
        );
    }

    #[test]
    fn expand_predefined_returns_each_variant() {
        let configs = expand("PreviewScreenSizes", &[], &[]);
        assert_eq!(configs, predefined("PreviewScreenSizes").unwrap());
    }

    #[test]
    fn expand_plain_preview_keeps_params() {
        let configs = expand("Preview", &params(&[("showBackground", "true")]), &[]);
        assert_eq!(configs.len(), 1);
        assert_eq!(configs[0].name, "Preview");
        assert_eq!(configs[0].params, params(&[("showBackground", "true")]));
    }

    #[test]
    fn expand_all_dedupes_repeated_annotations() {
        let text = "\
@Preview(showBackground = true)
@Preview(showBackground = true)
@PreviewLightDark
";
        let all = expand_all(text);
        assert_eq!(all.len(), 3);
        assert_eq!(all[0].name, "Preview");
        assert_eq!(all[1].name, "PreviewLightDark#1");
        assert_eq!(all[2].name, "PreviewLightDark#2");
    }

    #[test]
    fn labels_name_with_index_and_params() {
        let config = PreviewConfig {
            name: "PreviewScreenSizes#1".to_string(),
            params: params(&[("widthDp", "360"), ("heightDp", "640")]),
        };
        assert_eq!(
            label(&config),
            "@PreviewScreenSizes#1 [widthDp=360, heightDp=640]"
        );

        let plain = PreviewConfig {
            name: "Preview".to_string(),
            params: Vec::new(),
        };
        assert_eq!(label(&plain), "@Preview#1 []");
    }

    fn file(path: &str, text: &str) -> (String, String) {
        (path.to_string(), text.to_string())
    }

    #[test]
    fn collect_customs_reads_every_file_and_keeps_first() {
        let files = vec![
            file(
                "Theme.kt",
                "annotation class ThemePreviews {\n    @Preview(uiMode = \"night\")\n}\n",
            ),
            file(
                "Other.kt",
                "annotation class ThemePreviews {\n    @Preview(uiMode = \"normal\")\n}\n",
            ),
            file(
                "Sizes.kt",
                "annotation class SizePreviews {\n    @Preview(widthDp = 360)\n}\n",
            ),
        ];
        let customs = collect_customs(&files);
        assert_eq!(customs.len(), 2);
        assert_eq!(customs[0].0, "ThemePreviews");
        assert_eq!(customs[0].1, params(&[("uiMode", "\"night\"")]));
        assert_eq!(customs[1].0, "SizePreviews");
    }

    #[test]
    fn expand_across_uses_definition_from_another_file() {
        let files = vec![
            file("Use.kt", "@ThemePreviews(fontScale = 2.0)\n"),
            file(
                "Theme.kt",
                "annotation class ThemePreviews {\n    @Preview(uiMode = \"night\")\n}\n",
            ),
        ];
        let configs = expand_across(
            &files,
            "ThemePreviews",
            &params(&[("fontScale", "2.0")]),
        );
        assert_eq!(configs.len(), 1);
        assert_eq!(configs[0].name, "ThemePreviews");
        assert_eq!(
            configs[0].params,
            params(&[("uiMode", "\"night\""), ("fontScale", "2.0")])
        );
    }

    #[test]
    fn expand_across_still_expands_predefined() {
        let files = vec![file("Empty.kt", "")];
        let configs = expand_across(&files, "PreviewLightDark", &[]);
        assert_eq!(configs, predefined("PreviewLightDark").unwrap());
    }

    #[test]
    fn unresolved_checks_predefined_and_all_files() {
        let files = vec![
            file("Use.kt", ""),
            file(
                "Theme.kt",
                "annotation class ThemePreviews {\n    @Preview(uiMode = \"night\")\n}\n",
            ),
        ];
        assert!(!unresolved(&files, "PreviewLightDark"));
        assert!(!unresolved(&files, "@ThemePreviews"));
        assert!(unresolved(&files, "ThemeNope"));
    }

    #[test]
    fn summary_counts_configurations() {
        let configs = predefined("PreviewScreenSizes").unwrap();
        assert_eq!(configs.len(), 2);
        assert_eq!(summary(&configs), "2 preview configuration(s)");
        assert_eq!(summary(&[]), "0 preview configuration(s)");
    }

    #[test]
    fn expand_all_includes_custom_annotation_uses() {
        let text = "\
annotation class ThemePreviews {
    @Preview(uiMode = \"night\")
}
@ThemePreviews(fontScale = 2.0)
@Composable
fun Screen() {}
";
        let all = expand_all(text);
        assert!(all.iter().any(|config| config.name == "ThemePreviews"
            && config.params == params(&[("uiMode", "\"night\""), ("fontScale", "2.0")])));
        // Ordinary annotations are not previews.
        assert!(!all.iter().any(|config| config.name == "Composable"));
    }

    #[test]
    fn expand_all_across_uses_an_imported_definition() {
        let files = vec![
            file(
                "Screen.kt",
                "@ThemePreviews(fontScale = 2.0)\n@Composable\nfun Screen() {}\n",
            ),
            file(
                "Theme.kt",
                "annotation class ThemePreviews {\n    @Preview(uiMode = \"night\")\n}\n",
            ),
        ];
        let all = expand_all_across(&files);
        assert!(all.iter().any(|config| config.name == "ThemePreviews"
            && config.params == params(&[("uiMode", "\"night\""), ("fontScale", "2.0")])));
        // The definition file's @Preview expands once, not once per file.
        assert_eq!(
            all.iter().filter(|config| config.name == "Preview").count(),
            1
        );
    }

    #[test]
    fn expand_all_across_dedupes_across_files() {
        let files = vec![
            file("A.kt", "@Preview(showBackground = true)\n"),
            file("B.kt", "@Preview(showBackground = true)\n"),
        ];
        assert_eq!(expand_all_across(&files).len(), 1);
    }

    #[test]
    fn custom_variants_keep_each_preview() {
        let text = "\
annotation class ThemePreviews {
    @Preview(uiMode = \"normal\")
    @Preview(uiMode = \"night\")
}
";
        let variants = custom_variants(text);
        assert_eq!(variants.len(), 2);
        assert!(variants.iter().all(|(name, _)| name == "ThemePreviews"));

        // expand numbers the repeated name instead of merging the entries.
        let configs = expand("ThemePreviews", &[], &variants);
        assert_eq!(configs.len(), 2);
        assert_eq!(configs[0].name, "ThemePreviews#1");
        assert_eq!(configs[1].name, "ThemePreviews#2");
        assert_eq!(configs[0].params, params(&[("uiMode", "\"normal\"")]));
        assert_eq!(configs[1].params, params(&[("uiMode", "\"night\"")]));

        // The project-wide form deduplicates identical entries.
        let files = vec![
            file("Theme.kt", text),
            file("Copy.kt", text),
        ];
        assert_eq!(collect_variants(&files).len(), 2);
    }
}
