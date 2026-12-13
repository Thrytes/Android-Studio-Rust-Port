//! Product flavor dimensions and variants (parity catalog RS-512).
//!
//! Android build scripts declare dimensions with `flavorDimensions += "tier"`
//! or `flavorDimensions("tier", "market")`, then attach each product flavor to
//! one dimension with `dimension = "tier"`. A variant is one flavor from every
//! dimension, named the way Gradle names it: the first component keeps its
//! spelling and later components are capitalized (`freeDebug`).
//!
//! Everything here is plain string work so the editor can offer the actions
//! without running Gradle. The module is self-contained and can be compiled on
//! its own with `rustc --test src/flavordimension.rs`.

/// One product flavor and the dimension it belongs to.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Flavor {
    name: String,
    dimension: String,
}

/// Dimensions declared in `text`, deduplicated and sorted.
pub fn dimensions(text: &str) -> Vec<String> {
    let mut names = declared_dimensions(text);
    names.sort();
    names.dedup();
    names
}

/// Add `dimension` to the `flavorDimensions` declaration.
///
/// Returns `None` when the dimension is already declared. A missing declaration
/// is appended as `flavorDimensions += "<dimension>"`; a call-style declaration
/// gains the value inside its parentheses, and an assignment-style declaration
/// gains another `+=` line so the script's existing style is kept.
pub fn add_dimension(text: &str, dimension: &str) -> Option<String> {
    if dimensions(text).iter().any(|existing| existing == dimension) {
        return None;
    }

    let ending = preferred_ending(text);
    let Some(index) = find_code_word(text, "flavorDimensions", 0) else {
        let mut out = text.to_string();
        if !out.is_empty() && !out.ends_with('\n') {
            out.push_str(ending);
        }
        out.push_str(&format!("flavorDimensions += \"{dimension}\""));
        out.push_str(ending);
        return Some(out);
    };

    // Only a parenthesis on the same declaration line belongs to this
    // statement; a later call on another line must not be edited.
    if let Some(open) = find_code_char(text, '(', index + "flavorDimensions".len()) {
        let before_open = &text[index..open];
        if !before_open.contains('\n') && !before_open.contains(';') {
            if let Some(close) = matching_delimiter(text, open, '(', ')') {
                let inner = &text[open + 1..close];
                let trimmed = inner.trim_end();
                let insertion = if trimmed.is_empty() {
                    format!("\"{dimension}\"")
                } else if trimmed.ends_with(',') {
                    format!(" \"{dimension}\"")
                } else {
                    format!(", \"{dimension}\"")
                };
                return Some(format!("{}{}{}", &text[..close], insertion, &text[close..]));
            }
        }
    }

    // Assignment form (`+=` or `=`): keep the existing line and append a
    // second `+=` line with the same indentation.
    let line_start = text[..index].rfind('\n').map_or(0, |offset| offset + 1);
    let line_end = text[index..]
        .find('\n')
        .map_or(text.len(), |offset| index + offset + 1);
    let line = &text[line_start..line_end];
    let indent: String = line
        .chars()
        .take_while(|ch| *ch == ' ' || *ch == '\t')
        .collect();

    let mut out = String::new();
    out.push_str(&text[..line_end]);
    if !line.ends_with('\n') {
        out.push_str(ending);
    }
    out.push_str(&format!("{indent}flavorDimensions += \"{dimension}\""));
    out.push_str(ending);
    out.push_str(&text[line_end..]);
    Some(out)
}

/// Add a product flavor to the `productFlavors` block.
///
/// The entry is rendered as `create("<name>") { dimension = "<dimension>" }`.
/// Returns `None` when a flavor with that name already exists. A missing
/// `productFlavors` block is appended at the end of the file.
pub fn add_flavor(text: &str, name: &str, dimension: &str) -> Option<String> {
    if flavors(text).iter().any(|flavor| flavor.name == name) {
        return None;
    }

    if let Some((keyword, open)) = block_at(text, "productFlavors", 0) {
        let close = matching_delimiter(text, open, '{', '}').unwrap_or(text.len());
        let block_indent = line_indent(text, keyword);
        let entry_indent = format!("{block_indent}    ");
        let entry = format!(
            "{entry_indent}create(\"{name}\") {{\n\
             {entry_indent}    dimension = \"{dimension}\"\n\
             {entry_indent}}}\n"
        );

        // The closing brace normally sits alone on its line. Inserting at the
        // start of that line keeps the brace's own indentation untouched.
        let close_line_start = text[..close].rfind('\n').map_or(0, |offset| offset + 1);
        let close_prefix = &text[close_line_start..close];
        if close_prefix.trim().is_empty() {
            let mut out = String::new();
            out.push_str(&text[..close_line_start]);
            out.push_str(&entry);
            out.push_str(&text[close_line_start..]);
            return Some(out);
        }

        // Inline block (`productFlavors {}`): expand it before the brace.
        let mut out = String::new();
        out.push_str(&text[..close]);
        if !text[..close].ends_with('\n') {
            out.push('\n');
        }
        out.push_str(&entry);
        out.push_str(&block_indent);
        out.push_str(&text[close..]);
        return Some(out);
    }

    let mut out = text.to_string();
    if !out.is_empty() && !out.ends_with('\n') {
        out.push_str(preferred_ending(text));
    }
    out.push_str(&format!(
        "productFlavors {{\n    create(\"{name}\") {{\n        dimension = \"{dimension}\"\n    }}\n}}\n"
    ));
    Some(out)
}

/// Variant names: the cartesian product of the flavors, dimension by
/// dimension.
///
/// The first flavor component keeps its spelling and later components are
/// capitalized, matching Gradle's `freeDebug` convention. An undeclared
/// dimension or an empty flavor list produces no variants.
pub fn variants(text: &str) -> Vec<String> {
    let dimension_names = declared_dimensions(text);
    if dimension_names.is_empty() {
        return Vec::new();
    }

    let flavors = flavors(text);
    let mut groups: Vec<Vec<&Flavor>> = Vec::new();
    for dimension in &dimension_names {
        let group: Vec<&Flavor> = flavors
            .iter()
            .filter(|flavor| &flavor.dimension == dimension)
            .collect();
        if group.is_empty() {
            return Vec::new();
        }
        groups.push(group);
    }

    let mut result = vec![String::new()];
    for group in groups {
        let mut next = Vec::new();
        for prefix in &result {
            for flavor in &group {
                if prefix.is_empty() {
                    next.push(flavor.name.clone());
                } else {
                    next.push(format!("{prefix}{}", capitalize(&flavor.name)));
                }
            }
        }
        result = next;
    }
    result
}

/// One-line count of dimensions, flavors and variants.
pub fn summary(text: &str) -> String {
    format!(
        "{} dimension(s), {} flavor(s), {} variant(s)",
        dimensions(text).len(),
        flavors(text).len(),
        variants(text).len()
    )
}

/// Dimensions in declaration order, with duplicates removed.
fn declared_dimensions(text: &str) -> Vec<String> {
    let mut values = Vec::new();
    let mut from = 0;
    while let Some(index) = find_code_word(text, "flavorDimensions", from) {
        let after = index + "flavorDimensions".len();
        if text[after..].trim_start().starts_with('(') {
            if let Some(open) = find_code_char(text, '(', after) {
                if let Some(close) = matching_delimiter(text, open, '(', ')') {
                    values.extend(quoted_strings(&text[open + 1..close]));
                }
            }
        } else {
            // `+= "tier"`, `= ["tier"]`, or an old-style Groovy list.
            let line_end = text[index..]
                .find('\n')
                .map_or(text.len(), |offset| index + offset);
            let line = strip_line_comment(&text[index..line_end]);
            let expression = line.split(';').next().unwrap_or(line);
            values.extend(quoted_strings(expression));
        }
        from = after;
    }
    unique_in_order(values)
}

/// Product flavors in declaration order, deduplicated by name.
fn flavors(text: &str) -> Vec<Flavor> {
    let mut found = Vec::new();
    let mut from = 0;
    while let Some((_, open)) = block_at(text, "productFlavors", from) {
        let close = matching_delimiter(text, open, '{', '}').unwrap_or(text.len());
        parse_flavor_body(&text[open + 1..close], &mut found);
        from = close + 1;
    }
    unique_flavors(found)
}

/// Parse the entries directly inside one `productFlavors` block.
fn parse_flavor_body(body: &str, out: &mut Vec<Flavor>) {
    let mut index = 0;
    while index < body.len() {
        index = skip_trivia(body, index);
        if index >= body.len() {
            break;
        }
        let Some(ch) = body[index..].chars().next() else {
            break;
        };

        // Kotlin DSL: create("free") { dimension = "tier" }
        let create_end = index + "create".len();
        let create_word = body[index..].starts_with("create")
            && (create_end >= body.len()
                || body[create_end..]
                    .chars()
                    .next()
                    .map_or(true, |next| !is_word_char(next)));
        if create_word {
            let paren = skip_trivia(body, create_end);
            if body[paren..].starts_with('(') {
                let close = matching_delimiter(body, paren, '(', ')').unwrap_or(paren);
                let name = quoted_strings(&body[paren + 1..close])
                    .into_iter()
                    .next();
                let brace = skip_trivia(body, close + 1);
                if body[brace..].starts_with('{') {
                    let end = matching_delimiter(body, brace, '{', '}').unwrap_or(body.len());
                    if let Some(name) = name {
                        let dimension = assignment(&body[brace + 1..end], "dimension")
                            .unwrap_or_default();
                        out.push(Flavor { name, dimension });
                    }
                    index = end + 1;
                    continue;
                }
                index = close + 1;
                continue;
            }
        }

        // Groovy DSL shorthand: free { dimension = "tier" }
        if is_ident_start(ch) {
            let end = identifier_end(body, index);
            let name = &body[index..end];
            let brace = skip_trivia(body, end);
            if body[brace..].starts_with('{') {
                let close = matching_delimiter(body, brace, '{', '}').unwrap_or(body.len());
                let dimension =
                    assignment(&body[brace + 1..close], "dimension").unwrap_or_default();
                out.push(Flavor {
                    name: name.to_string(),
                    dimension,
                });
                index = close + 1;
                continue;
            }
            index = end;
            continue;
        }

        index += ch.len_utf8();
    }
}

/// First `word` followed by `{`, outside strings and comments.
fn block_at(text: &str, word: &str, from: usize) -> Option<(usize, usize)> {
    let mut search = from;
    loop {
        let index = find_code_word(text, word, search)?;
        if let Some(open) = find_code_char(text, '{', index + word.len()) {
            return Some((index, open));
        }
        search = index + word.len();
    }
}

/// Quoted value assigned to `key`, e.g. `dimension = "tier"`.
///
/// Both `dimension = "tier"` and Groovy's `dimension "tier"` are accepted.
fn assignment(text: &str, key: &str) -> Option<String> {
    let mut from = 0;
    while let Some(index) = find_code_word(text, key, from) {
        let after = index + key.len();
        let mut value_start = skip_trivia(text, after);
        if text[value_start..].starts_with('=') {
            value_start = skip_trivia(text, value_start + 1);
        }
        if let Some(value) = quoted_at(text, value_start) {
            return Some(value);
        }
        from = after;
    }
    None
}

/// The quoted string starting at `index`, if any.
fn quoted_at(text: &str, index: usize) -> Option<String> {
    let ch = text[index..].chars().next()?;
    if ch != '"' && ch != '\'' {
        return None;
    }
    quoted_strings(&text[index..]).into_iter().next()
}

/// All non-empty quoted strings in `text`, in order.
fn quoted_strings(text: &str) -> Vec<String> {
    let mut result = Vec::new();
    let mut chars = text.chars();
    while let Some(ch) = chars.next() {
        if ch != '"' && ch != '\'' {
            continue;
        }
        let quote = ch;
        let mut value = String::new();
        while let Some(next) = chars.next() {
            if next == '\\' {
                if let Some(escaped) = chars.next() {
                    value.push(escaped);
                }
            } else if next == quote {
                break;
            } else {
                value.push(next);
            }
        }
        if !value.is_empty() {
            result.push(value);
        }
    }
    result
}

/// Skip whitespace and comments.
fn skip_trivia(text: &str, mut index: usize) -> usize {
    loop {
        while let Some(ch) = text[index..].chars().next() {
            if ch.is_whitespace() {
                index += ch.len_utf8();
            } else {
                break;
            }
        }
        if text[index..].starts_with("//") {
            index = text[index..]
                .find('\n')
                .map_or(text.len(), |offset| index + offset);
            continue;
        }
        if text[index..].starts_with("/*") {
            if let Some(end) = text[index + 2..].find("*/") {
                index += 2 + end + 2;
                continue;
            }
            return text.len();
        }
        return index;
    }
}

/// Drop a `//` comment, but keep `//` inside a quoted string.
fn strip_line_comment(line: &str) -> &str {
    let mut quote = None;
    let mut chars = line.char_indices();
    while let Some((index, ch)) = chars.next() {
        match quote {
            Some(_) if ch == '\\' => {
                chars.next();
            }
            Some(open) if ch == open => quote = None,
            Some(_) => {}
            None if ch == '"' || ch == '\'' => quote = Some(ch),
            None if ch == '/' && line[index..].starts_with("//") => return &line[..index],
            None => {}
        }
    }
    line
}

/// Scanner that yields only code characters, skipping strings and comments.
struct Code<'a> {
    text: &'a str,
    index: usize,
    quote: Option<char>,
    line_comment: bool,
    block_comment: bool,
}

impl<'a> Code<'a> {
    fn new(text: &'a str, from: usize) -> Self {
        Self {
            text,
            index: from.min(text.len()),
            quote: None,
            line_comment: false,
            block_comment: false,
        }
    }

    fn next_code(&mut self) -> Option<(usize, char)> {
        while self.index < self.text.len() {
            let rest = &self.text[self.index..];
            let ch = rest.chars().next()?;

            if self.line_comment {
                if ch == '\n' {
                    self.line_comment = false;
                }
                self.index += ch.len_utf8();
                continue;
            }
            if self.block_comment {
                if rest.starts_with("*/") {
                    self.block_comment = false;
                    self.index += 2;
                } else {
                    self.index += ch.len_utf8();
                }
                continue;
            }
            if let Some(open) = self.quote {
                if ch == '\\' {
                    self.index += ch.len_utf8();
                    if let Some(next) = self.text[self.index..].chars().next() {
                        self.index += next.len_utf8();
                    }
                } else {
                    if ch == open {
                        self.quote = None;
                    }
                    self.index += ch.len_utf8();
                }
                continue;
            }
            if rest.starts_with("//") {
                self.line_comment = true;
                self.index += 2;
                continue;
            }
            if rest.starts_with("/*") {
                self.block_comment = true;
                self.index += 2;
                continue;
            }
            if ch == '"' || ch == '\'' {
                self.quote = Some(ch);
                self.index += ch.len_utf8();
                continue;
            }

            let start = self.index;
            self.index += ch.len_utf8();
            return Some((start, ch));
        }
        None
    }
}

/// Byte offset of `word` as a whole code word.
fn find_code_word(text: &str, word: &str, from: usize) -> Option<usize> {
    let mut code = Code::new(text, from);
    while let Some((index, _)) = code.next_code() {
        if !text[index..].starts_with(word) {
            continue;
        }
        let before_ok = index == 0
            || text[..index]
                .chars()
                .next_back()
                .map_or(true, |ch| !is_word_char(ch));
        let after = index + word.len();
        let after_ok = after >= text.len()
            || text[after..]
                .chars()
                .next()
                .map_or(true, |ch| !is_word_char(ch));
        if before_ok && after_ok {
            return Some(index);
        }
    }
    None
}

/// Byte offset of the next code occurrence of `wanted`.
fn find_code_char(text: &str, wanted: char, from: usize) -> Option<usize> {
    let mut code = Code::new(text, from);
    while let Some((index, ch)) = code.next_code() {
        if ch == wanted {
            return Some(index);
        }
    }
    None
}

/// Byte offset of the delimiter closing the one at `open_index`.
fn matching_delimiter(
    text: &str,
    open_index: usize,
    open: char,
    close: char,
) -> Option<usize> {
    if text[open_index..].chars().next()? != open {
        return None;
    }
    let mut depth = 1usize;
    let mut code = Code::new(text, open_index + open.len_utf8());
    while let Some((index, ch)) = code.next_code() {
        if ch == open {
            depth += 1;
        } else if ch == close {
            depth -= 1;
            if depth == 0 {
                return Some(index);
            }
        }
    }
    None
}

fn is_word_char(ch: char) -> bool {
    ch.is_ascii_alphanumeric() || ch == '_'
}

fn is_ident_start(ch: char) -> bool {
    ch.is_ascii_alphabetic() || ch == '_'
}

fn identifier_end(text: &str, start: usize) -> usize {
    let mut end = start;
    for ch in text[start..].chars() {
        if !is_word_char(ch) {
            break;
        }
        end += ch.len_utf8();
    }
    end
}

/// Keep the first occurrence of each value.
fn unique_in_order(values: Vec<String>) -> Vec<String> {
    let mut result = Vec::new();
    for value in values {
        if !result.contains(&value) {
            result.push(value);
        }
    }
    result
}

/// Keep the first flavor with each name.
fn unique_flavors(flavors: Vec<Flavor>) -> Vec<Flavor> {
    let mut result: Vec<Flavor> = Vec::new();
    for flavor in flavors {
        if !result.iter().any(|kept| kept.name == flavor.name) {
            result.push(flavor);
        }
    }
    result
}

/// Upper-case the first character, as Gradle does for later variant words.
fn capitalize(text: &str) -> String {
    let mut chars = text.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
        None => String::new(),
    }
}

/// Indentation before `index` on its line.
fn line_indent(text: &str, index: usize) -> String {
    let start = text[..index].rfind('\n').map_or(0, |offset| offset + 1);
    text[start..index]
        .chars()
        .take_while(|ch| *ch == ' ' || *ch == '\t')
        .collect()
}

/// Line ending already used by `text`, defaulting to LF.
fn preferred_ending(text: &str) -> &'static str {
    if text.contains("\r\n") {
        "\r\n"
    } else {
        "\n"
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ONE_DIMENSION: &str = r#"android {
    flavorDimensions += "tier"
    productFlavors {
        create("free") {
            dimension = "tier"
        }
        create("paid") {
            dimension = "tier"
        }
    }
}
"#;

    const TWO_DIMENSIONS: &str = r#"android {
    flavorDimensions += "tier"
    flavorDimensions += "market"
    productFlavors {
        create("free") {
            dimension = "tier"
        }
        create("paid") {
            dimension = "tier"
        }
        create("debug") {
            dimension = "market"
        }
    }
}
"#;

    #[test]
    fn dimensions_one_and_two() {
        assert_eq!(dimensions(r#"flavorDimensions += "tier""#), ["tier"]);
        assert_eq!(
            dimensions(r#"flavorDimensions("tier", "market")"#),
            ["market", "tier"]
        );
        // Repeating a dimension must not repeat it in the result.
        assert_eq!(
            dimensions("flavorDimensions += \"tier\"\nflavorDimensions += \"tier\"\n"),
            ["tier"]
        );
    }

    #[test]
    fn add_dimension_new() {
        assert_eq!(
            add_dimension("", "tier").unwrap(),
            "flavorDimensions += \"tier\"\n"
        );
        assert_eq!(
            add_dimension("flavorDimensions(\"tier\")\n", "market").unwrap(),
            "flavorDimensions(\"tier\", \"market\")\n"
        );
        let appended = add_dimension("flavorDimensions += \"tier\"\n", "market").unwrap();
        assert_eq!(dimensions(&appended), ["market", "tier"]);
        assert!(appended.contains("flavorDimensions += \"market\""));
    }

    #[test]
    fn add_dimension_existing_none() {
        assert_eq!(
            add_dimension("flavorDimensions += \"tier\"\n", "tier"),
            None
        );
        assert_eq!(
            add_dimension("flavorDimensions(\"market\", \"tier\")\n", "market"),
            None
        );
    }

    #[test]
    fn add_flavor_creates_block() {
        assert_eq!(
            add_flavor("", "free", "tier").unwrap(),
            "productFlavors {\n    create(\"free\") {\n        dimension = \"tier\"\n    }\n}\n"
        );
    }

    #[test]
    fn add_flavor_into_block() {
        let text = "android {\n    productFlavors {\n        create(\"free\") {\n            dimension = \"tier\"\n        }\n    }\n}\n";
        let out = add_flavor(text, "paid", "tier").unwrap();
        assert_eq!(
            out,
            "android {\n    productFlavors {\n        create(\"free\") {\n            dimension = \"tier\"\n        }\n        create(\"paid\") {\n            dimension = \"tier\"\n        }\n    }\n}\n"
        );
    }

    #[test]
    fn existing_flavor_none() {
        assert_eq!(add_flavor(ONE_DIMENSION, "free", "tier"), None);
        assert_eq!(add_flavor(ONE_DIMENSION, "pro", "tier").is_some(), true);
    }

    #[test]
    fn variants_cartesian() {
        assert_eq!(variants(TWO_DIMENSIONS), ["freeDebug", "paidDebug"]);

        // Dimension order is outer, flavor order is inner.
        let text = r#"flavorDimensions += "tier"
flavorDimensions += "market"
productFlavors {
    create("free") { dimension = "tier" }
    create("paid") { dimension = "tier" }
    create("debug") { dimension = "market" }
    create("staging") { dimension = "market" }
}
"#;
        assert_eq!(
            variants(text),
            ["freeDebug", "freeStaging", "paidDebug", "paidStaging"]
        );
    }

    #[test]
    fn variants_one_dimension() {
        assert_eq!(variants(ONE_DIMENSION), ["free", "paid"]);
    }

    #[test]
    fn summary_counts_each_part() {
        assert_eq!(
            summary(TWO_DIMENSIONS),
            "2 dimension(s), 3 flavor(s), 2 variant(s)"
        );
        assert_eq!(
            summary(ONE_DIMENSION),
            "1 dimension(s), 2 flavor(s), 2 variant(s)"
        );
    }

    #[test]
    fn empty_input_has_nothing() {
        assert!(dimensions("").is_empty());
        assert!(variants("").is_empty());
        assert_eq!(summary(""), "0 dimension(s), 0 flavor(s), 0 variant(s)");
    }
}
