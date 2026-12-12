//! Generate `equals` and `hashCode` overrides (parity catalog RS-486).
//!
//! Generation works from field names alone: `equals` compares every selected
//! field through `equals`, and `hashCode` folds the same fields into a 31-based
//! chain. Deriving both from one selection is what keeps the pair consistent.
//! `verify` rebuilds the chain from concrete values, so equal selected fields
//! must produce identical text and a changed selected field must not.

/// Nested `equals` body for `fields`.
///
/// Each comparison is `this.<field>.equals(other.<field>)`, wrapped in the
/// next field's `if`, so any mismatch falls through to a final `false`. Field
/// types are not part of the selection, so every field is compared with
/// `equals`: that is the only comparison that is correct for object fields.
///
/// With at least one field, a non-empty `class` narrows the parameter first
/// (`Class that = (Class) other;`), which Java needs before field access.
/// Kotlin smart-casts after its `is` check, so `generate` passes an empty
/// `class` there and the body reads `other` directly.
pub fn equals_body(class: &str, fields: &[String]) -> String {
    let narrowed = !class.is_empty() && !fields.is_empty();
    let other = if narrowed { "that" } else { "other" };

    // Build inside-out: the innermost comparison returns true and every
    // enclosing if falls through to the shared false.
    let mut body = String::from("return true;");
    for field in fields.iter().rev() {
        body = format!(
            "if (this.{field}.equals({other}.{field})) {{\n{}\n}}",
            indent(&body, 4)
        );
    }
    if !fields.is_empty() {
        body.push_str("\nreturn false;");
    }

    if narrowed {
        format!("{class} that = ({class}) other;\n{body}")
    } else {
        body
    }
}

/// 31-based `hashCode` body for `fields`.
///
/// `result` starts at 1 so an empty selection still has a stable hash, and
/// each field folds in with the multiplier Java's `String.hashCode` uses.
pub fn hash_body(fields: &[String]) -> String {
    let mut lines = vec!["var result = 1;".to_string()];
    for field in fields {
        lines.push(format!("result = 31 * result + {field}.hashCode();"));
    }
    lines.push("return result;".to_string());
    lines.join("\n")
}

/// Complete Kotlin or Java overrides for `fields`.
///
/// `language` is matched case-insensitively: `kotlin` emits `override`
/// members, anything else emits Java with `@Override`. Bodies are indented one
/// level (4 spaces) inside each method.
pub fn generate(class: &str, fields: &[String], language: &str) -> String {
    let kotlin = language.eq_ignore_ascii_case("kotlin");
    let mut methods = Vec::new();

    if kotlin {
        let mut equals = vec![
            "override fun equals(other: Any?): Boolean {".to_string(),
            "    if (this === other) return true".to_string(),
            format!("    if (other !is {class}) return false"),
            String::new(),
        ];
        push_body(&mut equals, &equals_body("", fields), true);
        equals.push("}".to_string());
        methods.push(equals.join("\n"));

        let mut hash = vec!["override fun hashCode(): Int {".to_string()];
        push_body(&mut hash, &hash_body(fields), true);
        hash.push("}".to_string());
        methods.push(hash.join("\n"));
    } else {
        let mut equals = vec![
            "@Override".to_string(),
            "public boolean equals(Object other) {".to_string(),
            "    if (this == other) return true;".to_string(),
            format!("    if (!(other instanceof {class})) return false;"),
            String::new(),
        ];
        push_body(&mut equals, &equals_body(class, fields), false);
        equals.push("}".to_string());
        methods.push(equals.join("\n"));

        let mut hash = vec![
            "@Override".to_string(),
            "public int hashCode() {".to_string(),
        ];
        push_body(&mut hash, &hash_body(fields), false);
        hash.push("}".to_string());
        methods.push(hash.join("\n"));
    }

    methods.join("\n\n")
}

/// Whether `a` and `b` hash identically over `fields`.
///
/// The chain text carries each selected value, so equal selected fields give
/// identical text and any changed selected field changes it. A field absent
/// from an object is distinct from a field with an empty value.
pub fn verify(fields: &[String], a: &[(String, String)], b: &[(String, String)]) -> bool {
    hash_chain(fields, a) == hash_chain(fields, b)
}

/// One-line description of the generated pair.
pub fn summary(fields: &[String]) -> String {
    let names = fields.join(", ");
    if fields.is_empty() {
        "equals/hashCode for 0 field(s):".to_string()
    } else {
        format!("equals/hashCode for {} field(s): {names}", fields.len())
    }
}

/// Text of the 31-based chain for one object, with values kept as evidence.
fn hash_chain(fields: &[String], object: &[(String, String)]) -> String {
    let mut chain = String::from("1");
    for field in fields {
        let value = value_of(object, field);
        chain = format!("31 * ({chain}) + {field}.hashCode() /* {field}={value:?} */");
    }
    chain
}

/// Value of `field` in `object`, or `None` when the field is absent.
fn value_of<'a>(object: &'a [(String, String)], field: &str) -> Option<&'a str> {
    object
        .iter()
        .find(|(name, _)| name == field)
        .map(|(_, value)| value.as_str())
}

/// Append `body` to `lines`, indented one level.
///
/// The bodies always carry Java semicolons so one text serves both languages;
/// Kotlin treats them as optional, so generated Kotlin drops them.
fn push_body(lines: &mut Vec<String>, body: &str, kotlin: bool) {
    for line in body.lines() {
        let line = if kotlin {
            line.strip_suffix(';').unwrap_or(line)
        } else {
            line
        };
        lines.push(format!("    {line}"));
    }
}

/// Prefix every non-empty line of `text` with `spaces` spaces.
fn indent(text: &str, spaces: usize) -> String {
    let pad = " ".repeat(spaces);
    text.lines()
        .map(|line| {
            if line.is_empty() {
                String::new()
            } else {
                format!("{pad}{line}")
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(list: &[&str]) -> Vec<String> {
        list.iter().map(|name| name.to_string()).collect()
    }

    fn object(pairs: &[(&str, &str)]) -> Vec<(String, String)> {
        pairs
            .iter()
            .map(|(name, value)| (name.to_string(), value.to_string()))
            .collect()
    }

    #[test]
    fn equals_body_two_fields() {
        assert_eq!(
            equals_body("Person", &names(&["id", "name"])),
            concat!(
                "Person that = (Person) other;\n",
                "if (this.id.equals(that.id)) {\n",
                "    if (this.name.equals(that.name)) {\n",
                "        return true;\n",
                "    }\n",
                "}\n",
                "return false;",
            )
        );
    }

    #[test]
    fn hash_body_two_fields() {
        assert_eq!(
            hash_body(&names(&["id", "name"])),
            concat!(
                "var result = 1;\n",
                "result = 31 * result + id.hashCode();\n",
                "result = 31 * result + name.hashCode();\n",
                "return result;",
            )
        );
    }

    #[test]
    fn generate_kotlin() {
        assert_eq!(
            generate("Person", &names(&["id", "name"]), "kotlin"),
            concat!(
                "override fun equals(other: Any?): Boolean {\n",
                "    if (this === other) return true\n",
                "    if (other !is Person) return false\n",
                "\n",
                "    if (this.id.equals(other.id)) {\n",
                "        if (this.name.equals(other.name)) {\n",
                "            return true\n",
                "        }\n",
                "    }\n",
                "    return false\n",
                "}\n",
                "\n",
                "override fun hashCode(): Int {\n",
                "    var result = 1\n",
                "    result = 31 * result + id.hashCode()\n",
                "    result = 31 * result + name.hashCode()\n",
                "    return result\n",
                "}",
            )
        );
    }

    #[test]
    fn generate_java() {
        assert_eq!(
            generate("Person", &names(&["id", "name"]), "java"),
            concat!(
                "@Override\n",
                "public boolean equals(Object other) {\n",
                "    if (this == other) return true;\n",
                "    if (!(other instanceof Person)) return false;\n",
                "\n",
                "    Person that = (Person) other;\n",
                "    if (this.id.equals(that.id)) {\n",
                "        if (this.name.equals(that.name)) {\n",
                "            return true;\n",
                "        }\n",
                "    }\n",
                "    return false;\n",
                "}\n",
                "\n",
                "@Override\n",
                "public int hashCode() {\n",
                "    var result = 1;\n",
                "    result = 31 * result + id.hashCode();\n",
                "    result = 31 * result + name.hashCode();\n",
                "    return result;\n",
                "}",
            )
        );
    }

    #[test]
    fn verify_equal_objects_hash_equally() {
        let fields = names(&["id", "name"]);
        let a = object(&[("id", "1"), ("name", "Ann")]);
        let b = object(&[("id", "1"), ("name", "Ann")]);
        assert!(verify(&fields, &a, &b));
    }

    #[test]
    fn verify_different_selected_field_fails() {
        let fields = names(&["id", "name"]);
        let a = object(&[("id", "1"), ("name", "Ann")]);
        let b = object(&[("id", "2"), ("name", "Ann")]);
        assert!(!verify(&fields, &a, &b));
    }

    #[test]
    fn verify_unselected_difference_is_ignored() {
        let fields = names(&["id", "name"]);
        let a = object(&[("id", "1"), ("name", "Ann"), ("age", "20")]);
        let b = object(&[("id", "1"), ("name", "Ann"), ("age", "99")]);
        assert!(verify(&fields, &a, &b));
    }

    #[test]
    fn summary_lists_the_selection() {
        assert_eq!(
            summary(&names(&["id", "name"])),
            "equals/hashCode for 2 field(s): id, name"
        );
        assert_eq!(
            summary(&names(&["id"])),
            "equals/hashCode for 1 field(s): id"
        );
    }

    #[test]
    fn empty_fields_are_vacuous() {
        let none: Vec<String> = Vec::new();
        assert_eq!(equals_body("Person", &none), "return true;");
        assert_eq!(hash_body(&none), "var result = 1;\nreturn result;");
        assert_eq!(summary(&none), "equals/hashCode for 0 field(s):");
        assert!(verify(&none, &[], &[]));
    }
}
