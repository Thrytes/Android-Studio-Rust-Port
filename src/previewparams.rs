//! Preview parameter providers: expand `@PreviewParameter` samples into render jobs.
//!
//! Catalog item RS-147. A `PreviewParameterProvider` supplies a sequence of
//! sample values for one preview parameter, and the preview must be rendered
//! once per value. This module reads provider declarations and preview
//! annotations from Kotlin source text and turns them into [`RenderJob`]s.
//! Nothing is rendered here: a job only describes what a preview surface would
//! draw.

/// One `PreviewParameterProvider` declaration found in source text.
///
/// `values` keeps each sample expression exactly as written, because the
/// expression is Kotlin code and only the renderer can evaluate it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParameterProvider {
    /// Class name as declared, e.g. `FooProvider`.
    pub name: String,
    /// Raw sample expressions, in declaration order.
    pub values: Vec<String>,
}

/// Find every `PreviewParameterProvider` class in `text`.
///
/// The class name comes from the `class FooProvider` declaration and the
/// samples from `override val values = sequenceOf(...)` or `listOf(...)`.
/// Commas inside a sample expression (e.g. `Foo(1, 2)`) do not split a value.
/// A provider declared twice keeps its first declaration.
pub fn parse(text: &str) -> Vec<ParameterProvider> {
    let lines: Vec<&str> = text.lines().collect();
    let mut providers: Vec<ParameterProvider> = Vec::new();
    let mut index = 0;

    while index < lines.len() {
        if !declares_class(lines[index]) {
            index += 1;
            continue;
        }

        // A Kotlin class header can wrap over several lines before its body
        // opens; join them so `PreviewParameterProvider` on a continuation
        // line still counts as implementing the interface.
        let mut header = lines[index].trim().to_string();
        let mut header_end = index;
        while !header.contains('{')
            && header_end + 1 < lines.len()
            && !declares_class(lines[header_end + 1])
            && header_end - index < 8
        {
            header_end += 1;
            header.push(' ');
            header.push_str(lines[header_end].trim());
        }

        if !header.contains("PreviewParameterProvider") {
            index = header_end + 1;
            continue;
        }

        let Some(name) = class_name(&header) else {
            index = header_end + 1;
            continue;
        };

        // Values live in the class body. Stop at the next class so one
        // provider cannot steal another provider's samples.
        let mut values = Vec::new();
        let mut cursor = header_end;
        while cursor < lines.len() {
            let line = if cursor == header_end {
                header.as_str()
            } else {
                lines[cursor].trim()
            };
            if cursor > header_end && declares_class(line) {
                break;
            }
            if let Some(position) = line.find("override val values") {
                // The expression may wrap; join until parentheses balance so
                // the whole `sequenceOf(...)` body is available.
                let mut expression = line[position..].to_string();
                let mut end = cursor;
                while open_parens(&expression) > 0 && end + 1 < lines.len() {
                    end += 1;
                    expression.push(' ');
                    expression.push_str(lines[end].trim());
                }
                if let Some(body) = values_body(&expression) {
                    values = split_top_level(body)
                        .into_iter()
                        .map(str::trim)
                        .filter(|value| !value.is_empty())
                        .map(str::to_string)
                        .collect();
                }
                break;
            }
            cursor += 1;
        }

        // Dedupe by name: the first declaration is the one an annotation
        // resolves against when a file repeats a provider.
        if !providers.iter().any(|provider| provider.name == name) {
            providers.push(ParameterProvider {
                name: name.to_string(),
                values,
            });
        }
        index = header_end + 1;
    }

    providers
}

/// Read a `@PreviewParameter(...)` annotation.
///
/// Returns the provider class name and the sample limit. The limit defaults to
/// `u32::MAX` because the annotation omits it when every sample should render.
/// `None` means the annotation does not name a provider.
pub fn preview_parameter(annotation: &str) -> Option<(String, u32)> {
    let start = annotation.find("@PreviewParameter")?;
    let rest = &annotation[start + "@PreviewParameter".len()..];
    let open = rest.find('(')?;
    let body = annotation_body(&rest[open + 1..]);

    let mut provider = None;
    let mut limit = u32::MAX;
    for part in split_top_level(body) {
        let part = part.trim();
        if part.is_empty() {
            continue;
        }
        match part.find('=') {
            Some(equals) => {
                let key = part[..equals].trim();
                let value = part[equals + 1..].trim();
                match key {
                    "limit" => limit = value.parse().unwrap_or(u32::MAX),
                    "provider" => provider = class_reference(value),
                    // Other annotation arguments do not affect sampling.
                    _ => {}
                }
            }
            // The first positional argument is the provider class.
            None if provider.is_none() => provider = class_reference(part),
            None => {}
        }
    }

    provider.map(|name| (name, limit))
}

/// Sample values for provider `name`, capped at `limit`.
///
/// An unknown provider yields no samples, which lets callers fall back to a
/// single preview without parameters.
pub fn samples(providers: &[ParameterProvider], name: &str, limit: u32) -> Vec<String> {
    let Some(provider) = providers.iter().find(|provider| provider.name == name) else {
        return Vec::new();
    };
    provider
        .values
        .iter()
        .take(limit as usize)
        .cloned()
        .collect()
}

/// One preview render: `preview` drawn with one parameter `sample`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RenderJob {
    /// Preview function name.
    pub preview: String,
    /// Raw sample expression; empty when the preview has no provider.
    pub sample: String,
    /// Position of the sample in the provider sequence.
    pub index: u32,
}

/// Expand `annotation` into one render job per sample value.
///
/// A preview without a provider still needs one render, so it gets a single
/// job with an empty sample. The same fallback applies when the annotation
/// names a provider that is not in `providers`.
pub fn jobs(preview: &str, annotation: &str, providers: &[ParameterProvider]) -> Vec<RenderJob> {
    let samples = match preview_parameter(annotation) {
        Some((name, limit)) => samples(providers, &name, limit),
        None => Vec::new(),
    };

    if samples.is_empty() {
        return vec![RenderJob {
            preview: preview.to_string(),
            sample: String::new(),
            index: 0,
        }];
    }

    samples
        .into_iter()
        .enumerate()
        .map(|(index, sample)| RenderJob {
            preview: preview.to_string(),
            sample,
            index: index as u32,
        })
        .collect()
}

/// One-line job count, e.g. `3 render jobs for MainScreen`.
pub fn summary(jobs: &[RenderJob]) -> String {
    match jobs.first() {
        Some(job) => format!("{} render jobs for {}", jobs.len(), job.preview),
        None => "0 render jobs".to_string(),
    }
}

/// Whether this line declares a Kotlin class (comments excluded).
fn declares_class(line: &str) -> bool {
    let line = line.trim();
    if line.starts_with("//") || line.starts_with('*') || line.starts_with("/*") {
        return false;
    }
    line.split_whitespace().any(|token| token == "class")
}

/// The name after the `class` keyword, e.g. `FooProvider` in `class FooProvider : ...`.
fn class_name(header: &str) -> Option<&str> {
    let mut tokens = header.split_whitespace();
    while let Some(token) = tokens.next() {
        if token != "class" {
            continue;
        }
        let next = tokens.next()?;
        let end = next
            .find(|ch: char| !(ch.is_alphanumeric() || ch == '_'))
            .unwrap_or(next.len());
        if end == 0 {
            return None;
        }
        return Some(&next[..end]);
    }
    None
}

/// `com.example.FooProvider::class` -> `FooProvider`.
fn class_reference(expression: &str) -> Option<String> {
    let expression = expression.trim();
    let base = expression.split("::").next()?.trim();
    let simple = base.rsplit('.').next().unwrap_or(base).trim();
    let simple = simple.split('<').next().unwrap_or(simple).trim();
    if simple.is_empty() {
        None
    } else {
        Some(simple.to_string())
    }
}

/// The body of the first `sequenceOf(...)` or `listOf(...)` in a values line.
fn values_body(text: &str) -> Option<&str> {
    let equals = text.find('=')?;
    let expression = &text[equals + 1..];
    // Pick whichever factory appears first; a provider may use either.
    let sequence = expression.find("sequenceOf");
    let list = expression.find("listOf");
    let call = match (sequence, list) {
        (Some(a), Some(b)) if a < b => "sequenceOf",
        (Some(_), Some(_)) => "listOf",
        (Some(_), None) => "sequenceOf",
        (None, Some(_)) => "listOf",
        (None, None) => return None,
    };
    call_body(expression, call)
}

/// The text between the parentheses of `call(...)`.
fn call_body<'a>(text: &'a str, call: &str) -> Option<&'a str> {
    let start = text.find(call)?;
    let after = &text[start + call.len()..];
    let open = after.find('(')?;
    let body = &after[open + 1..];
    let mut depth = 1usize;
    let mut quote: Option<char> = None;
    let mut escaped = false;

    for (index, ch) in body.char_indices() {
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
                    return Some(&body[..index]);
                }
            }
            _ => {}
        }
    }
    // Unbalanced source still yields the text we have; the caller can decide.
    Some(body)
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_one_provider() {
        let text = "\
class FooProvider : PreviewParameterProvider<Foo> {
    override val values = sequenceOf(Foo(1), Foo(2))
}
";
        let providers = parse(text);
        assert_eq!(providers.len(), 1);
        assert_eq!(providers[0].name, "FooProvider");
        assert_eq!(providers[0].values, vec!["Foo(1)", "Foo(2)"]);
    }

    #[test]
    fn parses_two_classes() {
        let text = "\
class FooProvider : PreviewParameterProvider<Foo> {
    override val values = sequenceOf(Foo(1))
}

class BarProvider : PreviewParameterProvider<Bar> {
    override val values = listOf(Bar(10), Bar(20))
}
";
        let providers = parse(text);
        assert_eq!(providers.len(), 2);
        assert_eq!(providers[0].name, "FooProvider");
        assert_eq!(providers[1].name, "BarProvider");
        assert_eq!(providers[1].values, vec!["Bar(10)", "Bar(20)"]);
    }

    #[test]
    fn parses_sequence_of_and_list_of() {
        let text = "\
class SeqProvider : PreviewParameterProvider<Int> {
    override val values = sequenceOf(1, 2, 3)
}
class ListProvider : PreviewParameterProvider<String> {
    override val values = listOf(\"a\", \"b\")
}
";
        let providers = parse(text);
        assert_eq!(providers[0].values, vec!["1", "2", "3"]);
        assert_eq!(providers[1].values, vec!["\"a\"", "\"b\""]);
    }

    #[test]
    fn splits_only_top_level_commas() {
        let text = "\
class PairProvider : PreviewParameterProvider<Pair> {
    override val values = listOf(Pair(1, 2), Pair(3, 4))
}
";
        assert_eq!(parse(text)[0].values, vec!["Pair(1, 2)", "Pair(3, 4)"]);
    }

    #[test]
    fn dedupes_providers_by_name() {
        let text = "\
class FooProvider : PreviewParameterProvider<Foo> {
    override val values = sequenceOf(Foo(1))
}
class FooProvider : PreviewParameterProvider<Foo> {
    override val values = sequenceOf(Foo(2))
}
";
        let providers = parse(text);
        assert_eq!(providers.len(), 1);
        assert_eq!(providers[0].values, vec!["Foo(1)"]);
    }

    #[test]
    fn reads_multiline_values() {
        let text = "\
class FooProvider : PreviewParameterProvider<Foo> {
    override val values = sequenceOf(
        Foo(1),
        Foo(2),
    )
}
";
        assert_eq!(parse(text)[0].values, vec!["Foo(1)", "Foo(2)"]);
    }

    #[test]
    fn preview_parameter_reads_limit() {
        assert_eq!(
            preview_parameter("@PreviewParameter(FooProvider::class, limit = 2)"),
            Some(("FooProvider".to_string(), 2))
        );
    }

    #[test]
    fn preview_parameter_defaults_limit() {
        assert_eq!(
            preview_parameter("@PreviewParameter(FooProvider::class)"),
            Some(("FooProvider".to_string(), u32::MAX))
        );
    }

    #[test]
    fn preview_parameter_ignores_other_annotations() {
        assert_eq!(preview_parameter("@Preview(showBackground = true)"), None);
    }

    #[test]
    fn samples_cap_at_limit() {
        let providers = vec![ParameterProvider {
            name: "FooProvider".to_string(),
            values: vec![
                "Foo(1)".to_string(),
                "Foo(2)".to_string(),
                "Foo(3)".to_string(),
            ],
        }];
        assert_eq!(
            samples(&providers, "FooProvider", 2),
            vec!["Foo(1)", "Foo(2)"]
        );
    }

    #[test]
    fn unknown_provider_has_no_samples() {
        let providers = vec![ParameterProvider {
            name: "FooProvider".to_string(),
            values: vec!["Foo(1)".to_string()],
        }];
        assert!(samples(&providers, "MissingProvider", u32::MAX).is_empty());
    }

    #[test]
    fn jobs_one_per_sample() {
        let providers = vec![ParameterProvider {
            name: "FooProvider".to_string(),
            values: vec!["Foo(1)".to_string(), "Foo(2)".to_string()],
        }];
        let jobs = jobs(
            "MainScreen",
            "@PreviewParameter(FooProvider::class)",
            &providers,
        );
        assert_eq!(jobs.len(), 2);
        assert_eq!(jobs[0].preview, "MainScreen");
        assert_eq!(jobs[0].sample, "Foo(1)");
        assert_eq!(jobs[0].index, 0);
        assert_eq!(jobs[1].index, 1);
    }

    #[test]
    fn jobs_without_provider_render_once() {
        let jobs = jobs("MainScreen", "@Preview", &[]);
        assert_eq!(jobs.len(), 1);
        assert_eq!(jobs[0].sample, "");
        assert_eq!(jobs[0].index, 0);
    }

    #[test]
    fn summary_counts_jobs() {
        let jobs = vec![
            RenderJob {
                preview: "MainScreen".to_string(),
                sample: "Foo(1)".to_string(),
                index: 0,
            },
            RenderJob {
                preview: "MainScreen".to_string(),
                sample: "Foo(2)".to_string(),
                index: 1,
            },
            RenderJob {
                preview: "MainScreen".to_string(),
                sample: "Foo(3)".to_string(),
                index: 2,
            },
        ];
        assert_eq!(summary(&jobs), "3 render jobs for MainScreen");
    }
}
