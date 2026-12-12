//! Named-constant extraction for the Introduce Constant refactoring.
//!
//! A repeated literal is located as whole tokens, its likely type is inferred
//! from the spelling, and the selected occurrences are rewritten to a constant
//! name. Offsets are character offsets, not byte offsets: editor selections use
//! character indices, and matching over `Vec<char>` keeps every range valid for
//! non-ASCII text.

/// One match of a literal in a document.
///
/// `end` is exclusive and `included` records whether the user selected the
/// occurrence for replacement.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Occurrence {
    pub start: usize,
    pub end: usize,
    pub included: bool,
}

/// Characters that continue an identifier or a number.
fn is_token_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// Non-overlapping whole-token occurrences of `literal`, in text order.
///
/// A hit is whole-token when neither neighbour is an identifier or digit
/// character, so `42` does not match inside `142`. An empty literal matches
/// nothing: it would otherwise sit at every character boundary.
pub fn find(text: &str, literal: &str) -> Vec<Occurrence> {
    if literal.is_empty() {
        return Vec::new();
    }
    let haystack: Vec<char> = text.chars().collect();
    let needle: Vec<char> = literal.chars().collect();
    let mut occurrences = Vec::new();
    let mut start = 0;
    while start + needle.len() <= haystack.len() {
        let end = start + needle.len();
        if haystack[start..end] == needle[..] && token_boundaries(&haystack, start, end) {
            occurrences.push(Occurrence {
                start,
                end,
                included: true,
            });
            // Hits never overlap, so resume after the accepted match.
            start = end;
        } else {
            // A rejected candidate can still contain the start of a valid hit.
            start += 1;
        }
    }
    occurrences
}

/// Both sides are boundaries when neither neighbour continues a token.
fn token_boundaries(chars: &[char], start: usize, end: usize) -> bool {
    let before = start.checked_sub(1).map(|index| chars[index]);
    let after = chars.get(end).copied();
    !before.map_or(false, is_token_char) && !after.map_or(false, is_token_char)
}

/// Best-effort type name for a literal, using the target languages' spelling.
///
/// The order matters: `42L` is a Long even though it starts with digits, and a
/// quoted `"true"` is a String, not a Boolean.
pub fn infer_type(literal: &str) -> &'static str {
    let text = literal.trim();
    if is_quoted(text) {
        return "String";
    }
    if text == "true" || text == "false" {
        return "Boolean";
    }
    if is_integer(text) {
        return "Int";
    }
    if is_long(text) {
        return "Long";
    }
    if is_double(text) {
        return "Double";
    }
    "Unknown"
}

/// A literal wrapped in matching single or double quotes.
fn is_quoted(text: &str) -> bool {
    let mut chars = text.chars();
    match (chars.next(), chars.next_back()) {
        (Some(open), Some(close)) => {
            (open == '"' && close == '"') || (open == '\'' && close == '\'')
        }
        _ => false,
    }
}

/// Numeric text without a leading sign, so `-1` and `1` share one path.
fn unsigned(text: &str) -> &str {
    text.strip_prefix('+')
        .or_else(|| text.strip_prefix('-'))
        .unwrap_or(text)
}

/// The first matching suffix, if any. A helper keeps the call sites readable
/// and works on every supported toolchain (no array-pattern dependency).
fn strip_one_of<'a>(text: &'a str, suffixes: &[char]) -> Option<&'a str> {
    suffixes
        .iter()
        .find_map(|&suffix| text.strip_suffix(suffix))
}

fn is_integer(text: &str) -> bool {
    let body = unsigned(text);
    !body.is_empty()
        && body.chars().any(|c| c.is_ascii_digit())
        && body.chars().all(|c| c.is_ascii_digit() || c == '_')
}

fn is_long(text: &str) -> bool {
    let body = unsigned(text);
    match strip_one_of(body, &['L', 'l']) {
        Some(digits) => is_integer(digits),
        None => false,
    }
}

fn is_double(text: &str) -> bool {
    let body = unsigned(text);
    // Java also allows a trailing `f`/`d`; Kotlin does not, but accepting it
    // keeps the inference useful for pasted Java snippets.
    let body = strip_one_of(body, &['f', 'F', 'd', 'D']).unwrap_or(body);
    // Rust's float parser rejects digit separators, so remove them first.
    body.contains('.') && body.replace('_', "").parse::<f64>().is_ok()
}

/// Check that `name` is a non-empty UPPER_SNAKE_CASE identifier.
pub fn validate_name(name: &str) -> Result<(), String> {
    if name.is_empty() {
        return Err("name must not be empty".to_string());
    }
    match name.chars().next() {
        Some(first) if first.is_ascii_uppercase() => {}
        _ => return Err(format!("`{name}` must start with an uppercase letter")),
    }
    if name.ends_with('_') || name.contains("__") {
        return Err(format!(
            "`{name}` must not end with `_` or contain `__`"
        ));
    }
    for c in name.chars() {
        if !(c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_') {
            return Err(format!("`{name}` contains `{c}`; use UPPER_SNAKE_CASE"));
        }
    }
    Ok(())
}

/// Constant declaration for `language`, defaulting to Kotlin.
///
/// Kotlin is the IDE's primary language; only Java needs a different shape
/// (visibility modifiers, an explicit type and a trailing semicolon).
pub fn declaration(name: &str, literal: &str, language: &str) -> String {
    if language.eq_ignore_ascii_case("java") {
        let java_type = match infer_type(literal) {
            "Int" => "int",
            "Long" => "long",
            "Double" => "double",
            "Boolean" => "boolean",
            // Quoted literals infer String; an unrecognised literal is still
            // usable when declared as a String.
            _ => "String",
        };
        format!("private static final {java_type} {name} = {literal};")
    } else {
        format!("private const val {name} = {literal}")
    }
}

/// Rewrite every included occurrence with `name`.
///
/// Ranges are applied from the end so earlier character offsets stay valid.
/// Invalid or overlapping ranges are skipped: a stale occurrence must not
/// corrupt the document.
pub fn replace(text: &str, occurrences: &[Occurrence], name: &str) -> String {
    let mut chars: Vec<char> = text.chars().collect();
    let mut selected: Vec<&Occurrence> = occurrences
        .iter()
        .filter(|occurrence| {
            occurrence.included
                && occurrence.start < occurrence.end
                && occurrence.end <= chars.len()
        })
        .collect();
    selected.sort_by(|left, right| right.start.cmp(&left.start));

    // Start of the range replaced most recently to the right; an earlier
    // occurrence may not reach past it.
    let mut boundary = chars.len();
    for occurrence in selected {
        if occurrence.end > boundary {
            continue;
        }
        // Dropping the returned iterator performs the replacement.
        chars.splice(occurrence.start..occurrence.end, name.chars());
        boundary = occurrence.start;
    }
    chars.into_iter().collect()
}

/// One-line report of how many occurrences were found and selected.
pub fn summary(occurrences: &[Occurrence], name: &str) -> String {
    let selected = occurrences
        .iter()
        .filter(|occurrence| occurrence.included)
        .count();
    format!(
        "{} occurrence(s), {} selected for {}",
        occurrences.len(),
        selected,
        name
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn starts(occurrences: &[Occurrence]) -> Vec<usize> {
        occurrences
            .iter()
            .map(|occurrence| occurrence.start)
            .collect()
    }

    #[test]
    fn find_returns_every_occurrence() {
        let occurrences = find("retry 3 then retry 3", "3");
        assert_eq!(starts(&occurrences), vec![6, 19]);
        assert_eq!(occurrences[0].end, 7);
        assert!(occurrences.iter().all(|occurrence| occurrence.included));
    }

    #[test]
    fn find_accepts_whole_tokens_only() {
        assert_eq!(starts(&find("MAX MAXIMUM MAX_ MAX", "MAX")), vec![0, 17]);
        assert_eq!(starts(&find("142 42", "42")), vec![4]);
        assert!(find("anything", "").is_empty());
    }

    #[test]
    fn find_offsets_are_character_offsets() {
        // `é` is two bytes but one character.
        assert_eq!(starts(&find("é 42 é 42", "42")), vec![2, 7]);
    }

    #[test]
    fn infer_type_reads_literal_spelling() {
        assert_eq!(infer_type("42"), "Int");
        assert_eq!(infer_type("-7"), "Int");
        assert_eq!(infer_type("42L"), "Long");
        assert_eq!(infer_type("3.14"), "Double");
        assert_eq!(infer_type("\"hello\""), "String");
        assert_eq!(infer_type("'c'"), "String");
        assert_eq!(infer_type("true"), "Boolean");
        assert_eq!(infer_type("false"), "Boolean");
        assert_eq!(infer_type("MAX"), "Unknown");
    }

    #[test]
    fn validate_name_accepts_upper_snake_case() {
        assert!(validate_name("MAX_RETRIES").is_ok());
        assert!(validate_name("TIMEOUT_MS2").is_ok());
    }

    #[test]
    fn validate_name_rejects_bad_names() {
        assert!(validate_name("").is_err());
        assert!(validate_name("maxRetries").is_err());
        assert!(validate_name("MAX RETRIES").is_err());
        assert!(validate_name("_MAX").is_err());
        assert!(validate_name("MAX_").is_err());
        assert!(validate_name("MAX__RETRIES").is_err());
        assert!(validate_name("2MAX").is_err());
    }

    #[test]
    fn declaration_uses_kotlin_syntax() {
        assert_eq!(
            declaration("MAX_RETRIES", "3", "kotlin"),
            "private const val MAX_RETRIES = 3"
        );
        assert_eq!(
            declaration("GREETING", "\"hi\"", "Kotlin"),
            "private const val GREETING = \"hi\""
        );
    }

    #[test]
    fn declaration_uses_java_syntax_with_inferred_type() {
        assert_eq!(
            declaration("MAX_RETRIES", "3", "java"),
            "private static final int MAX_RETRIES = 3;"
        );
        assert_eq!(
            declaration("TIMEOUT", "3.5", "Java"),
            "private static final double TIMEOUT = 3.5;"
        );
        assert_eq!(
            declaration("GREETING", "\"hi\"", "java"),
            "private static final String GREETING = \"hi\";"
        );
        assert_eq!(
            declaration("ENABLED", "true", "java"),
            "private static final boolean ENABLED = true;"
        );
    }

    #[test]
    fn replace_rewrites_only_included_occurrences() {
        let text = "a 3 b 3 c 3";
        let mut occurrences = find(text, "3");
        occurrences[1].included = false;
        assert_eq!(replace(text, &occurrences, "THREE"), "a THREE b 3 c THREE");
    }

    #[test]
    fn replace_rewrites_all_when_every_occurrence_is_included() {
        let text = "a 3 b 3 c 3";
        assert_eq!(
            replace(text, &find(text, "3"), "THREE"),
            "a THREE b THREE c THREE"
        );
    }

    #[test]
    fn replace_handles_unsorted_and_stale_occurrences() {
        let text = "x 7 y 7";
        let occurrences = vec![
            Occurrence {
                start: 6,
                end: 7,
                included: true,
            },
            Occurrence {
                start: 2,
                end: 3,
                included: true,
            },
            Occurrence {
                start: 99,
                end: 100,
                included: true,
            },
        ];
        assert_eq!(replace(text, &occurrences, "SEVEN"), "x SEVEN y SEVEN");
    }

    #[test]
    fn summary_counts_total_and_selected() {
        let mut occurrences = find("MAX MAX MAX", "MAX");
        occurrences[1].included = false;
        assert_eq!(
            summary(&occurrences, "MAX_RETRIES"),
            "3 occurrence(s), 2 selected for MAX_RETRIES"
        );
    }

    #[test]
    fn empty_inputs_are_handled() {
        assert!(find("", "x").is_empty());
        assert!(find("x", "").is_empty());
        assert_eq!(replace("abc", &[], "N"), "abc");
        assert_eq!(summary(&[], "N"), "0 occurrence(s), 0 selected for N");
        assert_eq!(infer_type(""), "Unknown");
    }
}
