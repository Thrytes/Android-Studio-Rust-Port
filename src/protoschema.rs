//! Navigate from a generated protobuf type back to its `.proto` schema.
//!
//! Android builds turn `.proto` sources into Java classes, and the editor often
//! has the generated class open rather than the schema. This module parses the
//! small subset of proto syntax that declares messages and fields, extracts
//! generated class names, and maps a generated class to the message
//! declaration it came from. It is standalone: the text may come from any
//! module, so nothing here depends on the rest of the crate.

/// One lexical token with the 1-based line it started on.
#[derive(Debug, Clone)]
struct Token {
    text: String,
    line: usize,
}

/// A message declaration collected from a proto source.
struct ProtoMessage {
    name: String,
    line: usize,
    fields: Vec<(String, String)>,
}

/// Parse message declarations and their fields from proto source text.
///
/// Messages are sorted by name and fields by field name, so two files that
/// declare the same schema compare equal regardless of declaration order.
pub fn parse_proto(text: &str) -> Vec<(String, Vec<(String, String)>)> {
    let mut messages: Vec<(String, Vec<(String, String)>)> = parse_messages(text)
        .into_iter()
        .map(|message| (message.name, sorted_fields(message.fields)))
        .collect();
    messages.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
    messages
}

/// Collect generated class names from Java protobuf output.
///
/// A class counts when it is an outer class (`FooOuterClass`) or when its
/// declaration implements `com.google.protobuf.Message`. Builders and
/// `...OrBuilder` interfaces are deliberately excluded: they are not the
/// generated type a developer navigates from.
pub fn parse_generated(text: &str) -> Vec<String> {
    let lines: Vec<&str> = text.lines().collect();
    let mut names = Vec::new();
    let mut index = 0;
    while index < lines.len() {
        let line = lines[index].trim_start();
        if line.starts_with("//") || line.starts_with('*') || line.starts_with("/*") {
            index += 1;
            continue;
        }
        let Some(position) = class_keyword(lines[index]) else {
            index += 1;
            continue;
        };

        // Class headers are often wrapped over several lines, so join them
        // until the opening brace before deciding what the class implements.
        let mut header = lines[index][position..].to_string();
        let mut end = index;
        while !header.contains('{') && !header.contains(';') && end + 1 < lines.len() && end - index < 8
        {
            end += 1;
            header.push(' ');
            header.push_str(lines[end].trim());
        }

        if let Some(name) = class_name(&header) {
            if name.ends_with("OuterClass") || implements_message(&header) {
                names.push(name);
            }
        }
        index = end + 1;
    }
    names.sort();
    names.dedup();
    names
}

/// Map a generated class to its proto message and 1-based declaration line.
///
/// `FooOuterClass` is stripped to `Foo`; without the strip an outer class would
/// never match the message it wraps.
pub fn navigate(generated: &str, proto_text: &str) -> Option<(String, usize)> {
    let base = generated_base(generated);
    parse_messages(proto_text)
        .into_iter()
        .find(|message| message.name == base)
        .map(|message| (message.name, message.line))
}

/// Fields of one message as `(type, name)` pairs, sorted by field name.
pub fn fields_of(proto_text: &str, message: &str) -> Vec<(String, String)> {
    parse_proto(proto_text)
        .into_iter()
        .find(|(name, _)| name == message)
        .map(|(_, fields)| fields)
        .unwrap_or_default()
}

/// One-line overview of a proto source and its generated counterpart.
pub fn summary(proto_text: &str, generated: &str) -> String {
    let messages = parse_proto(proto_text);
    let classes = parse_generated(generated);
    // Count generated classes that resolve, so the number says how much of the
    // generated surface can be navigated.
    let matched = classes
        .iter()
        .filter(|class| navigate(class, proto_text).is_some())
        .count();
    format!(
        "{} message(s), {} generated class(es), {} matched",
        messages.len(),
        classes.len(),
        matched
    )
}

/// Simple name of a generated class, with the outer-class suffix removed.
fn generated_base(generated: &str) -> &str {
    let name = generated.trim();
    // Nested classes arrive as `Outer$Inner` and package-qualified names as
    // `com.example.Outer`; only the last segment names the message.
    let simple = name
        .rsplit(|c| c == '.' || c == '$')
        .next()
        .unwrap_or(name);
    simple.strip_suffix("OuterClass").unwrap_or(simple)
}

fn parse_messages(text: &str) -> Vec<ProtoMessage> {
    let tokens = tokenize(text);
    let mut messages = Vec::new();
    let mut index = 0;
    while index < tokens.len() {
        if tokens[index].text == "message" {
            index = parse_message(&tokens, index, &mut messages);
        } else {
            index += 1;
        }
    }
    messages
}

/// Parse one `message Name { ... }` starting at `start`, returning the index
/// just past its closing brace. Nested messages are appended too.
fn parse_message(tokens: &[Token], start: usize, messages: &mut Vec<ProtoMessage>) -> usize {
    let Some(name_token) = tokens.get(start + 1) else {
        return start + 1;
    };
    if !is_identifier(&name_token.text) {
        return start + 1;
    }
    let name = name_token.text.clone();
    let line = tokens[start].line;

    let mut index = start + 2;
    while index < tokens.len() && tokens[index].text != "{" {
        index += 1;
    }
    if index >= tokens.len() {
        messages.push(ProtoMessage {
            name,
            line,
            fields: Vec::new(),
        });
        return index;
    }
    index += 1;

    let mut fields = Vec::new();
    while index < tokens.len() && tokens[index].text != "}" {
        match tokens[index].text.as_str() {
            "message" => index = parse_message(tokens, index, messages),
            "enum" | "service" | "extend" => index = skip_block(tokens, index),
            "oneof" => index = parse_oneof(tokens, index, &mut fields),
            "option" | "reserved" | "extensions" | "import" | "package" | "syntax" | "edition" => {
                index = skip_statement(tokens, index)
            }
            _ => {
                let (next, field) = parse_statement(tokens, index);
                if let Some(field) = field {
                    fields.push(field);
                }
                index = next;
            }
        }
    }
    messages.push(ProtoMessage { name, line, fields });
    if index < tokens.len() {
        index + 1
    } else {
        index
    }
}

/// Fields inside a `oneof` still belong to the enclosing message.
fn parse_oneof(tokens: &[Token], start: usize, fields: &mut Vec<(String, String)>) -> usize {
    let mut index = start;
    while index < tokens.len() && tokens[index].text != "{" {
        index += 1;
    }
    if index >= tokens.len() {
        return index;
    }
    index += 1;
    while index < tokens.len() && tokens[index].text != "}" {
        if matches!(tokens[index].text.as_str(), "option" | "reserved") {
            index = skip_statement(tokens, index);
        } else {
            let (next, field) = parse_statement(tokens, index);
            if let Some(field) = field {
                fields.push(field);
            }
            index = next;
        }
    }
    if index < tokens.len() {
        index + 1
    } else {
        index
    }
}

/// Parse a statement up to `;`, or skip an unknown `{ ... }` block.
fn parse_statement(tokens: &[Token], start: usize) -> (usize, Option<(String, String)>) {
    let mut end = start;
    while end < tokens.len() {
        match tokens[end].text.as_str() {
            ";" => break,
            "{" => {
                // Groups and other block statements are not plain fields.
                return (skip_block(tokens, start), None);
            }
            "}" => return (end, None),
            _ => end += 1,
        }
    }
    if end >= tokens.len() {
        return (end, None);
    }
    let field = field_from_statement(&tokens[start..end]);
    (end + 1, field)
}

/// A field statement is `[label] type name = number [options]`.
fn field_from_statement(tokens: &[Token]) -> Option<(String, String)> {
    let first = tokens.first()?.text.as_str();
    if matches!(
        first,
        "option"
            | "reserved"
            | "extensions"
            | "extend"
            | "import"
            | "package"
            | "syntax"
            | "edition"
            | "enum"
            | "message"
            | "oneof"
            | "service"
            | "rpc"
            | "returns"
    ) {
        return None;
    }

    // The name sits immediately before the field number's `=`.
    let equals = tokens.iter().position(|token| token.text == "=")?;
    if equals == 0 {
        return None;
    }
    let name = &tokens[equals - 1].text;
    if !is_identifier(name) {
        return None;
    }
    let field_type = join_type(&tokens[..equals - 1]);
    if field_type.is_empty() {
        return None;
    }
    Some((field_type, name.clone()))
}

fn skip_statement(tokens: &[Token], start: usize) -> usize {
    let mut index = start;
    while index < tokens.len() {
        match tokens[index].text.as_str() {
            ";" => return index + 1,
            "{" => return skip_block(tokens, index),
            "}" => return index,
            _ => index += 1,
        }
    }
    index
}

fn skip_block(tokens: &[Token], start: usize) -> usize {
    let mut index = start;
    while index < tokens.len() && tokens[index].text != "{" {
        if tokens[index].text == ";" {
            return index + 1;
        }
        index += 1;
    }
    if index >= tokens.len() {
        return index;
    }

    let mut depth = 0usize;
    while index < tokens.len() {
        match tokens[index].text.as_str() {
            "{" => depth += 1,
            "}" => {
                depth -= 1;
                if depth == 0 {
                    return index + 1;
                }
            }
            _ => {}
        }
        index += 1;
    }
    index
}

fn sorted_fields(mut fields: Vec<(String, String)>) -> Vec<(String, String)> {
    fields.sort_by(|a, b| a.1.cmp(&b.1).then_with(|| a.0.cmp(&b.0)));
    fields
}

/// Rebuild a type from tokens, keeping generics and qualified names tight.
fn join_type(tokens: &[Token]) -> String {
    let mut out = String::new();
    for token in tokens {
        let text = token.text.as_str();
        let tight_before = matches!(text, "," | ">" | "]" | ")" | "." | "<");
        let tight_after_previous = out.ends_with('<')
            || out.ends_with('[')
            || out.ends_with('(')
            || out.ends_with('.');
        if !out.is_empty() && !tight_before && !tight_after_previous {
            out.push(' ');
        }
        out.push_str(text);
    }
    out
}

fn tokenize(text: &str) -> Vec<Token> {
    let mut tokens = Vec::new();
    let mut chars = text.char_indices().peekable();
    let mut line = 1usize;

    while let Some((_, ch)) = chars.next() {
        match ch {
            '\n' => line += 1,
            c if c.is_whitespace() => {}
            '/' => match chars.peek().map(|&(_, next)| next) {
                Some('/') => {
                    while let Some(&(_, next)) = chars.peek() {
                        if next == '\n' {
                            break;
                        }
                        chars.next();
                    }
                }
                Some('*') => {
                    chars.next();
                    let mut previous = '\0';
                    for (_, next) in chars.by_ref() {
                        if next == '\n' {
                            line += 1;
                        }
                        if previous == '*' && next == '/' {
                            break;
                        }
                        previous = next;
                    }
                }
                _ => tokens.push(Token {
                    text: "/".to_string(),
                    line,
                }),
            },
            '"' | '\'' => {
                let quote = ch;
                let mut literal = String::from(quote);
                while let Some((_, next)) = chars.next() {
                    if next == '\n' {
                        line += 1;
                    }
                    literal.push(next);
                    if next == '\\' {
                        if let Some((_, escaped)) = chars.next() {
                            if escaped == '\n' {
                                line += 1;
                            }
                            literal.push(escaped);
                        }
                    } else if next == quote {
                        break;
                    }
                }
                tokens.push(Token {
                    text: literal,
                    line,
                });
            }
            c if is_ident_start(c) => {
                let mut ident = String::from(c);
                while let Some(&(_, next)) = chars.peek() {
                    if is_ident_continue(next) {
                        ident.push(next);
                        chars.next();
                    } else {
                        break;
                    }
                }
                tokens.push(Token {
                    text: ident,
                    line,
                });
            }
            _ => tokens.push(Token {
                text: ch.to_string(),
                line,
            }),
        }
    }
    tokens
}

fn is_ident_start(c: char) -> bool {
    c.is_alphabetic() || c == '_'
}

fn is_ident_continue(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

fn is_identifier(text: &str) -> bool {
    let mut chars = text.chars();
    matches!(chars.next(), Some(c) if is_ident_start(c)) && chars.all(is_ident_continue)
}

/// Byte offset of the `class` keyword, ignoring words like `classification`.
fn class_keyword(line: &str) -> Option<usize> {
    let keyword = "class";
    let mut search = 0;
    while let Some(offset) = line[search..].find(keyword) {
        let start = search + offset;
        let before_ok = line[..start]
            .chars()
            .next_back()
            .map_or(true, |c| !is_ident_continue(c));
        let after_ok = line[start + keyword.len()..]
            .chars()
            .next()
            .map_or(true, |c| !is_ident_continue(c));
        if before_ok && after_ok {
            return Some(start);
        }
        search = start + keyword.len();
    }
    None
}

fn class_name(header: &str) -> Option<String> {
    let position = class_keyword(header)?;
    let after = header[position + "class".len()..].trim_start();
    let name: String = after
        .chars()
        .take_while(|c| is_ident_continue(*c))
        .collect();
    if name.is_empty() {
        None
    } else {
        Some(name)
    }
}

/// Whether the header names `com.google.protobuf.Message` as a type, rather
/// than the longer `MessageOrBuilder`.
fn implements_message(header: &str) -> bool {
    let needle = "com.google.protobuf.Message";
    let mut search = 0;
    while let Some(offset) = header[search..].find(needle) {
        let start = search + offset;
        let end = start + needle.len();
        let before_ok = header[..start]
            .chars()
            .next_back()
            .map_or(true, |c| !is_ident_continue(c) && c != '.');
        let after_ok = header[end..]
            .chars()
            .next()
            .map_or(true, |c| !is_ident_continue(c));
        if before_ok && after_ok {
            return true;
        }
        search = end;
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    const PROTO: &str = "syntax = \"proto3\";\n\n\
message User {\n  string name = 1;\n  int32 age = 2;\n  repeated string tags = 3;\n}\n\n\
message Address {\n  string city = 1;\n}\n";

    #[test]
    fn parses_two_messages() {
        let messages = parse_proto(PROTO);
        assert_eq!(messages.len(), 2);
        assert_eq!(messages[0].0, "Address");
        assert_eq!(messages[0].1, vec![("string".to_string(), "city".to_string())]);
        assert_eq!(messages[1].0, "User");
    }

    #[test]
    fn keeps_repeated_field_type() {
        let fields = fields_of(PROTO, "User");
        assert!(fields.contains(&("repeated string".to_string(), "tags".to_string())));
    }

    #[test]
    fn parses_generated_classes() {
        let generated = "public final class UserOuterClass {\n\
  public static final class User extends com.google.protobuf.GeneratedMessageV3 implements com.google.protobuf.Message {\n\
  }\n\
  public static final class Builder implements com.google.protobuf.MessageOrBuilder {\n\
  }\n\
}\n";
        assert_eq!(parse_generated(generated), vec!["User", "UserOuterClass"]);
    }

    #[test]
    fn navigates_simple_generated_class() {
        assert_eq!(
            navigate("User", PROTO),
            Some(("User".to_string(), 3))
        );
    }

    #[test]
    fn navigates_outer_class_to_first_message() {
        let proto = "// header\nmessage Foo {\n  string name = 1;\n}\nmessage Bar {}\n";
        assert_eq!(
            navigate("FooOuterClass", proto),
            Some(("Foo".to_string(), 2))
        );
    }

    #[test]
    fn navigate_missing_is_none() {
        assert_eq!(navigate("Missing", PROTO), None);
    }

    #[test]
    fn finds_fields_of_one_message() {
        assert_eq!(
            fields_of(PROTO, "User"),
            vec![
                ("int32".to_string(), "age".to_string()),
                ("string".to_string(), "name".to_string()),
                ("repeated string".to_string(), "tags".to_string()),
            ]
        );
        assert!(fields_of(PROTO, "Missing").is_empty());
    }

    #[test]
    fn summary_counts() {
        let generated = "public final class User extends com.google.protobuf.GeneratedMessageV3 implements com.google.protobuf.Message {}\n\
public final class Address extends com.google.protobuf.GeneratedMessageV3 implements com.google.protobuf.Message {}\n\
public final class Order extends com.google.protobuf.GeneratedMessageV3 implements com.google.protobuf.Message {}\n";
        assert_eq!(
            summary(PROTO, generated),
            "2 message(s), 3 generated class(es), 2 matched"
        );
    }

    #[test]
    fn empty_inputs_stay_empty() {
        assert!(parse_proto("").is_empty());
        assert!(parse_generated("").is_empty());
        assert_eq!(navigate("User", ""), None);
        assert!(fields_of("", "User").is_empty());
        assert_eq!(summary("", ""), "0 message(s), 0 generated class(es), 0 matched");
    }
}
