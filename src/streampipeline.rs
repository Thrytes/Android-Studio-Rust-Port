//! Java Stream pipeline debugging: parse a chained stream expression, replay
//! it over sample elements, and report what a filter discarded.
//!
//! This module is deliberately self-contained (it has no `crate::` references),
//! so `rustc --test src/streampipeline.rs` can compile it as its own crate root.

/// One chained call in a stream expression, such as `filter(x -> x > 2)`.
pub struct Stage {
    /// Name of the call, including any dotted receiver (`list.stream`).
    pub name: String,
    /// Text between the parentheses, without the surrounding whitespace.
    pub argument: Option<String>,
}

/// Parses every call in a chained expression, in order.
///
/// `list.stream().filter(x -> x > 2).collect()` yields three stages named
/// `list.stream`, `filter` and `collect`.
pub fn parse(text: &str) -> Vec<Stage> {
    let bytes = text.as_bytes();
    let mut stages = Vec::new();
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] != b'(' {
            index += 1;
            continue;
        }

        // Find the matching ')' so arguments such as
        // `collect(Collectors.toList())` stay in one stage instead of being cut
        // at the inner call.
        let mut depth = 0usize;
        let mut close = None;
        for (offset, &byte) in bytes[index..].iter().enumerate() {
            match byte {
                b'(' => depth += 1,
                b')' => {
                    depth -= 1;
                    if depth == 0 {
                        close = Some(index + offset);
                        break;
                    }
                }
                _ => {}
            }
        }
        let Some(close) = close else {
            // Unbalanced text: nothing after this point can be parsed reliably.
            break;
        };

        let name = call_name(text, index);
        let argument = text[index + 1..close].trim();
        if !name.is_empty() {
            stages.push(Stage {
                name: name.to_string(),
                argument: if argument.is_empty() {
                    None
                } else {
                    Some(argument.to_string())
                },
            });
        }
        index = close + 1;
    }
    stages
}

/// Walks backwards from `open` to the dotted selector that names the call.
///
/// The receiver is kept in the name (`list.stream`), so a source call stays a
/// single stage instead of inventing a stage for the bare variable `list`.
fn call_name(text: &str, open: usize) -> &str {
    let bytes = text.as_bytes();
    let mut start = open;
    // Whitespace between the name and '(' is not part of the name.
    while start > 0 && bytes[start - 1].is_ascii_whitespace() {
        start -= 1;
    }
    let end = start;
    while start > 0 {
        let byte = bytes[start - 1];
        if byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'$' | b'.') {
            start -= 1;
        } else {
            break;
        }
    }
    // A dot that separates this call from the previous one is not part of the
    // name: `foo().filter(...)` names the stage `filter`, not `.filter`.
    text[start..end].trim_start_matches('.')
}

/// Evaluates one Java predicate against a single element.
///
/// Supports `x > N`, `x < N`, `x >= N`, `x <= N`, `x == N`, `x != N` on integer
/// values, plus `x != null` on any value. Returns `None` when the predicate is
/// not one of these forms or the element is not an integer where one is needed.
pub fn predicate_holds(predicate: &str, value: &str) -> Option<bool> {
    let body = lambda_body(predicate);
    // Only predicates written against the lambda parameter `x` are understood.
    let rest = body.strip_prefix('x')?.trim_start();

    // Null checks compare the raw text, so they also work for non-numeric items.
    if let Some(operand) = rest.strip_prefix("!=") {
        if operand.trim() == "null" {
            return Some(value.trim() != "null");
        }
    }

    // Two-character operators must be tried before their one-character prefix.
    let (operator, operand) = if let Some(operand) = rest.strip_prefix(">=") {
        (">=", operand)
    } else if let Some(operand) = rest.strip_prefix("<=") {
        ("<=", operand)
    } else if let Some(operand) = rest.strip_prefix("==") {
        ("==", operand)
    } else if let Some(operand) = rest.strip_prefix("!=") {
        ("!=", operand)
    } else if let Some(operand) = rest.strip_prefix('>') {
        (">", operand)
    } else if let Some(operand) = rest.strip_prefix('<') {
        ("<", operand)
    } else {
        return None;
    };

    let left: i64 = value.trim().parse().ok()?;
    let right: i64 = operand.trim().parse().ok()?;
    Some(match operator {
        ">" => left > right,
        "<" => left < right,
        ">=" => left >= right,
        "<=" => left <= right,
        "==" => left == right,
        "!=" => left != right,
        _ => unreachable!("operator table covers every branch"),
    })
}

/// Drops the Java lambda header (`x ->`) from a stage argument.
fn lambda_body(argument: &str) -> &str {
    let trimmed = argument.trim();
    match trimmed.split_once("->") {
        Some((_, body)) => body.trim(),
        None => trimmed,
    }
}

/// Replays `stages` over `items`, returning the elements after each stage.
pub fn evaluate(stages: &[Stage], items: &[String]) -> Vec<(String, Vec<String>)> {
    let mut current = items.to_vec();
    let mut result = Vec::with_capacity(stages.len());
    for stage in stages {
        current = match stage.name.as_str() {
            "filter" => current
                .into_iter()
                .filter(|item| keeps(stage, item))
                .collect(),
            "map" => current
                .into_iter()
                .map(|item| mapped(stage, &item))
                .collect(),
            // Source, collect and every other stage leave the elements alone.
            _ => current,
        };
        result.push((stage.name.clone(), current.clone()));
    }
    result
}

/// Whether a filter stage keeps `item`.
fn keeps(stage: &Stage, item: &str) -> bool {
    stage
        .argument
        .as_deref()
        .and_then(|predicate| predicate_holds(predicate, item))
        // An unsupported predicate must not silently discard elements.
        .unwrap_or(true)
}

/// Applies a simple `x * N` or `x + N` map stage, or passes the item through.
fn mapped(stage: &Stage, item: &str) -> String {
    let Some(argument) = stage.argument.as_deref() else {
        return item.to_string();
    };
    let body = lambda_body(argument);
    let Some(rest) = body.strip_prefix('x') else {
        return item.to_string();
    };
    let rest = rest.trim_start();
    let (operator, operand) = if let Some(operand) = rest.strip_prefix('*') {
        ('*', operand)
    } else if let Some(operand) = rest.strip_prefix('+') {
        ('+', operand)
    } else {
        return item.to_string();
    };
    let (Ok(value), Ok(operand)) = (item.trim().parse::<i64>(), operand.trim().parse::<i64>())
    else {
        return item.to_string();
    };
    match operator {
        '*' => (value * operand).to_string(),
        '+' => (value + operand).to_string(),
        _ => item.to_string(),
    }
}

/// Elements dropped by the first filter stage.
pub fn discarded(stages: &[Stage], items: &[String]) -> Vec<String> {
    let Some(filter) = stages.iter().find(|stage| stage.name == "filter") else {
        return Vec::new();
    };
    items
        .iter()
        .filter(|item| !keeps(filter, item))
        .cloned()
        .collect()
}

/// One-line report of how many elements the first filter discarded.
pub fn summary(stages: &[Stage], items: &[String]) -> String {
    format!(
        "filter discarded {} of {} element(s)",
        discarded(stages, items).len(),
        items.len()
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn strings(values: &[&str]) -> Vec<String> {
        values.iter().map(|value| value.to_string()).collect()
    }

    #[test]
    fn parse_three_stages() {
        let stages = parse("list.stream().filter(x -> x > 2).map(x -> x * 2)");
        assert_eq!(stages.len(), 3);
        assert_eq!(stages[0].name, "list.stream");
        assert_eq!(stages[0].argument, None);
        assert_eq!(stages[1].name, "filter");
        assert_eq!(stages[1].argument.as_deref(), Some("x -> x > 2"));
        assert_eq!(stages[2].name, "map");
        assert_eq!(stages[2].argument.as_deref(), Some("x -> x * 2"));
    }

    #[test]
    fn filter_predicate_keeps_match() {
        assert_eq!(predicate_holds("x -> x > 2", "5"), Some(true));
    }

    #[test]
    fn filter_predicate_drops_non_match() {
        assert_eq!(predicate_holds("x -> x > 2", "1"), Some(false));
    }

    #[test]
    fn map_multiplies() {
        let stages = parse("list.stream().map(x -> x * 3)");
        let input = strings(&["2", "5"]);
        let result = evaluate(&stages, &input);
        assert_eq!(result.last().unwrap().1, strings(&["6", "15"]));
    }

    #[test]
    fn discarded_items_from_first_filter() {
        let stages = parse("list.stream().filter(x -> x > 2).map(x -> x * 2)");
        let input = strings(&["1", "2", "3", "4"]);
        assert_eq!(discarded(&stages, &input), strings(&["1", "2"]));
    }

    #[test]
    fn evaluate_stages() {
        let stages = parse("list.stream().filter(x -> x > 2).map(x -> x * 10)");
        let input = strings(&["1", "2", "3", "4"]);
        let result = evaluate(&stages, &input);
        assert_eq!(result.len(), 3);
        assert_eq!(result[0], ("list.stream".to_string(), input.clone()));
        assert_eq!(result[1], ("filter".to_string(), strings(&["3", "4"])));
        assert_eq!(result[2], ("map".to_string(), strings(&["30", "40"])));
    }

    #[test]
    fn predicate_forms() {
        assert_eq!(predicate_holds("x > 2", "3"), Some(true));
        assert_eq!(predicate_holds("x > 2", "2"), Some(false));
        assert_eq!(predicate_holds("x < 5", "4"), Some(true));
        assert_eq!(predicate_holds("x >= 3", "3"), Some(true));
        assert_eq!(predicate_holds("x <= 3", "4"), Some(false));
        assert_eq!(predicate_holds("x == 3", "3"), Some(true));
        assert_eq!(predicate_holds("x != 3", "3"), Some(false));
        assert_eq!(predicate_holds("x != null", "abc"), Some(true));
        assert_eq!(predicate_holds("x != null", "null"), Some(false));
        // The lambda header from a parsed filter stage is accepted too.
        assert_eq!(predicate_holds("x -> x > 2", "5"), Some(true));
    }

    #[test]
    fn unsupported_predicates_are_none() {
        assert_eq!(predicate_holds("x.contains(2)", "3"), None);
        assert_eq!(predicate_holds("x > 2", "abc"), None);
        assert_eq!(predicate_holds("y > 2", "3"), None);
        assert_eq!(predicate_holds("", "3"), None);
    }

    #[test]
    fn summary_counts_discarded() {
        let stages = parse("list.stream().filter(x -> x > 2).collect()");
        let input = strings(&["1", "2", "3", "4", "5"]);
        assert_eq!(
            summary(&stages, &input),
            "filter discarded 2 of 5 element(s)"
        );
    }

    #[test]
    fn empty_inputs() {
        assert!(parse("").is_empty());
        assert!(evaluate(&[], &[]).is_empty());
        assert!(discarded(&[], &[]).is_empty());
        assert_eq!(summary(&[], &[]), "filter discarded 0 of 0 element(s)");
    }
}
