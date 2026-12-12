//! API compatibility inspection for Android modules.
//!
//! A call into a platform API newer than the module's `minSdk` crashes on old
//! devices unless the call is guarded by a `Build.VERSION.SDK_INT` check. The
//! scanner here is deliberately textual: it understands enough Java/Kotlin
//! comments and strings to avoid obvious false positives, while semantic
//! resolution stays the editor's job.

/// One API name and the first platform level that provides it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Api {
    /// Name as written in the table, e.g. `RecyclerView`.
    pub name: String,
    /// First Android API level that provides the API.
    pub since: u32,
}

/// Parse an API table.
///
/// Accepted lines are `Name = 21` and `qualified.Name:30`. Blank, malformed
/// and commented lines are ignored. Duplicate names keep their first entry,
/// and the result is sorted by name so callers get stable diagnostics.
pub fn parse_table(text: &str) -> Vec<Api> {
    let mut table: Vec<Api> = Vec::new();

    for raw in text.lines() {
        let line = table_line(raw).trim();
        if line.is_empty() {
            continue;
        }

        let Some((at, separator_len)) = table_separator(line) else {
            continue;
        };
        let name = line[..at].trim();
        let rest = line[at + separator_len..].trim_start();
        let Some(since) = leading_u32(rest) else {
            continue;
        };
        if name.is_empty() || table.iter().any(|api| api.name == name) {
            continue;
        }

        table.push(Api {
            name: name.to_string(),
            since,
        });
    }

    table.sort_by(|a, b| a.name.cmp(&b.name));
    table
}

/// Find `Name(` and `Name.` occurrences with their 1-based line numbers.
///
/// Both constructor calls and static-member access count. A name introduced by
/// `class` or `fun` is a declaration, not a call, and is skipped. Comments and
/// string/char literals are ignored before scanning.
pub fn calls(text: &str) -> Vec<(usize, String)> {
    let code = code_only(text);
    let chars: Vec<char> = code.chars().collect();
    let mut found = Vec::new();
    let mut index = 0;
    let mut line = 1;
    let mut skip_declaration = false;
    let mut previous: Option<char> = None;

    while index < chars.len() {
        let character = chars[index];

        if character == '\n' {
            line += 1;
            index += 1;
            continue;
        }
        if character.is_whitespace() {
            index += 1;
            continue;
        }

        if is_identifier_start(character) {
            let start = index;
            index += 1;
            while index < chars.len() && is_identifier_continue(chars[index]) {
                index += 1;
            }
            let name: String = chars[start..index].iter().collect();

            // Whitespace is allowed between the name and the delimiter, but a
            // newline is not: a call on the next line should not be attributed
            // to this name.
            let mut look = index;
            while look < chars.len() && matches!(chars[look], ' ' | '\t' | '\r') {
                look += 1;
            }
            let delimiter = chars.get(look).copied();
            let followed = matches!(delimiter, Some('(') | Some('.'));
            let followed_dot = delimiter == Some('.');

            let declaration_name = skip_declaration;
            if (name == "class" || name == "fun")
                && !matches!(previous, Some('.') | Some(':'))
            {
                // The next identifier is the declared name.
                skip_declaration = true;
            } else if declaration_name {
                // `fun Foo.bar()` has two declaration names; keep skipping
                // through the dotted receiver until the actual name.
                if !followed_dot {
                    skip_declaration = false;
                }
            } else if followed && !is_reserved(&name) {
                found.push((line, name.clone()));
            }

            previous = name.chars().last().or(previous);
            continue;
        }

        previous = Some(character);
        index += 1;
    }

    found
}

/// Read the module's minimum SDK from common Gradle forms.
///
/// Accepts `minSdk 24`, `minSdkVersion 24` and `minSdk = 24` (plus the
/// `minSdkVersion = 24` variant). Comments and strings are ignored.
pub fn min_sdk(text: &str) -> Option<u32> {
    let code = code_only(text);

    for line in code.lines() {
        let mut from = 0;
        while let Some(offset) = line[from..].find("minSdk") {
            let at = from + offset;

            if !boundary_before(line, at) {
                from = at + "minSdk".len();
                continue;
            }

            // Prefer the longer spelling when both start at the same place.
            let keyword = if line[at..].starts_with("minSdkVersion") {
                "minSdkVersion"
            } else {
                "minSdk"
            };
            let after = &line[at + keyword.len()..];
            if after.chars().next().map_or(false, is_identifier_continue) {
                from = at + keyword.len();
                continue;
            }

            let value = after.trim_start();
            let value = value
                .strip_prefix('=')
                .map_or(value, |rest| rest.trim_start());
            if let Some(level) = leading_u32(value) {
                return Some(level);
            }

            from = at + keyword.len();
        }
    }

    None
}

/// Calls that need a newer platform than `min_sdk` and have no SDK guard.
///
/// The returned strings are ready for a Problems view, e.g.
/// `line 7: RecyclerView requires API 21 (min SDK 19)`.
pub fn violations(text: &str, table: &[Api], min_sdk: u32) -> Vec<String> {
    let lines: Vec<&str> = text.lines().collect();
    let mut found = Vec::new();

    for (line, name) in calls(text) {
        let Some(api) = api_for_call(&name, table) else {
            continue;
        };
        if api.since <= min_sdk || guard_ok(&lines, line, api.since) {
            continue;
        }

        found.push(format!(
            "line {line}: {name} requires API {} (min SDK {min_sdk})",
            api.since
        ));
    }

    found
}

/// Whether `line` is guarded by an SDK check within the five lines above it.
///
/// `line` is 1-based. The check must be `Build.VERSION.SDK_INT >= n` with
/// `n >= since`; a weaker check does not suppress the diagnostic.
pub fn guard_ok(lines: &[&str], line: usize, since: u32) -> bool {
    if line == 0 || line > lines.len() {
        return false;
    }

    // `line` is 1-based, so the line itself is at index line - 1. Only the
    // five preceding lines count; a guard on the call line is not "above".
    let end = line - 1;
    let start = end.saturating_sub(5);
    let window = lines[start..end].join("\n");
    let masked = code_only(&window);

    masked.split('\n').any(|text| guard_in_line(text, since))
}

/// Prefix a violation with an arrow for inline display.
pub fn describe(violation: &str) -> String {
    format!("→ {violation}")
}

/// Cut a table line at the first comment marker.
fn table_line(line: &str) -> &str {
    let hash = line.find('#').unwrap_or(line.len());
    let slash = line.find("//").unwrap_or(line.len());
    &line[..hash.min(slash)]
}

/// Byte offset and length of the first `=` or `:` separator.
fn table_separator(line: &str) -> Option<(usize, usize)> {
    match (line.find('='), line.find(':')) {
        (Some(equals), Some(colon)) if equals < colon => Some((equals, 1)),
        (Some(equals), None) => Some((equals, 1)),
        (_, Some(colon)) => Some((colon, 1)),
        (None, None) => None,
    }
}

/// Parse a leading decimal `u32`, rejecting a number glued to an identifier
/// (`21abc` is not API 21).
fn leading_u32(text: &str) -> Option<u32> {
    let text = text.trim_start();
    let digits: String = text
        .chars()
        .take_while(|character| character.is_ascii_digit())
        .collect();
    if digits.is_empty() {
        return None;
    }

    let rest = &text[digits.len()..];
    if rest.chars().next().map_or(false, is_identifier_continue) {
        return None;
    }

    digits.parse().ok()
}

/// Resolve a call name against the table.
///
/// Exact names win. A simple call such as `Switch` also matches a qualified
/// table entry such as `android.widget.Switch`, which is how Android API
/// tables usually spell platform classes.
fn api_for_call<'a>(name: &str, table: &'a [Api]) -> Option<&'a Api> {
    if let Some(api) = table.iter().find(|api| api.name == name) {
        return Some(api);
    }

    table
        .iter()
        .filter(|api| {
            api.name.len() > name.len()
                && api.name.ends_with(name)
                && api.name.as_bytes()[api.name.len() - name.len() - 1] == b'.'
        })
        .max_by_key(|api| api.name.len())
}

/// Whether a line contains a strong enough `Build.VERSION.SDK_INT` check.
fn guard_in_line(line: &str, since: u32) -> bool {
    const NEEDLE: &str = "Build.VERSION.SDK_INT";
    let mut rest = line;

    while let Some(at) = rest.find(NEEDLE) {
        let end = at + NEEDLE.len();
        let before_ok = rest[..at]
            .chars()
            .next_back()
            .map_or(true, |character| !is_identifier_continue(character));
        let after_ok = rest[end..]
            .chars()
            .next()
            .map_or(true, |character| !is_identifier_continue(character));

        if before_ok && after_ok {
            let after = rest[end..].trim_start();
            if let Some(after) = after.strip_prefix(">=") {
                if let Some(level) = leading_u32(after.trim_start()) {
                    if level >= since {
                        return true;
                    }
                }
            }
        }

        rest = &rest[end..];
    }

    false
}

/// True when the keyword at `at` is not part of a longer identifier.
fn boundary_before(text: &str, at: usize) -> bool {
    text[..at]
        .chars()
        .next_back()
        .map_or(true, |character| !is_identifier_continue(character))
}

/// Replace comments and string/char literals with spaces, keeping newlines.
///
/// The result has the same line structure as the input, so line numbers stay
/// valid. Nested block comments are handled because Kotlin allows them.
fn code_only(text: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::with_capacity(text.len());
    let mut index = 0;
    let mut block_depth = 0usize;

    while index < chars.len() {
        let character = chars[index];

        if block_depth > 0 {
            if character == '/' && chars.get(index + 1) == Some(&'*') {
                block_depth += 1;
                out.push_str("  ");
                index += 2;
            } else if character == '*' && chars.get(index + 1) == Some(&'/') {
                block_depth -= 1;
                out.push_str("  ");
                index += 2;
            } else {
                out.push(if character == '\n' { '\n' } else { ' ' });
                index += 1;
            }
            continue;
        }

        if character == '/' && chars.get(index + 1) == Some(&'/') {
            while index < chars.len() && chars[index] != '\n' {
                out.push(' ');
                index += 1;
            }
            continue;
        }

        if character == '/' && chars.get(index + 1) == Some(&'*') {
            block_depth = 1;
            out.push_str("  ");
            index += 2;
            continue;
        }

        if character == '"' {
            if chars.get(index + 1) == Some(&'"') && chars.get(index + 2) == Some(&'"') {
                // Kotlin raw string / Java text block.
                out.push_str("   ");
                index += 3;
                while index < chars.len() {
                    if chars[index] == '"'
                        && chars.get(index + 1) == Some(&'"')
                        && chars.get(index + 2) == Some(&'"')
                    {
                        out.push_str("   ");
                        index += 3;
                        break;
                    }
                    out.push(if chars[index] == '\n' { '\n' } else { ' ' });
                    index += 1;
                }
            } else {
                out.push(' ');
                index += 1;
                let mut escaped = false;
                while index < chars.len() {
                    let current = chars[index];
                    if current == '\n' {
                        // An ordinary string cannot span lines. Stop at the
                        // newline so a half-typed literal does not hide code.
                        out.push('\n');
                        index += 1;
                        break;
                    }
                    if escaped {
                        escaped = false;
                        out.push(' ');
                        index += 1;
                    } else if current == '\\' {
                        escaped = true;
                        out.push(' ');
                        index += 1;
                    } else if current == '"' {
                        out.push(' ');
                        index += 1;
                        break;
                    } else {
                        out.push(' ');
                        index += 1;
                    }
                }
            }
            continue;
        }

        if character == '\'' {
            out.push(' ');
            index += 1;
            let mut escaped = false;
            while index < chars.len() {
                let current = chars[index];
                if current == '\n' {
                    out.push('\n');
                    index += 1;
                    break;
                }
                if escaped {
                    escaped = false;
                    out.push(' ');
                    index += 1;
                } else if current == '\\' {
                    escaped = true;
                    out.push(' ');
                    index += 1;
                } else if current == '\'' {
                    out.push(' ');
                    index += 1;
                    break;
                } else {
                    out.push(' ');
                    index += 1;
                }
            }
            continue;
        }

        out.push(character);
        index += 1;
    }

    out
}

/// Language keywords that look like calls (`if (`, `when (`) but are not names.
fn is_reserved(name: &str) -> bool {
    matches!(
        name,
        "if" | "else"
            | "for"
            | "while"
            | "when"
            | "switch"
            | "catch"
            | "try"
            | "finally"
            | "do"
            | "return"
            | "throw"
            | "new"
            | "synchronized"
            | "super"
            | "this"
            | "typeof"
            | "instanceof"
            | "package"
            | "import"
            | "interface"
            | "object"
            | "enum"
            | "var"
            | "val"
    )
}

fn is_identifier_start(character: char) -> bool {
    character == '_' || character == '$' || character.is_alphabetic()
}

fn is_identifier_continue(character: char) -> bool {
    is_identifier_start(character) || character.is_numeric()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn api(name: &str, since: u32) -> Api {
        Api {
            name: name.to_string(),
            since,
        }
    }

    #[test]
    fn parses_table_lines() {
        let table = parse_table("RecyclerView = 21\nandroid.widget.Switch:30\n");

        assert_eq!(
            table,
            vec![api("RecyclerView", 21), api("android.widget.Switch", 30)]
        );
    }

    #[test]
    fn table_dedupes_first_entry_and_sorts() {
        let table = parse_table("Zeta = 30\nAlpha = 21\nZeta = 19\n");

        assert_eq!(table, vec![api("Alpha", 21), api("Zeta", 30)]);
    }

    #[test]
    fn calls_report_line_numbers() {
        let source = "class Demo {\n    fun build() {\n        RecyclerView(this)\n        Switch.isChecked = true\n    }\n}";

        assert_eq!(
            calls(source),
            vec![
                (3, "RecyclerView".to_string()),
                (4, "Switch".to_string()),
            ]
        );
    }

    #[test]
    fn calls_skip_declarations() {
        let source = "class RecyclerView(ctx)\nfun Switch()\nval adapter = Adapter()";

        assert_eq!(calls(source), vec![(3, "Adapter".to_string())]);
    }

    #[test]
    fn calls_skip_comments_and_strings() {
        let source = "// RecyclerView(\n/* Switch.\n   Adapter( */\nval text = \"RecyclerView(\"\nval ch = 'S'\nActual()";

        assert_eq!(calls(source), vec![(6, "Actual".to_string())]);
    }

    #[test]
    fn min_sdk_accepts_common_forms() {
        assert_eq!(min_sdk("minSdk 24"), Some(24));
        assert_eq!(min_sdk("minSdkVersion 21"), Some(21));
        assert_eq!(min_sdk("minSdk = 19"), Some(19));
        assert_eq!(min_sdk("android { minSdkVersion = 23 }"), Some(23));
    }

    #[test]
    fn reports_an_unguarded_violation() {
        let text = "a\nb\nc\nd\ne\nf\nRecyclerView(this)";
        let table = parse_table("RecyclerView = 21");

        assert_eq!(
            violations(text, &table, 19),
            vec!["line 7: RecyclerView requires API 21 (min SDK 19)".to_string()]
        );
    }

    #[test]
    fn guard_suppresses_violation() {
        let text = "if (Build.VERSION.SDK_INT >= 21) {\n    RecyclerView(this)\n}";
        let table = parse_table("RecyclerView = 21");

        assert!(violations(text, &table, 19).is_empty());
    }

    #[test]
    fn weak_guard_does_not_suppress_violation() {
        let text = "if (Build.VERSION.SDK_INT >= 19) {\n    RecyclerView(this)\n}";
        let table = parse_table("RecyclerView = 21");

        assert_eq!(violations(text, &table, 19).len(), 1);
    }

    #[test]
    fn api_at_or_below_min_sdk_is_fine() {
        let text = "RecyclerView(this)";
        let table = parse_table("RecyclerView = 21");

        assert!(violations(text, &table, 21).is_empty());
        assert!(violations(text, &table, 23).is_empty());
    }

    #[test]
    fn guard_ok_checks_only_five_lines_above() {
        let lines = [
            "if (Build.VERSION.SDK_INT >= 21) {",
            "",
            "",
            "",
            "",
            "RecyclerView(this)",
        ];

        assert!(guard_ok(&lines, 6, 21));
        assert!(!guard_ok(&lines, 6, 22));

        let six_above = [
            "if (Build.VERSION.SDK_INT >= 21) {",
            "",
            "",
            "",
            "",
            "",
            "RecyclerView(this)",
        ];
        assert!(!guard_ok(&six_above, 7, 21));
    }

    #[test]
    fn guard_ignores_commented_out_check() {
        let lines = ["// Build.VERSION.SDK_INT >= 21", "RecyclerView(this)"];

        assert!(!guard_ok(&lines, 2, 21));
    }

    #[test]
    fn describe_prefixes_an_arrow() {
        assert_eq!(
            describe("line 7: RecyclerView requires API 21 (min SDK 19)"),
            "→ line 7: RecyclerView requires API 21 (min SDK 19)"
        );
    }

    #[test]
    fn empty_inputs_are_harmless() {
        assert!(parse_table("").is_empty());
        assert!(calls("").is_empty());
        assert_eq!(min_sdk(""), None);
        assert!(violations("", &[], 21).is_empty());
        assert!(!guard_ok(&[], 1, 21));
        assert_eq!(describe(""), "→ ");
    }
}
