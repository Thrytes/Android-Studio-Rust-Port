//! Generate a constructor from selected fields (parity catalog RS-488).
//!
//! The action is deliberately syntax-light: it reads declaration lines, keeps
//! the final fields the user selected, and emits either a Java constructor that
//! assigns them or a Kotlin primary constructor that declares them as
//! properties. `verify` re-reads the generated text so a field the constructor
//! forgot is caught before the edit is applied.

/// One field declaration read from source text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Field {
    pub name: String,
    pub ty: String,
    pub is_final: bool,
}

/// Parse field declarations from `text`, in declaration order.
///
/// Understands Java lines such as `private final String name;` and Kotlin
/// property lines such as `val name: String`.
pub fn parse_fields(text: &str) -> Vec<Field> {
    text.lines().filter_map(parse_line).collect()
}

/// Keep only final fields whose names are in `names`.
///
/// The result follows declaration order, not the order of `names`, so the
/// generated constructor mirrors the class layout the user is looking at.
pub fn select(fields: &[Field], names: &[String]) -> Vec<Field> {
    fields
        .iter()
        .filter(|field| field.is_final && names.iter().any(|name| name == &field.name))
        .cloned()
        .collect()
}

/// Generate a constructor for `class` from `fields`.
///
/// `language` is matched case-insensitively: `kotlin` emits a primary
/// constructor, anything else emits Java.
pub fn generate(class: &str, fields: &[Field], language: &str) -> String {
    if language.eq_ignore_ascii_case("kotlin") {
        generate_kotlin(class, fields)
    } else {
        generate_java(class, fields)
    }
}

/// Names of `fields` that `constructor` does not initialize.
///
/// Java assignments (`this.name = name`) and Kotlin properties (`val name`)
/// both count as initialization.
pub fn verify(constructor: &str, fields: &[Field]) -> Vec<String> {
    fields
        .iter()
        .filter(|field| !initializes(constructor, &field.name))
        .map(|field| field.name.clone())
        .collect()
}

/// One-line count of the fields `constructor` initializes.
pub fn summary(constructor: &str) -> String {
    let mut names: Vec<String> = Vec::new();

    // Java side: every `this.<name> =` assignment initializes one field.
    let compact: String = constructor
        .chars()
        .filter(|c| !c.is_whitespace())
        .collect();
    let mut from = 0;
    while let Some(relative) = compact[from..].find("this.") {
        let start = from + relative + "this.".len();
        let name: String = compact[start..]
            .chars()
            .take_while(|c| is_ident_char(*c))
            .collect();
        if !name.is_empty()
            && compact[start + name.len()..].starts_with('=')
            && !names.contains(&name)
        {
            names.push(name);
        }
        from = start;
    }

    // Kotlin side: `val name` / `var name` declares one property.
    for pair in property_tokens(constructor).windows(2) {
        if matches!(pair[0], "val" | "var") {
            let name = pair[1].trim_end_matches(':');
            if is_ident(name) && !names.iter().any(|seen| seen == name) {
                names.push(name.to_string());
            }
        }
    }

    format!("{} field(s) initialized", names.len())
}

/// Parse one declaration line, or `None` when the line is not a field.
fn parse_line(line: &str) -> Option<Field> {
    // A trailing comment is not part of the declaration.
    let code = line.split("//").next().unwrap_or("").trim();
    if code.is_empty() || code.starts_with('*') || code.starts_with("/*") {
        return None;
    }
    // Java has no `val`/`var` keyword, so seeing one selects the Kotlin
    // grammar unambiguously.
    let kotlin = code
        .split_whitespace()
        .any(|token| token == "val" || token == "var");
    if kotlin {
        parse_kotlin(code)
    } else {
        parse_java(code)
    }
}

/// Parse a Kotlin `val`/`var` property declaration.
fn parse_kotlin(code: &str) -> Option<Field> {
    let tokens: Vec<&str> = code.split_whitespace().collect();
    let at = tokens
        .iter()
        .position(|token| *token == "val" || *token == "var")?;
    // `val` is immutable and therefore final; `var` is not.
    let is_final = tokens[at] == "val";

    // Join the remainder so `name: Map<String, Int>` keeps its type together,
    // then cut at an initializer or at a second property on the same line.
    let mut after = tokens[at + 1..].join(" ");
    for marker in [" val ", " var "] {
        if let Some(position) = after.find(marker) {
            after.truncate(position);
        }
    }
    let declaration = after.split('=').next().unwrap_or("").trim();
    let (name, ty) = declaration.split_once(':')?;
    let name = name.trim().to_string();
    let ty = ty.trim().trim_end_matches(',').trim().to_string();
    if !is_ident(&name) || ty.is_empty() {
        return None;
    }
    Some(Field {
        name,
        ty,
        is_final,
    })
}

/// Parse a Java field declaration such as `private final String name;`.
fn parse_java(code: &str) -> Option<Field> {
    let code = code.trim().trim_end_matches(';').trim();
    // Methods and constructors contain parentheses; they are not fields.
    if code.contains('(') {
        return None;
    }
    let declaration = code.split('=').next().unwrap_or("").trim();
    let tokens: Vec<&str> = declaration.split_whitespace().collect();
    if tokens.len() < 2 {
        return None;
    }
    // Skip type declarations that happen to look like `public class Foo`.
    if tokens.iter().any(|token| {
        matches!(*token, "class" | "interface" | "enum")
            || *token == "package"
            || *token == "import"
    }) {
        return None;
    }
    let name = tokens[tokens.len() - 1].trim_end_matches("[]").to_string();
    let ty = tokens[tokens.len() - 2].to_string();
    if !is_ident(&name) || ty.is_empty() {
        return None;
    }
    let is_final = tokens[..tokens.len() - 2]
        .iter()
        .any(|token| *token == "final");
    Some(Field {
        name,
        ty,
        is_final,
    })
}

/// Emit a Java constructor that assigns each field.
fn generate_java(class: &str, fields: &[Field]) -> String {
    if fields.is_empty() {
        return format!("public {}() {{}}", class);
    }
    let params: Vec<String> = fields
        .iter()
        .map(|field| format!("{} {}", field.ty, field.name))
        .collect();
    let assignments: Vec<String> = fields
        .iter()
        .map(|field| format!("this.{} = {};", field.name, field.name))
        .collect();
    format!(
        "public {}({}) {{ {} }}",
        class,
        params.join(", "),
        assignments.join(" ")
    )
}

/// Emit a Kotlin primary constructor that declares each field as a property.
fn generate_kotlin(class: &str, fields: &[Field]) -> String {
    let params: Vec<String> = fields
        .iter()
        .map(|field| {
            let keyword = if field.is_final { "val" } else { "var" };
            format!("private {} {}: {}", keyword, field.name, field.ty)
        })
        .collect();
    format!("class {}({})", class, params.join(", "))
}

/// Whether `constructor` initializes the field called `name`.
fn initializes(constructor: &str, name: &str) -> bool {
    let compact: String = constructor
        .chars()
        .filter(|c| !c.is_whitespace())
        .collect();
    let needle = format!("this.{name}=");
    let mut from = 0;
    while let Some(relative) = compact[from..].find(&needle) {
        // The assigned value must be the parameter itself: `this.x = x2` does
        // not initialize `x`.
        let value_at = from + relative + needle.len();
        let value = &compact[value_at..];
        if let Some(stripped) = value.strip_prefix(name) {
            let after = stripped.chars().next();
            if after.is_none_or(|c| !is_ident_char(c)) {
                return true;
            }
        }
        from = value_at;
    }
    property_tokens(constructor).windows(2).any(|pair| {
        matches!(pair[0], "val" | "var") && pair[1].trim_end_matches(':') == name
    })
}

/// Split text into tokens that expose Kotlin property declarations.
fn property_tokens(text: &str) -> Vec<&str> {
    text.split(|c: char| c.is_whitespace() || c == '(' || c == ')' || c == ',')
        .filter(|token| !token.is_empty())
        .collect()
}

fn is_ident_start(c: char) -> bool {
    c.is_alphabetic() || c == '_' || c == '$'
}

fn is_ident_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_' || c == '$'
}

fn is_ident(text: &str) -> bool {
    let mut chars = text.chars();
    match chars.next() {
        Some(first) => is_ident_start(first) && chars.all(is_ident_char),
        None => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn java_fields() -> Vec<Field> {
        vec![
            Field {
                name: "name".to_string(),
                ty: "String".to_string(),
                is_final: true,
            },
            Field {
                name: "count".to_string(),
                ty: "int".to_string(),
                is_final: true,
            },
        ]
    }

    fn kotlin_fields() -> Vec<Field> {
        vec![
            Field {
                name: "name".to_string(),
                ty: "String".to_string(),
                is_final: true,
            },
            Field {
                name: "count".to_string(),
                ty: "Int".to_string(),
                is_final: true,
            },
        ]
    }

    #[test]
    fn parse_java_fields() {
        let source = "public class Foo {\n    private final String name;\n    final int count = 0;\n}";
        let fields = parse_fields(source);
        assert_eq!(fields.len(), 2);
        assert_eq!(
            fields[0],
            Field {
                name: "name".to_string(),
                ty: "String".to_string(),
                is_final: true,
            }
        );
        assert_eq!(
            fields[1],
            Field {
                name: "count".to_string(),
                ty: "int".to_string(),
                is_final: true,
            }
        );
    }

    #[test]
    fn parse_kotlin_fields() {
        let source = "class Foo(\n    private val name: String,\n    var count: Int\n)";
        let fields = parse_fields(source);
        assert_eq!(fields.len(), 2);
        assert_eq!(fields[0].name, "name");
        assert_eq!(fields[0].ty, "String");
        assert!(fields[0].is_final);
        assert_eq!(fields[1].name, "count");
        assert_eq!(fields[1].ty, "Int");
    }

    #[test]
    fn final_flag() {
        let fields = parse_fields(
            "private final String kept;\nString mutable;\nval k: Int\nvar m: Int",
        );
        let flags: Vec<bool> = fields.iter().map(|field| field.is_final).collect();
        assert_eq!(flags, vec![true, false, true, false]);
    }

    #[test]
    fn select_filters_non_final() {
        let fields = vec![
            Field {
                name: "a".to_string(),
                ty: "int".to_string(),
                is_final: true,
            },
            Field {
                name: "b".to_string(),
                ty: "int".to_string(),
                is_final: false,
            },
            Field {
                name: "c".to_string(),
                ty: "int".to_string(),
                is_final: true,
            },
        ];
        let names = vec!["a".to_string(), "b".to_string(), "c".to_string()];
        let selected = select(&fields, &names);
        let picked: Vec<&str> = selected.iter().map(|field| field.name.as_str()).collect();
        assert_eq!(picked, vec!["a", "c"]);
    }

    #[test]
    fn select_keeps_order() {
        let fields = vec![
            Field {
                name: "a".to_string(),
                ty: "int".to_string(),
                is_final: true,
            },
            Field {
                name: "b".to_string(),
                ty: "int".to_string(),
                is_final: true,
            },
            Field {
                name: "c".to_string(),
                ty: "int".to_string(),
                is_final: true,
            },
        ];
        // Requested out of order; declaration order must win.
        let names = vec!["c".to_string(), "a".to_string()];
        let selected = select(&fields, &names);
        let picked: Vec<&str> = selected.iter().map(|field| field.name.as_str()).collect();
        assert_eq!(picked, vec!["a", "c"]);
    }

    #[test]
    fn generate_java() {
        let constructor = generate("Foo", &java_fields(), "java");
        assert_eq!(
            constructor,
            "public Foo(String name, int count) { this.name = name; this.count = count; }"
        );
    }

    #[test]
    fn generate_kotlin() {
        let constructor = generate("Foo", &kotlin_fields(), "kotlin");
        assert_eq!(
            constructor,
            "class Foo(private val name: String, private val count: Int)"
        );
    }

    #[test]
    fn verify_missing() {
        let missing = verify("public Foo(String name) { this.name = name; }", &java_fields());
        assert_eq!(missing, vec!["count"]);
        // A different value with the same prefix does not initialize the field.
        let wrong = verify("public Foo(String name) { this.name = name2; }", &java_fields());
        assert_eq!(wrong, vec!["name", "count"]);
    }

    #[test]
    fn verify_ok() {
        let java = generate("Foo", &java_fields(), "java");
        assert!(verify(&java, &java_fields()).is_empty());
        let kotlin = generate("Foo", &kotlin_fields(), "kotlin");
        assert!(verify(&kotlin, &kotlin_fields()).is_empty());
    }

    #[test]
    fn summary_counts_initialized_fields() {
        let java = "public Foo(String name, int count) { this.name = name; this.count = count; }";
        assert_eq!(summary(java), "2 field(s) initialized");
        let kotlin = "class Foo(private val name: String, private val count: Int)";
        assert_eq!(summary(kotlin), "2 field(s) initialized");
        assert_eq!(summary("public Foo() {}"), "0 field(s) initialized");
    }
}
