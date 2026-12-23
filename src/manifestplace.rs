//! Manifest placeholder editing for Gradle build files.
//!
//! A build script can set `manifestPlaceholders` globally or per product
//! flavor, and the merged manifest then contains `${key}` tokens that the
//! merger expands. This module reads both Gradle assignment forms, tracks the
//! enclosing `productFlavors` block so an entry can be attributed to one
//! flavor, expands a manifest, and reports tokens that no placeholder covers.
//!
//! The Gradle side is parsed as a small token stream rather than line by line:
//! maps and blocks may span lines or share one.

/// One manifest placeholder: `key` -> `value`, optionally scoped to a flavor.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Placeholder {
    pub key: String,
    pub value: String,
    /// Flavor block the entry was declared in, `None` when it is global.
    pub flavor: Option<String>,
}

/// Tokens that matter for the `manifestPlaceholders` subset of Gradle.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Token {
    Ident(String),
    /// Quoted text, with the quotes removed.
    Text(String),
    Colon,
    Equals,
    Comma,
    OpenBracket,
    CloseBracket,
    OpenBrace,
    CloseBrace,
    Other,
}

/// Parse every manifest placeholder assignment in `text`.
///
/// Both `manifestPlaceholders = [key: "value"]` and
/// `manifestPlaceholders["key"] = "value"` are recognized. Duplicate
/// `(key, flavor)` pairs keep the first value and the result is sorted by key,
/// then flavor.
pub fn parse(text: &str) -> Vec<Placeholder> {
    let tokens = tokenize(text);
    let mut placeholders = Vec::new();
    // Enclosing block names, innermost last: flavor attribution comes from it.
    let mut blocks: Vec<String> = Vec::new();
    let mut pending_block: Option<String> = None;
    let mut index = 0;

    while index < tokens.len() {
        match &tokens[index] {
            Token::OpenBrace => {
                // A block belongs to the identifier just before its `{`.
                blocks.push(pending_block.take().unwrap_or_default());
                index += 1;
            }
            Token::CloseBrace => {
                blocks.pop();
                pending_block = None;
                index += 1;
            }
            Token::Ident(name) if name == "manifestPlaceholders" => {
                let flavor = enclosing_flavor(&blocks);
                index += 1;
                match tokens.get(index) {
                    Some(Token::Equals) => {
                        index += 1;
                        if matches!(tokens.get(index), Some(Token::OpenBracket)) {
                            index = parse_map(&tokens, index + 1, flavor, &mut placeholders);
                        }
                    }
                    Some(Token::OpenBracket) => {
                        index = parse_bracket(&tokens, index + 1, flavor, &mut placeholders);
                    }
                    _ => {}
                }
            }
            Token::Ident(name) => {
                pending_block = Some(name.clone());
                index += 1;
            }
            _ => index += 1,
        }
    }

    // Stable sort keeps the first declaration of a duplicate pair ahead of the
    // later ones, so dedupe keeps the value the build would have used first.
    placeholders.sort_by(|a, b| a.key.cmp(&b.key).then_with(|| a.flavor.cmp(&b.flavor)));
    placeholders.dedup_by(|a, b| a.key == b.key && a.flavor == b.flavor);
    placeholders
}

/// Expand `${key}` tokens in a merged manifest.
///
/// The first placeholder with a matching key wins, so pass the slice in the
/// desired precedence order (see [`for_flavor`]). Unknown tokens are kept
/// verbatim for [`unresolved`] to report.
pub fn expand(manifest: &str, placeholders: &[Placeholder]) -> String {
    let mut out = String::with_capacity(manifest.len());
    let mut rest = manifest;
    while let Some(start) = rest.find("${") {
        out.push_str(&rest[..start]);
        let after = &rest[start + 2..];
        match after.find('}') {
            Some(end) => {
                let key = after[..end].trim();
                match placeholders
                    .iter()
                    .find(|placeholder| placeholder.key == key)
                {
                    Some(placeholder) => out.push_str(&placeholder.value),
                    None => {
                        // Keep the original token so nothing silently disappears.
                        out.push_str("${");
                        out.push_str(key);
                        out.push('}');
                    }
                }
                rest = &after[end + 1..];
            }
            None => {
                // Unterminated token: the rest cannot contain another one.
                out.push_str(&rest[start..]);
                rest = "";
            }
        }
    }
    out.push_str(rest);
    out
}

/// Placeholders that apply to `flavor`: the flavor-specific entries first,
/// then the global ones, each group in slice order.
pub fn for_flavor<'a>(placeholders: &'a [Placeholder], flavor: &str) -> Vec<&'a Placeholder> {
    let mut selected: Vec<&Placeholder> = placeholders
        .iter()
        .filter(|placeholder| placeholder.flavor.as_deref() == Some(flavor))
        .collect();
    selected.extend(
        placeholders
            .iter()
            .filter(|placeholder| placeholder.flavor.is_none()),
    );
    selected
}

/// Keys used by `${...}` tokens that no placeholder defines, sorted and unique.
pub fn unresolved(manifest: &str, placeholders: &[Placeholder]) -> Vec<String> {
    let mut missing: Vec<String> = manifest_keys(manifest)
        .into_iter()
        .filter(|key| {
            !placeholders
                .iter()
                .any(|placeholder| &placeholder.key == key)
        })
        .collect();
    missing.sort();
    missing.dedup();
    missing
}

/// One-line description of a placeholder set.
pub fn summary(placeholders: &[Placeholder]) -> String {
    let flavored = placeholders
        .iter()
        .filter(|placeholder| placeholder.flavor.is_some())
        .count();
    format!(
        "{} placeholder(s), {} flavor-specific",
        placeholders.len(),
        flavored
    )
}

/// Change the value of an existing manifest placeholder.
///
/// `flavor` selects the scope: `Some("free")` edits only the declaration
/// inside `productFlavors { free { ... } }`, `None` only a global one. Both
/// assignment forms are handled and the original quote style is kept.
/// Returns `None` when that key is not declared in that scope.
pub fn set(text: &str, key: &str, value: &str, flavor: Option<&str>) -> Option<String> {
    let chars: Vec<char> = text.chars().collect();
    let tokens = tokenize_spans(&chars);
    let mut blocks: Vec<String> = Vec::new();
    let mut pending_block: Option<String> = None;
    let mut index = 0;

    while index < tokens.len() {
        match &tokens[index].token {
            Token::OpenBrace => {
                blocks.push(pending_block.take().unwrap_or_default());
                index += 1;
            }
            Token::CloseBrace => {
                blocks.pop();
                pending_block = None;
                index += 1;
            }
            Token::Ident(name) if name == "manifestPlaceholders" => {
                let in_scope = enclosing_flavor(&blocks).as_deref() == flavor;
                index += 1;
                if in_scope {
                    if matches!(
                        tokens.get(index).map(|span| &span.token),
                        Some(Token::Equals)
                    ) {
                        index += 1;
                        if matches!(
                            tokens.get(index).map(|span| &span.token),
                            Some(Token::OpenBracket)
                        ) {
                            if let Some((start, end)) = map_value(&tokens, index + 1, key) {
                                return Some(splice(
                                    &chars,
                                    start,
                                    end,
                                    &quoted_value(value, chars[start]),
                                ));
                            }
                        }
                    } else if matches!(
                        tokens.get(index).map(|span| &span.token),
                        Some(Token::OpenBracket)
                    ) {
                        if let Some((start, end)) = bracket_key_value(&tokens, index + 1, key) {
                            return Some(splice(
                                &chars,
                                start,
                                end,
                                &quoted_value(value, chars[start]),
                            ));
                        }
                    }
                }
            }
            Token::Ident(name) => {
                pending_block = Some(name.clone());
                index += 1;
            }
            _ => index += 1,
        }
    }
    None
}

/// Expand a manifest for one flavor: flavor entries first, then globals.
pub fn expand_for_flavor(manifest: &str, placeholders: &[Placeholder], flavor: &str) -> String {
    let selected: Vec<Placeholder> = for_flavor(placeholders, flavor)
        .into_iter()
        .cloned()
        .collect();
    expand(manifest, &selected)
}

/// Expanded manifest plus the tokens still unresolved for a flavor.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FlavorReport {
    pub expanded: String,
    pub unresolved: Vec<String>,
}

/// Expand for `flavor` and list the tokens that remain.
pub fn flavor_report(manifest: &str, placeholders: &[Placeholder], flavor: &str) -> FlavorReport {
    let selected: Vec<Placeholder> = for_flavor(placeholders, flavor)
        .into_iter()
        .cloned()
        .collect();
    FlavorReport {
        expanded: expand(manifest, &selected),
        unresolved: unresolved(manifest, &selected),
    }
}

/// Flavor name for the current block stack, if inside `productFlavors`.
fn enclosing_flavor(blocks: &[String]) -> Option<String> {
    let position = blocks.iter().position(|block| block == "productFlavors")?;
    // The block directly inside productFlavors is the flavor name.
    blocks
        .get(position + 1)
        .filter(|name| !name.is_empty())
        .cloned()
}

/// Parse the entries of `[key: "value", ...]` starting after `[`.
/// Returns the index just past the closing `]`.
fn parse_map(
    tokens: &[Token],
    mut index: usize,
    flavor: Option<String>,
    placeholders: &mut Vec<Placeholder>,
) -> usize {
    while index < tokens.len() && !matches!(tokens.get(index), Some(Token::CloseBracket)) {
        let start = index;
        if let Some(key) = tokens.get(index).and_then(token_key) {
            index += 1;
            if matches!(tokens.get(index), Some(Token::Colon)) {
                index += 1;
                if let Some(value) = tokens.get(index).and_then(token_value) {
                    placeholders.push(Placeholder {
                        key,
                        value,
                        flavor: flavor.clone(),
                    });
                    index += 1;
                }
            }
        }
        if matches!(tokens.get(index), Some(Token::Comma)) {
            index += 1;
        }
        // Malformed input must not stall the scan.
        if index == start {
            index += 1;
        }
    }
    if matches!(tokens.get(index), Some(Token::CloseBracket)) {
        index += 1;
    }
    index
}

/// Parse `["key"] = "value"` starting after `[`. Returns the index past the value.
fn parse_bracket(
    tokens: &[Token],
    mut index: usize,
    flavor: Option<String>,
    placeholders: &mut Vec<Placeholder>,
) -> usize {
    if let Some(key) = tokens.get(index).and_then(token_key) {
        index += 1;
        if matches!(tokens.get(index), Some(Token::CloseBracket)) {
            index += 1;
        }
        if matches!(tokens.get(index), Some(Token::Equals)) {
            index += 1;
        }
        if let Some(value) = tokens.get(index).and_then(token_value) {
            placeholders.push(Placeholder { key, value, flavor });
            index += 1;
        }
    }
    index
}

/// Map entry keys may be bare identifiers or quoted.
fn token_key(token: &Token) -> Option<String> {
    match token {
        Token::Ident(name) | Token::Text(name) => Some(name.clone()),
        _ => None,
    }
}

/// Values are normally quoted, but Gradle also accepts a bare reference.
fn token_value(token: &Token) -> Option<String> {
    match token {
        Token::Text(value) | Token::Ident(value) => Some(value.clone()),
        _ => None,
    }
}

/// Every non-empty key inside `${...}` in document order, duplicates kept.
fn manifest_keys(manifest: &str) -> Vec<String> {
    let mut keys = Vec::new();
    let mut rest = manifest;
    while let Some(start) = rest.find("${") {
        let after = &rest[start + 2..];
        match after.find('}') {
            Some(end) => {
                let key = after[..end].trim();
                if !key.is_empty() {
                    keys.push(key.to_string());
                }
                rest = &after[end + 1..];
            }
            None => break,
        }
    }
    keys
}

/// One token with its character range in the source text.
struct Spanned {
    token: Token,
    /// Inclusive start index.
    start: usize,
    /// Exclusive end index.
    end: usize,
}

/// Split Gradle text into the tokens the placeholder parser cares about.
/// Comments are dropped and quoted text is read whole so braces and commas
/// inside a value never affect block tracking.
fn tokenize(text: &str) -> Vec<Token> {
    let chars: Vec<char> = text.chars().collect();
    tokenize_spans(&chars)
        .into_iter()
        .map(|spanned| spanned.token)
        .collect()
}

/// Same scan as [`tokenize`], keeping each token's character range so an
/// existing value can be spliced without re-parsing.
fn tokenize_spans(chars: &[char]) -> Vec<Spanned> {
    let mut tokens = Vec::new();
    let mut index = 0;

    while index < chars.len() {
        let start = index;
        let ch = chars[index];
        let token = match ch {
            _ if ch.is_whitespace() => {
                index += 1;
                continue;
            }
            '/' if chars.get(index + 1) == Some(&'/') => {
                while index < chars.len() && chars[index] != '\n' {
                    index += 1;
                }
                continue;
            }
            '/' if chars.get(index + 1) == Some(&'*') => {
                index += 2;
                while index < chars.len() {
                    if chars[index] == '*' && chars.get(index + 1) == Some(&'/') {
                        index += 2;
                        break;
                    }
                    index += 1;
                }
                continue;
            }
            '"' | '\'' => {
                let quote = ch;
                index += 1;
                let mut value = String::new();
                while index < chars.len() {
                    match chars[index] {
                        '\\' if index + 1 < chars.len() => {
                            let escaped = chars[index + 1];
                            match escaped {
                                '"' | '\'' | '\\' => value.push(escaped),
                                'n' => value.push('\n'),
                                't' => value.push('\t'),
                                other => {
                                    // Unknown escapes stay literal, as Gradle does.
                                    value.push('\\');
                                    value.push(other);
                                }
                            }
                            index += 2;
                        }
                        current if current == quote => {
                            index += 1;
                            break;
                        }
                        current => {
                            value.push(current);
                            index += 1;
                        }
                    }
                }
                Token::Text(value)
            }
            ':' => {
                index += 1;
                Token::Colon
            }
            '=' => {
                index += 1;
                Token::Equals
            }
            ',' => {
                index += 1;
                Token::Comma
            }
            '[' => {
                index += 1;
                Token::OpenBracket
            }
            ']' => {
                index += 1;
                Token::CloseBracket
            }
            '{' => {
                index += 1;
                Token::OpenBrace
            }
            '}' => {
                index += 1;
                Token::CloseBrace
            }
            _ if is_ident_start(ch) => {
                while index < chars.len() && is_ident_char(chars[index]) {
                    index += 1;
                }
                Token::Ident(chars[start..index].iter().collect())
            }
            _ => {
                index += 1;
                Token::Other
            }
        };
        tokens.push(Spanned {
            token,
            start,
            end: index,
        });
    }
    tokens
}

/// Value range of `key` inside a `[key: value, ...]` map starting after `[`.
fn map_value(tokens: &[Spanned], index: usize, key: &str) -> Option<(usize, usize)> {
    let mut cursor = index;
    let mut depth = 1usize;
    while cursor < tokens.len() {
        match &tokens[cursor].token {
            Token::OpenBracket => {
                depth += 1;
                cursor += 1;
            }
            Token::CloseBracket => {
                depth -= 1;
                if depth == 0 {
                    return None;
                }
                cursor += 1;
            }
            _ if depth == 1 => {
                let matches_key = token_key(&tokens[cursor].token).as_deref() == Some(key)
                    && matches!(
                        tokens.get(cursor + 1).map(|span| &span.token),
                        Some(Token::Colon)
                    );
                if matches_key {
                    let value = tokens.get(cursor + 2)?;
                    match value.token {
                        Token::Text(_) | Token::Ident(_) => return Some((value.start, value.end)),
                        _ => {}
                    }
                }
                cursor += 1;
            }
            _ => cursor += 1,
        }
    }
    None
}

/// Value range for `["key"] = value` starting after `[`.
fn bracket_key_value(tokens: &[Spanned], index: usize, key: &str) -> Option<(usize, usize)> {
    if token_key(&tokens.get(index)?.token).as_deref() != Some(key) {
        return None;
    }
    let mut cursor = index + 1;
    if matches!(
        tokens.get(cursor).map(|span| &span.token),
        Some(Token::CloseBracket)
    ) {
        cursor += 1;
    } else {
        return None;
    }
    if !matches!(
        tokens.get(cursor).map(|span| &span.token),
        Some(Token::Equals)
    ) {
        return None;
    }
    let value = tokens.get(cursor + 1)?;
    match value.token {
        Token::Text(_) | Token::Ident(_) => Some((value.start, value.end)),
        _ => None,
    }
}

/// Replace `chars[start..end]` with `replacement`.
fn splice(chars: &[char], start: usize, end: usize, replacement: &str) -> String {
    let mut out: String = chars[..start].iter().collect();
    out.push_str(replacement);
    out.extend(chars[end..].iter());
    out
}

/// Quote `value` like the token it replaces: same quote character, escaped.
fn quoted_value(value: &str, quote: char) -> String {
    let quote = if quote == '\'' { '\'' } else { '"' };
    let escaped = value
        .replace('\\', "\\\\")
        .replace(quote, &format!("\\{quote}"));
    format!("{quote}{escaped}{quote}")
}

fn is_ident_start(ch: char) -> bool {
    ch.is_alphabetic() || ch == '_'
}

fn is_ident_char(ch: char) -> bool {
    ch.is_alphanumeric() || matches!(ch, '_' | '.' | '-')
}

#[cfg(test)]
mod tests {
    use super::*;

    fn placeholder(key: &str, value: &str, flavor: Option<&str>) -> Placeholder {
        Placeholder {
            key: key.to_string(),
            value: value.to_string(),
            flavor: flavor.map(str::to_string),
        }
    }

    #[test]
    fn parse_map_entries() {
        let parsed = parse(r#"manifestPlaceholders = [appName: "My App", host: "example.com"]"#);
        assert_eq!(parsed.len(), 2);
        assert_eq!(parsed[0].key, "appName");
        assert_eq!(parsed[0].value, "My App");
        assert_eq!(parsed[0].flavor, None);
        assert_eq!(parsed[1].key, "host");
        assert_eq!(parsed[1].value, "example.com");
        assert_eq!(parsed[1].flavor, None);
    }

    #[test]
    fn parse_bracket_assignment() {
        let parsed = parse(r#"manifestPlaceholders["x"] = "y""#);
        assert_eq!(parsed.len(), 1);
        assert_eq!(parsed[0].key, "x");
        assert_eq!(parsed[0].value, "y");
        assert_eq!(parsed[0].flavor, None);
    }

    #[test]
    fn flavor_comes_from_enclosing_block() {
        let text = r#"
            android {
                productFlavors {
                    free {
                        manifestPlaceholders = [appName: "Free App"]
                    }
                    paid {
                        manifestPlaceholders["host"] = "paid.example.com"
                    }
                }
            }
        "#;
        let parsed = parse(text);
        assert_eq!(parsed.len(), 2);
        let app = parsed.iter().find(|p| p.key == "appName").unwrap();
        assert_eq!(app.flavor.as_deref(), Some("free"));
        let host = parsed.iter().find(|p| p.key == "host").unwrap();
        assert_eq!(host.flavor.as_deref(), Some("paid"));
    }

    #[test]
    fn parse_dedupes_and_sorts() {
        let text = r#"
            manifestPlaceholders = [b: "1", a: "2", b: "3"]
            productFlavors {
                free {
                    manifestPlaceholders = [a: "free"]
                }
            }
        "#;
        let parsed = parse(text);
        assert_eq!(parsed.len(), 3);
        assert_eq!(parsed[0].key, "a");
        assert_eq!(parsed[0].value, "2");
        assert_eq!(parsed[0].flavor, None);
        assert_eq!(parsed[1].key, "a");
        assert_eq!(parsed[1].value, "free");
        assert_eq!(parsed[1].flavor.as_deref(), Some("free"));
        // The duplicate global `b` keeps its first value.
        assert_eq!(parsed[2].key, "b");
        assert_eq!(parsed[2].value, "1");
        assert_eq!(parsed[2].flavor, None);
    }

    #[test]
    fn expand_replaces_known_tokens() {
        let placeholders = vec![
            placeholder("appName", "My App", None),
            placeholder("host", "example.com", Some("free")),
        ];
        let manifest = r#"<application android:label="${appName}" android:host="${host}" />"#;
        assert_eq!(
            expand(manifest, &placeholders),
            r#"<application android:label="My App" android:host="example.com" />"#
        );
    }

    #[test]
    fn expand_first_match_wins() {
        let placeholders = vec![
            placeholder("host", "first.example.com", Some("free")),
            placeholder("host", "second.example.com", None),
        ];
        assert_eq!(expand("${host}", &placeholders), "first.example.com");
    }

    #[test]
    fn expand_leaves_unknown_tokens() {
        let placeholders = vec![placeholder("known", "v", None)];
        assert_eq!(expand("${known} ${missing}", &placeholders), "v ${missing}");
    }

    #[test]
    fn for_flavor_includes_globals() {
        let placeholders = vec![
            placeholder("global", "1", None),
            placeholder("freeOnly", "2", Some("free")),
            placeholder("paidOnly", "3", Some("paid")),
        ];
        let keys: Vec<&str> = for_flavor(&placeholders, "free")
            .iter()
            .map(|p| p.key.as_str())
            .collect();
        assert_eq!(keys, vec!["freeOnly", "global"]);
    }

    #[test]
    fn unresolved_lists_missing_keys() {
        let placeholders = vec![placeholder("appName", "My App", None)];
        let manifest = "${appName} ${host} ${host} ${other}";
        assert_eq!(unresolved(manifest, &placeholders), vec!["host", "other"]);
    }

    #[test]
    fn summary_counts_flavors() {
        let placeholders = vec![
            placeholder("a", "1", None),
            placeholder("b", "2", Some("free")),
            placeholder("c", "3", Some("free")),
        ];
        assert_eq!(
            summary(&placeholders),
            "3 placeholder(s), 2 flavor-specific"
        );
    }

    #[test]
    fn empty_inputs() {
        assert!(parse("").is_empty());
        assert_eq!(summary(&[]), "0 placeholder(s), 0 flavor-specific");
        assert!(unresolved("", &[]).is_empty());
        assert_eq!(expand("", &[]), "");
        assert!(for_flavor(&[], "free").is_empty());
    }

    #[test]
    fn set_changes_only_the_flavor_value() {
        let text = r#"
            android {
                manifestPlaceholders = [host: "global.example.com"]
                productFlavors {
                    free {
                        manifestPlaceholders = [host: "free.example.com", appName: "Free"]
                    }
                }
            }
        "#;
        let updated = set(text, "host", "changed.example.com", Some("free")).unwrap();
        assert!(updated.contains(r#"host: "changed.example.com""#));
        assert!(updated.contains(r#"host: "global.example.com""#));
        assert!(updated.contains(r#"appName: "Free""#));
        // The global entry is still editable on its own.
        assert!(set(&updated, "host", "x", None)
            .unwrap()
            .contains(r#"host: "x""#));
        // Unknown scope or key leaves the script alone.
        assert_eq!(set(text, "host", "x", Some("paid")), None);
        assert_eq!(set(text, "missing", "x", Some("free")), None);
    }

    #[test]
    fn set_handles_the_bracket_form() {
        let text = r#"manifestPlaceholders["x"] = "y""#;
        assert_eq!(
            set(text, "x", "z", None).unwrap(),
            r#"manifestPlaceholders["x"] = "z""#
        );
        assert_eq!(set(text, "other", "z", None), None);
    }

    #[test]
    fn set_keeps_the_quote_style_and_escapes() {
        assert_eq!(
            set("manifestPlaceholders = [x: 'old']", "x", "new", None).unwrap(),
            "manifestPlaceholders = [x: 'new']"
        );
        // A double quote inside a single-quoted value needs no escape.
        assert_eq!(
            set("manifestPlaceholders = [x: 'old']", "x", "a\"b", None).unwrap(),
            "manifestPlaceholders = [x: 'a\"b']"
        );
        assert_eq!(
            set(r#"manifestPlaceholders = [x: "old"]"#, "x", "a\"b", None).unwrap(),
            r#"manifestPlaceholders = [x: "a\"b"]"#
        );
    }

    #[test]
    fn expand_for_flavor_prefers_the_flavor_value() {
        let placeholders = vec![
            placeholder("host", "global.example.com", None),
            placeholder("host", "free.example.com", Some("free")),
        ];
        assert_eq!(
            expand_for_flavor("${host}", &placeholders, "free"),
            "free.example.com"
        );
        assert_eq!(
            expand_for_flavor("${host}", &placeholders, "paid"),
            "global.example.com"
        );
    }

    #[test]
    fn flavor_report_expands_and_lists_remaining_tokens() {
        let placeholders = vec![placeholder("appName", "My App", None)];
        let report = flavor_report("${appName} ${host}", &placeholders, "free");
        assert_eq!(report.expanded, "My App ${host}");
        assert_eq!(report.unresolved, vec!["host"]);
    }
}
