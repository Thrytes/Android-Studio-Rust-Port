//! Javadoc stub generation from Java method signatures.
//!
//! The "Generate documentation stub" action reads the method signature under
//! the caret and expands it into `@param`, `@return` and `@throws` tags.
//! Parsing lives here so the UI only inserts the returned block: signatures
//! can carry modifiers, annotations, generics containing commas, varargs and a
//! `throws` clause, all of which plain string splitting would get wrong.

/// Declaration modifiers that can precede a return type.
const MODIFIERS: &[&str] = &[
    "public",
    "protected",
    "private",
    "static",
    "final",
    "abstract",
    "synchronized",
    "native",
    "default",
    "strictfp",
    "transient",
    "volatile",
];

/// Parse a Java method signature into its return type, parameters and
/// checked exceptions.
///
/// `public String fetch(int id, String name) throws IOException` becomes
/// `("String", [("int", "id"), ("String", "name")], ["IOException"])`.
/// Generic types are kept verbatim (including commas inside `<...>`), and a
/// varargs parameter keeps its `...` on the type while the name is the plain
/// identifier. Constructors are rejected because they have no return type to
/// document.
/// `(return type, parameters, thrown exceptions)` of a parsed signature.
pub type ParsedSignature = (String, Vec<(String, String)>, Vec<String>);

pub fn parse_signature(line: &str) -> Option<ParsedSignature> {
    let line = line.trim();
    if line.is_empty() {
        return None;
    }

    let open = line.find('(')?;
    // The parameter list may contain annotations with their own parens, so the
    // closing paren has to be matched by depth rather than found with `rfind`.
    let close = matching_paren(line, open)?;

    let head = strip_modifiers(line[..open].trim());
    let (return_type, _method_name) = split_type_and_name(head)?;

    let params = parse_params(&line[open + 1..close])?;
    let exceptions = parse_throws(line[close + 1..].trim());

    Some((return_type, params, exceptions))
}

/// Build the javadoc tag lines for a parsed signature.
///
/// One `@param` line per parameter, `@return` only when the method actually
/// returns a value, and one `@throws` line per declared exception. The
/// placeholder description keeps the tags valid javadoc until the author fills
/// them in.
pub fn stub(return_type: &str, params: &[(String, String)], exceptions: &[String]) -> String {
    let mut lines = Vec::new();

    for (_, name) in params {
        lines.push(format!("@param {name} description"));
    }

    // `void` has no value, so a `@return` tag would be wrong there.
    if return_type.trim() != "void" {
        lines.push("@return description".to_string());
    }

    for exception in exceptions {
        lines.push(format!("@throws {exception} description"));
    }

    lines.join("\n")
}

/// Parse a signature line and wrap its tags in a `/** ... */` block.
///
/// The block is indented like the input line so it can replace the signature
/// in place without the caller re-indenting every line.
pub fn from_method(line: &str) -> Option<String> {
    let indent: String = line.chars().take_while(|ch| ch.is_whitespace()).collect();
    let (return_type, params, exceptions) = parse_signature(line)?;
    let tags = stub(&return_type, &params, &exceptions);

    let mut block = String::new();
    block.push_str(&indent);
    block.push_str("/**\n");
    for tag in tags.lines() {
        block.push_str(&indent);
        block.push_str(" * ");
        block.push_str(tag);
        block.push('\n');
    }
    block.push_str(&indent);
    block.push_str(" */");

    Some(block)
}

/// Summarize how many tags a stub contains, e.g. `2 param tag(s), 1 return tag`.
///
/// Only `@param` and `@return` are counted: they are the tags whose presence
/// depends on the parsed signature shape, which is what the status line
/// reports.
pub fn summary(stub: &str) -> String {
    let mut params = 0;
    let mut returns = 0;

    for line in stub.lines() {
        match line.split_whitespace().next().unwrap_or("") {
            "@param" => params += 1,
            "@return" => returns += 1,
            _ => {}
        }
    }

    format!("{params} param tag(s), {returns} return tag")
}

/// Byte offset of the `)` matching the `(` at `open`, if balanced.
fn matching_paren(text: &str, open: usize) -> Option<usize> {
    let mut depth = 0i32;
    for (offset, ch) in text[open..].char_indices() {
        match ch {
            '(' => depth += 1,
            ')' => {
                depth -= 1;
                if depth == 0 {
                    return Some(open + offset);
                }
            }
            _ => {}
        }
    }
    None
}

/// Split on `separator` only at the top level of `<>`, `()` and `[]`.
///
/// Generic arguments and annotation arguments may contain the separator, so a
/// plain `split(',')` would tear `Map<String, Integer>` apart.
fn split_top_level(text: &str, separator: char) -> Vec<&str> {
    let mut parts = Vec::new();
    let mut depth = 0i32;
    let mut start = 0;

    for (index, ch) in text.char_indices() {
        match ch {
            '<' | '(' | '[' => depth += 1,
            '>' | ')' | ']' => depth -= 1,
            _ if ch == separator && depth == 0 => {
                parts.push(&text[start..index]);
                start = index + ch.len_utf8();
            }
            _ => {}
        }
    }
    parts.push(&text[start..]);

    parts
}

/// Drop leading modifiers, annotations and generic method type parameters.
fn strip_modifiers(mut text: &str) -> &str {
    loop {
        text = text.trim_start();
        let end = text.find(char::is_whitespace).unwrap_or(text.len());
        let token = &text[..end];

        if MODIFIERS.contains(&token) {
            text = &text[end..];
            continue;
        }

        if token.starts_with('@') {
            text = skip_annotation(text);
            continue;
        }

        // `<T extends Comparable<T>> T max(...)` declares the method's own type
        // parameters before the return type; they are not part of it.
        if token.starts_with('<') {
            match skip_angle_group(text) {
                Some(rest) => {
                    text = rest;
                    continue;
                }
                None => return text,
            }
        }

        return text;
    }
}

/// Drop `final` and parameter annotations such as `@NonNull` or `@Size(max = 1)`.
fn strip_param_prefixes(mut text: &str) -> &str {
    loop {
        text = text.trim_start();
        let end = text.find(char::is_whitespace).unwrap_or(text.len());
        let token = &text[..end];

        if token == "final" {
            text = &text[end..];
            continue;
        }

        if token.starts_with('@') {
            text = skip_annotation(text);
            continue;
        }

        return text;
    }
}

/// Skip `@Name` and its optional `(...)` argument list.
fn skip_annotation(text: &str) -> &str {
    // The leading `@` keeps itself in the name run so the scan starts after it.
    let name_end = text
        .find(|ch: char| !(ch.is_alphanumeric() || ch == '_' || ch == '.' || ch == '@'))
        .unwrap_or(text.len());
    let rest = &text[name_end..];

    if rest.starts_with('(') {
        if let Some(close) = matching_paren(rest, 0) {
            return &rest[close + 1..];
        }
    }

    rest
}

/// Skip a balanced `<...>` group at the start of `text`.
fn skip_angle_group(text: &str) -> Option<&str> {
    let mut depth = 0i32;
    for (index, ch) in text.char_indices() {
        match ch {
            '<' => depth += 1,
            '>' => {
                depth -= 1;
                if depth == 0 {
                    return Some(&text[index + 1..]);
                }
            }
            _ => {}
        }
    }
    None
}

/// Split `type name` at the last top-level whitespace.
///
/// The scan ignores whitespace inside `<...>` so `Map<String, Integer> counts`
/// yields the whole generic type instead of stopping after the comma.
fn split_type_and_name(text: &str) -> Option<(String, String)> {
    let mut depth = 0i32;
    let mut split = None;

    for (index, ch) in text.char_indices() {
        match ch {
            '<' => depth += 1,
            '>' => depth -= 1,
            ch if ch.is_whitespace() && depth == 0 => split = Some(index),
            _ => {}
        }
    }

    let index = split?;
    let ty = text[..index].trim();
    let name = text[index..].trim();
    if ty.is_empty() || name.is_empty() {
        return None;
    }

    Some((ty.to_string(), name.to_string()))
}

/// Parse a comma-separated parameter list.
fn parse_params(text: &str) -> Option<Vec<(String, String)>> {
    let text = text.trim();
    if text.is_empty() {
        return Some(Vec::new());
    }

    let mut params = Vec::new();
    for part in split_top_level(text, ',') {
        let part = strip_param_prefixes(part);
        params.push(split_type_and_name(part)?);
    }

    Some(params)
}

/// Parse the `throws A, B` clause after the parameter list.
///
/// Anything else after the parens (a `;`, an opening brace or an interface
/// method's `default` body) is not an exception list and is ignored.
fn parse_throws(tail: &str) -> Vec<String> {
    let Some(rest) = tail.trim().strip_prefix("throws") else {
        return Vec::new();
    };

    let rest = rest.trim();
    let end = rest.find(['{', ';']).unwrap_or(rest.len());

    split_top_level(&rest[..end], ',')
        .into_iter()
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .map(str::to_string)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_a_full_signature() {
        let (return_type, params, exceptions) =
            parse_signature("public String fetch(int id, String name) throws IOException").unwrap();

        assert_eq!(return_type, "String");
        assert_eq!(
            params,
            vec![
                ("int".to_string(), "id".to_string()),
                ("String".to_string(), "name".to_string()),
            ]
        );
        assert_eq!(exceptions, vec!["IOException".to_string()]);
    }

    #[test]
    fn keeps_generics_with_nested_commas() {
        let (return_type, params, exceptions) = parse_signature(
            "public Map<String, List<Integer>> group(Map<String, Integer> counts, List<? extends Number> values)",
        )
        .unwrap();

        assert_eq!(return_type, "Map<String, List<Integer>>");
        assert_eq!(
            params,
            vec![
                ("Map<String, Integer>".to_string(), "counts".to_string()),
                ("List<? extends Number>".to_string(), "values".to_string()),
            ]
        );
        assert!(exceptions.is_empty());
    }

    #[test]
    fn varargs_keep_the_type_and_take_the_last_name() {
        let (_, params, _) =
            parse_signature("public void log(String format, Object... args)").unwrap();

        assert_eq!(
            params,
            vec![
                ("String".to_string(), "format".to_string()),
                ("Object...".to_string(), "args".to_string()),
            ]
        );
    }

    #[test]
    fn signature_without_throws_has_no_exceptions() {
        let (return_type, params, exceptions) = parse_signature("int size()").unwrap();

        assert_eq!(return_type, "int");
        assert!(params.is_empty());
        assert!(exceptions.is_empty());
    }

    #[test]
    fn stub_emits_param_and_return_tags() {
        let stub = stub("String", &[("int".to_string(), "id".to_string())], &[]);

        assert_eq!(stub, "@param id description\n@return description");
    }

    #[test]
    fn void_has_no_return_tag() {
        let stub = stub(
            "void",
            &[("int".to_string(), "id".to_string())],
            &["IOException".to_string()],
        );

        assert_eq!(
            stub,
            "@param id description\n@throws IOException description"
        );
    }

    #[test]
    fn from_method_builds_an_indented_block() {
        let block = from_method("    public String fetch(int id) throws IOException").unwrap();

        assert_eq!(
            block,
            "    /**\n     * @param id description\n     * @return description\n     * @throws IOException description\n     */"
        );
    }

    #[test]
    fn summary_counts_the_tags() {
        let stub = stub(
            "String",
            &[
                ("int".to_string(), "id".to_string()),
                ("String".to_string(), "name".to_string()),
            ],
            &["IOException".to_string()],
        );

        assert_eq!(summary(&stub), "2 param tag(s), 1 return tag");
    }

    #[test]
    fn invalid_lines_are_rejected() {
        assert_eq!(parse_signature("this is not a method"), None);
        assert_eq!(parse_signature("public void broken("), None);
        assert_eq!(from_method(""), None);
    }
}
