//! Placeholder expansion for run configurations, file templates and build tasks.
//!
//! Two forms are understood: `$name` and `${name}`, where `name` starts with a
//! letter or underscore and continues with letters, digits or underscores.
//! `$$` produces a literal dollar sign. Unknown placeholders are left untouched
//! so a later pass, or the user, can still recognise them.

/// One placeholder occurrence, or the `$$` escape, found in a template.
struct Found<'a> {
    /// Byte offset of the leading `$`.
    start: usize,
    /// Byte offset just past the token.
    end: usize,
    /// Placeholder name, or `None` for the `$$` escape.
    name: Option<&'a str>,
}

/// Expands every placeholder that has a value, leaving the rest literal.
///
/// `values` is searched in order and the first matching key wins, which lets a
/// specific configuration entry shadow a broader one. `$$` always becomes a
/// single `$`, even when no values are supplied.
pub fn expand(template: &str, values: &[(String, String)]) -> String {
    let mut expanded = String::with_capacity(template.len());
    let mut copied = 0;

    for found in Occurrences::new(template) {
        expanded.push_str(&template[copied..found.start]);
        match found.name {
            Some(name) => match lookup(values, name) {
                Some(value) => expanded.push_str(value),
                // Keep the original spelling (`$name` or `${name}`) intact.
                None => expanded.push_str(&template[found.start..found.end]),
            },
            None => expanded.push('$'),
        }
        copied = found.end;
    }

    expanded.push_str(&template[copied..]);
    expanded
}

/// Lists placeholder names once each, in the order they first appear.
///
/// The `$$` escape is not a placeholder, but undefined names are included:
/// this reports what the template refers to, not what happens to be defined.
pub fn placeholders(template: &str) -> Vec<String> {
    let mut names: Vec<String> = Vec::new();
    for found in Occurrences::new(template) {
        if let Some(name) = found.name {
            if !names.iter().any(|existing| existing.as_str() == name) {
                names.push(name.to_string());
            }
        }
    }
    names
}

/// Lists placeholder names that have no entry in `values`.
///
/// An empty value still counts as defined; only an absent key is missing.
pub fn missing(template: &str, values: &[(String, String)]) -> Vec<String> {
    placeholders(template)
        .into_iter()
        .filter(|name| lookup(values, name).is_none())
        .collect()
}

/// Returns the first value registered for `name`.
fn lookup<'a>(values: &'a [(String, String)], name: &str) -> Option<&'a str> {
    values
        .iter()
        .find(|(key, _)| key.as_str() == name)
        .map(|(_, value)| value.as_str())
}

/// Iterator over the placeholder occurrences of a template.
struct Occurrences<'a> {
    template: &'a str,
    cursor: usize,
}

impl<'a> Occurrences<'a> {
    fn new(template: &'a str) -> Self {
        Self { template, cursor: 0 }
    }
}

impl<'a> Iterator for Occurrences<'a> {
    type Item = Found<'a>;

    fn next(&mut self) -> Option<Self::Item> {
        let found = find_next(self.template, self.cursor)?;
        // Resume after the whole token: the second `$` of `$$` must never be
        // reconsidered as the start of a placeholder.
        self.cursor = found.end;
        Some(found)
    }
}

/// Finds the next placeholder or `$$` escape at or after `from`.
fn find_next(template: &str, from: usize) -> Option<Found<'_>> {
    let bytes = template.as_bytes();
    let mut index = from;

    while index < bytes.len() {
        if bytes[index] != b'$' {
            index += 1;
            continue;
        }

        // `$$` is an escape, and consuming both dollars keeps `$$name` from
        // turning into a placeholder after the first dollar is dropped.
        if bytes.get(index + 1) == Some(&b'$') {
            return Some(Found {
                start: index,
                end: index + 2,
                name: None,
            });
        }

        if bytes.get(index + 1) == Some(&b'{') {
            // The closing brace cannot be part of an identifier, so the first
            // one after `${` is the only candidate terminator.
            if let Some(offset) = template[index + 2..].find('}') {
                let name_end = index + 2 + offset;
                let name = &template[index + 2..name_end];
                if is_identifier(name) {
                    return Some(Found {
                        start: index,
                        end: name_end + 1,
                        name: Some(name),
                    });
                }
            }
            // Not a placeholder after all: keep the `$` as text and keep
            // scanning so a nested `$...` inside the braces can still expand.
            index += 1;
            continue;
        }

        if bytes
            .get(index + 1)
            .is_some_and(|byte| is_identifier_start(*byte))
        {
            let mut end = index + 2;
            while bytes
                .get(end)
                .is_some_and(|byte| is_identifier_continue(*byte))
            {
                end += 1;
            }
            return Some(Found {
                start: index,
                end,
                name: Some(&template[index + 1..end]),
            });
        }

        // A lone `$` (end of input, space, punctuation, digit, ...) is text.
        index += 1;
    }

    None
}

/// Whether `name` is a complete identifier: `${...}` uses the same rule as `$...`.
fn is_identifier(name: &str) -> bool {
    let mut bytes = name.bytes();
    match bytes.next() {
        Some(first) => is_identifier_start(first) && bytes.all(is_identifier_continue),
        None => false,
    }
}

fn is_identifier_start(byte: u8) -> bool {
    byte == b'_' || byte.is_ascii_alphabetic()
}

fn is_identifier_continue(byte: u8) -> bool {
    is_identifier_start(byte) || byte.is_ascii_digit()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn values(pairs: &[(&str, &str)]) -> Vec<(String, String)> {
        pairs
            .iter()
            .map(|(key, value)| (key.to_string(), value.to_string()))
            .collect()
    }

    #[test]
    fn expands_both_forms() {
        let values = values(&[("name", "Ada"), ("role", "engineer")]);
        assert_eq!(
            expand("Hello ${name}, you are $role.", &values),
            "Hello Ada, you are engineer."
        );
    }

    #[test]
    fn unknown_placeholders_stay_literal() {
        let values = values(&[("known", "yes")]);
        assert_eq!(
            expand("${known} $unknown ${also_unknown}", &values),
            "yes $unknown ${also_unknown}"
        );
    }

    #[test]
    fn double_dollar_is_an_escape() {
        let values = values(&[("name", "Ada")]);
        assert_eq!(expand("$${name} costs $$5", &values), "${name} costs $5");
        // The second `$` of `$$` must not start a placeholder.
        assert_eq!(expand("$$name", &values), "$name");
    }

    #[test]
    fn repeated_placeholder_is_expanded_everywhere() {
        let values = values(&[("x", "1")]);
        assert_eq!(expand("$x ${x} $x", &values), "1 1 1");
    }

    #[test]
    fn first_matching_value_wins() {
        let values = values(&[("x", "first"), ("x", "second")]);
        assert_eq!(expand("$x", &values), "first");
    }

    #[test]
    fn placeholders_are_unique_in_first_seen_order() {
        assert_eq!(
            placeholders("$b ${a} $b ${c} $a"),
            vec!["b".to_string(), "a".to_string(), "c".to_string()]
        );
    }

    #[test]
    fn missing_reports_only_undefined_names() {
        let values = values(&[("a", "1"), ("c", "")]);
        assert_eq!(missing("$a $b ${c} $b", &values), vec!["b".to_string()]);
    }

    #[test]
    fn empty_values_still_count_as_defined() {
        let values = values(&[("empty", "")]);
        assert_eq!(expand("[$empty]", &values), "[]");
        assert!(missing("$empty", &values).is_empty());
    }

    #[test]
    fn empty_template_and_empty_values() {
        assert_eq!(expand("", &[]), "");
        assert!(placeholders("").is_empty());
        assert!(missing("", &[]).is_empty());
    }

    #[test]
    fn lone_dollar_and_incomplete_braces_stay_literal() {
        assert_eq!(expand("cost $ 5", &[]), "cost $ 5");
        assert_eq!(expand("${unfinished", &[]), "${unfinished");
        assert_eq!(expand("${not-an-ident}", &[]), "${not-an-ident}");
    }
}
