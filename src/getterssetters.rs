//! Getter and setter generation for Java fields (Generate Getters and Setters).
//!
//! The parser only accepts declarations that sit directly in the class body
//! (brace depth 1), so locals inside methods and nested declarations are never
//! mistaken for fields. Accessors follow Java conventions: `getX` for values,
//! `isX` for `boolean`, and no accessor for state that cannot behave like an
//! instance property (`static`) or cannot be reassigned (`final`).

/// Java modifiers that carry no meaning for a generated accessor.
const MODIFIERS: &[&str] = &[
    "public",
    "private",
    "protected",
    "static",
    "final",
    "transient",
    "volatile",
    "synchronized",
    "native",
    "abstract",
    "strictfp",
    "default",
];

/// One Java field, reduced to what accessor generation needs.
pub struct Field {
    pub name: String,
    pub ty: String,
    pub is_static: bool,
    pub is_final: bool,
}

/// Collect the fields declared directly in a class body.
///
/// Comments, method signatures and anything nested deeper than the class body
/// are skipped: brace depth is the only reliable way to tell a field from a
/// local variable, which looks like a declaration too.
pub fn parse_fields(text: &str) -> Vec<Field> {
    let mut fields = Vec::new();
    let mut depth = 0i32;
    let mut in_block_comment = false;
    for line in text.lines() {
        let code = strip_comments(line, &mut in_block_comment);
        let code = code.trim();
        if depth == 1 && !code.is_empty() {
            // Only the part before an initializer decides whether this is a
            // field: `int x = compute();` is one, `void run() {` is not.
            let head = code.split('=').next().unwrap_or(code);
            if !head.contains('(') && !head.contains(')') {
                if let Some(field) = parse_declaration(code) {
                    fields.push(field);
                }
            }
        }
        depth += brace_delta(code);
    }
    fields
}

/// Parse one field declaration, or `None` when the line is not one.
fn parse_declaration(code: &str) -> Option<Field> {
    let statement = code.strip_suffix(';')?;
    // Initializers are irrelevant to accessors; keep type and name only.
    let declaration = statement.split('=').next().unwrap_or(statement);
    let mut tokens: Vec<&str> = declaration.split_whitespace().collect();
    let name = tokens.pop()?;
    if tokens.is_empty() || !is_identifier(name) {
        return None;
    }
    let is_static = tokens.contains(&"static");
    let is_final = tokens.contains(&"final");
    let ty = tokens
        .into_iter()
        .filter(|token| !MODIFIERS.contains(token) && !token.starts_with('@'))
        .collect::<Vec<_>>()
        .join(" ");
    if ty.is_empty() {
        return None;
    }
    Some(Field {
        name: name.to_string(),
        ty,
        is_static,
        is_final,
    })
}

/// Whether `name` can be a Java field identifier.
fn is_identifier(name: &str) -> bool {
    let mut chars = name.chars();
    match chars.next() {
        Some(first) => {
            (first.is_alphabetic() || first == '_' || first == '$')
                && chars.all(|c| c.is_alphanumeric() || c == '_' || c == '$')
        }
        None => false,
    }
}

/// Remove `//` and `/* */` comments from one line, carrying block state.
fn strip_comments(line: &str, in_block: &mut bool) -> String {
    let mut out = String::new();
    let mut chars = line.chars().peekable();
    let mut in_string: Option<char> = None;
    while let Some(c) = chars.next() {
        if *in_block {
            if c == '*' && chars.peek() == Some(&'/') {
                chars.next();
                *in_block = false;
            }
            continue;
        }
        if let Some(quote) = in_string {
            out.push(c);
            if c == '\\' {
                // Keep the escaped character inside the literal.
                if let Some(next) = chars.next() {
                    out.push(next);
                }
            } else if c == quote {
                in_string = None;
            }
            continue;
        }
        match c {
            '"' | '\'' => {
                in_string = Some(c);
                out.push(c);
            }
            '/' if chars.peek() == Some(&'/') => break,
            '/' if chars.peek() == Some(&'*') => {
                chars.next();
                *in_block = true;
            }
            _ => out.push(c),
        }
    }
    out
}

/// Net `{`/`}` count on a comment-free line, ignoring literal contents.
fn brace_delta(code: &str) -> i32 {
    let mut delta = 0;
    let mut in_string: Option<char> = None;
    let mut escaped = false;
    for c in code.chars() {
        if let Some(quote) = in_string {
            if escaped {
                escaped = false;
            } else if c == '\\' {
                escaped = true;
            } else if c == quote {
                in_string = None;
            }
            continue;
        }
        match c {
            '"' | '\'' => in_string = Some(c),
            '{' => delta += 1,
            '}' => delta -= 1,
            _ => {}
        }
    }
    delta
}

/// Generate the getter for `field`, or an empty string when it is skipped.
pub fn getter(field: &Field) -> String {
    // Static state belongs to the class, not an instance; callers reach it
    // directly, so an instance getter would be misleading.
    if field.is_static {
        return String::new();
    }
    let prefix = if field.ty == "boolean" { "is" } else { "get" };
    format!(
        "public {} {}{}() {{\n    return {};\n}}",
        field.ty,
        prefix,
        capitalize(&field.name),
        field.name
    )
}

/// Generate the setter for `field`, or an empty string when it is skipped.
pub fn setter(field: &Field) -> String {
    // `static` has no instance to mutate and `final` cannot be reassigned.
    if field.is_static || field.is_final {
        return String::new();
    }
    format!(
        "public void set{}({} {}) {{\n    this.{} = {};\n}}",
        capitalize(&field.name),
        field.ty,
        field.name,
        field.name,
        field.name
    )
}

/// Generate every accessor for `fields`, getters first, joined by a blank line.
///
/// Every line is prefixed with `indent` so the snippet drops straight into a
/// class body; skipped accessors leave no trace.
pub fn generate(fields: &[Field], indent: &str) -> String {
    let mut blocks = Vec::new();
    for field in fields {
        for block in [getter(field), setter(field)] {
            if !block.is_empty() {
                blocks.push(block);
            }
        }
    }
    blocks
        .join("\n\n")
        .lines()
        .map(|line| {
            if line.is_empty() {
                String::new()
            } else {
                format!("{indent}{line}")
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// Insert `methods` after the class opening brace, indented one level deeper.
///
/// Returns `None` when no class declaration is found. Line endings of `text`
/// are preserved so mixed-style sources round-trip unchanged.
pub fn insert_into_class(text: &str, methods: &str) -> Option<String> {
    let lines: Vec<&str> = text.lines().collect();
    // The class header may wrap, so find `class` first and then the brace.
    let class_index = lines.iter().position(|line| line.contains("class"))?;
    let brace_index = lines[class_index..]
        .iter()
        .position(|line| line.contains('{'))?
        + class_index;
    let indent = format!("{}    ", leading_whitespace(lines[class_index]));
    let separator = if text.contains("\r\n") { "\r\n" } else { "\n" };

    let mut out: Vec<String> = lines[..=brace_index]
        .iter()
        .map(|line| line.to_string())
        .collect();
    for line in methods.lines() {
        if line.is_empty() {
            out.push(String::new());
        } else {
            out.push(format!("{indent}{line}"));
        }
    }
    out.extend(lines[brace_index + 1..].iter().map(|line| line.to_string()));

    let mut result = out.join(separator);
    // `lines()` drops the final terminator; put it back when the input had one.
    if text.ends_with('\n') {
        result.push_str(separator);
    }
    Some(result)
}

/// The indentation prefix of `line`.
fn leading_whitespace(line: &str) -> &str {
    &line[..line.len() - line.trim_start().len()]
}

/// Uppercase the first character, keeping the rest unchanged.
fn capitalize(name: &str) -> String {
    let mut chars = name.chars();
    match chars.next() {
        None => String::new(),
        Some(first) => first.to_uppercase().chain(chars).collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn field(name: &str, ty: &str) -> Field {
        Field {
            name: name.to_string(),
            ty: ty.to_string(),
            is_static: false,
            is_final: false,
        }
    }

    #[test]
    fn parses_two_fields() {
        let text = concat!(
            "public class Person {\n",
            "    private String name;\n",
            "    private int age;\n",
            "}\n",
        );
        let fields = parse_fields(text);
        assert_eq!(fields.len(), 2);
        assert_eq!(
            (fields[0].name.as_str(), fields[0].ty.as_str()),
            ("name", "String")
        );
        assert!(!fields[0].is_static && !fields[0].is_final);
        assert_eq!(
            (fields[1].name.as_str(), fields[1].ty.as_str()),
            ("age", "int")
        );
    }

    #[test]
    fn parses_static_final_with_initializer() {
        let text = "class Counters {\n    private static final int COUNT = 3;\n}\n";
        let fields = parse_fields(text);
        assert_eq!(fields.len(), 1);
        assert_eq!(fields[0].name, "COUNT");
        assert_eq!(fields[0].ty, "int");
        assert!(fields[0].is_static);
        assert!(fields[0].is_final);
    }

    #[test]
    fn skips_locals_comments_and_methods() {
        let text = concat!(
            "class Worker {\n",
            "    private int kept;\n",
            "    // private int commented;\n",
            "    /* private int hidden;\n",
            "       still hidden; */\n",
            "    void run() {\n",
            "        int local = 1;\n",
            "        for (int i = 0; i < local; i++) {\n",
            "            local += i;\n",
            "        }\n",
            "    }\n",
            "}\n",
        );
        let fields = parse_fields(text);
        assert_eq!(fields.len(), 1);
        assert_eq!(fields[0].name, "kept");
    }

    #[test]
    fn getter_capitalizes_and_boolean_uses_is() {
        assert_eq!(
            getter(&field("name", "String")),
            "public String getName() {\n    return name;\n}"
        );
        assert_eq!(
            getter(&field("enabled", "boolean")),
            "public boolean isEnabled() {\n    return enabled;\n}"
        );
    }

    #[test]
    fn setter_assigns_through_this() {
        assert_eq!(
            setter(&field("name", "String")),
            "public void setName(String name) {\n    this.name = name;\n}"
        );
    }

    #[test]
    fn static_getter_is_empty() {
        let counted = Field {
            is_static: true,
            ..field("COUNT", "int")
        };
        assert_eq!(getter(&counted), "");
    }

    #[test]
    fn final_setter_is_empty() {
        let fixed = Field {
            is_final: true,
            ..field("COUNT", "int")
        };
        assert_eq!(setter(&fixed), "");
    }

    #[test]
    fn generate_joins_and_indents_every_line() {
        let fields = vec![field("name", "String"), field("enabled", "boolean")];
        let expected = concat!(
            "    public String getName() {\n",
            "        return name;\n",
            "    }\n",
            "\n",
            "    public void setName(String name) {\n",
            "        this.name = name;\n",
            "    }\n",
            "\n",
            "    public boolean isEnabled() {\n",
            "        return enabled;\n",
            "    }\n",
            "\n",
            "    public void setEnabled(boolean enabled) {\n",
            "        this.enabled = enabled;\n",
            "    }",
        );
        assert_eq!(generate(&fields, "    "), expected);
    }

    #[test]
    fn inserts_after_class_opening_brace() {
        let text = "public class Demo {\n    private int x;\n}\n";
        let methods = "public int getX() {\n    return x;\n}";
        let expected = concat!(
            "public class Demo {\n",
            "    public int getX() {\n",
            "        return x;\n",
            "    }\n",
            "    private int x;\n",
            "}\n",
        );
        assert_eq!(insert_into_class(text, methods).as_deref(), Some(expected));
        assert_eq!(insert_into_class("int x;", methods), None);
    }

    #[test]
    fn boolean_field_round_trip() {
        let fields = parse_fields("class Flags {\n    private boolean enabled;\n}\n");
        assert_eq!(fields.len(), 1);
        assert_eq!(fields[0].ty, "boolean");
        assert_eq!(
            generate(&fields, ""),
            concat!(
                "public boolean isEnabled() {\n",
                "    return enabled;\n",
                "}\n",
                "\n",
                "public void setEnabled(boolean enabled) {\n",
                "    this.enabled = enabled;\n",
                "}",
            )
        );
    }
}
