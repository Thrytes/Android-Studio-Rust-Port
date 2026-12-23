//! Generate `toString` overrides for Kotlin and Java (parity catalog RS-496).
//!
//! Only *visible* fields may appear in the output: `selected` drops the fields a
//! user unchecked, `template` renders the marker text used to eyeball what is
//! visible, and `generate` emits the language-specific override. `contains_field`
//! lets callers assert that an excluded field never leaked into the generated
//! text.

/// Fields minus `excluded`, original order kept.
///
/// Duplicates are preserved on purpose: the dialog mirrors the field list the
/// user sees, so removing repeats here would hide a real list entry.
pub fn selected(fields: &[String], excluded: &[String]) -> Vec<String> {
    fields
        .iter()
        .filter(|field| !excluded.contains(field))
        .cloned()
        .collect()
}

/// `Foo(name=, count=)` marker text: every visible field rendered as `name=`.
///
/// The marker carries no values so the preview stays stable while values change
/// at runtime.
pub fn template(class: &str, fields: &[String]) -> String {
    let markers: Vec<String> = fields.iter().map(|field| format!("{}=", field)).collect();
    format!("{}({})", class, markers.join(", "))
}

/// `toString` override for `language` (`"kotlin"` or `"java"`).
///
/// Unknown languages fall back to Kotlin, the common Android source language.
pub fn generate(class: &str, fields: &[String], language: &str) -> String {
    if language.eq_ignore_ascii_case("java") {
        generate_java(class, fields)
    } else {
        generate_kotlin(class, fields)
    }
}

/// Whether `field` appears in `output` as a `field=` marker or a `$field` ref.
///
/// The exact markers are checked instead of the bare name so a field called
/// `name` does not count when only `username=` is present.
pub fn contains_field(output: &str, field: &str) -> bool {
    if field.is_empty() {
        return false;
    }
    output.contains(&format!("{}=", field)) || output.contains(&format!("${}", field))
}

/// One-line status: `toString with 2 field(s)`.
pub fn summary(fields: &[String]) -> String {
    format!("toString with {} field(s)", fields.len())
}

/// Kotlin override using string templates.
fn generate_kotlin(class: &str, fields: &[String]) -> String {
    let parts: Vec<String> = fields
        .iter()
        .map(|field| format!("{}={}", escape_kotlin(field), kotlin_ref(field)))
        .collect();
    format!(
        "override fun toString(): String = \"{}({})\"",
        escape_kotlin(class),
        parts.join(", ")
    )
}

/// Java override built by concatenation, the form older Android projects use.
fn generate_java(class: &str, fields: &[String]) -> String {
    let mut out = String::from("@Override public String toString() { return ");
    if fields.is_empty() {
        out.push_str(&format!("\"{}{{}}\"; }}", escape_java(class)));
        return out;
    }
    out.push('"');
    out.push_str(&escape_java(class));
    out.push('{');
    for (index, field) in fields.iter().enumerate() {
        // The first field shares the opening literal (`"Foo{name="`); later
        // fields start a new literal after the previous concatenation.
        if index > 0 {
            out.push_str(", ");
        }
        out.push_str(&escape_java(field));
        out.push_str("=\" + ");
        out.push_str(field);
        out.push_str(" + \"");
    }
    out.push_str("}\"; }");
    out
}

/// `$field` template reference. Field names are identifiers, so no escaping.
fn kotlin_ref(field: &str) -> String {
    format!("${}", field)
}

/// Escape free text for a Kotlin string literal.
///
/// Field names are identifiers and need no escaping, but the class name is
/// arbitrary user text and a literal `$` would otherwise start a template.
fn escape_kotlin(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for ch in text.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '$' => out.push_str("\\$"),
            other => out.push(other),
        }
    }
    out
}

/// Escape free text for a Java string literal.
fn escape_java(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for ch in text.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            other => out.push(other),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn strings(items: &[&str]) -> Vec<String> {
        items.iter().map(|item| item.to_string()).collect()
    }

    #[test]
    fn selected_excludes() {
        let fields = strings(&["name", "count", "secret"]);
        let excluded = strings(&["secret"]);
        assert_eq!(selected(&fields, &excluded), strings(&["name", "count"]));
    }

    #[test]
    fn selected_keeps_order() {
        let fields = strings(&["c", "a", "b"]);
        let excluded = strings(&["a"]);
        assert_eq!(selected(&fields, &excluded), strings(&["c", "b"]));
    }

    #[test]
    fn template_text() {
        assert_eq!(
            template("Foo", &strings(&["name", "count"])),
            "Foo(name=, count=)"
        );
        assert_eq!(template("Foo", &[]), "Foo()");
    }

    #[test]
    fn generate_kotlin() {
        assert_eq!(
            generate("Foo", &strings(&["name", "count"]), "kotlin"),
            r#"override fun toString(): String = "Foo(name=$name, count=$count)""#
        );
    }

    #[test]
    fn generate_java() {
        assert_eq!(
            generate("Foo", &strings(&["name", "count"]), "java"),
            r#"@Override public String toString() { return "Foo{name=" + name + ", count=" + count + "}"; }"#
        );
    }

    #[test]
    fn contains_field_true() {
        let output = generate("Foo", &strings(&["name", "count"]), "kotlin");
        assert!(contains_field(&output, "name"));
        assert!(contains_field(&output, "count"));
    }

    #[test]
    fn contains_field_false() {
        let output = generate("Foo", &strings(&["name"]), "java");
        assert!(!contains_field(&output, "count"));
        assert!(!contains_field(&output, ""));
    }

    #[test]
    fn excluded_field_never_appears() {
        let fields = strings(&["name", "count", "secret"]);
        let excluded = strings(&["secret"]);
        let visible = selected(&fields, &excluded);
        for language in ["kotlin", "java"] {
            let output = generate("Foo", &visible, language);
            assert!(!contains_field(&output, "secret"), "leaked in {language}");
            assert!(contains_field(&output, "name"));
            assert!(contains_field(&output, "count"));
        }
    }

    #[test]
    fn summary_text() {
        assert_eq!(
            summary(&strings(&["name", "count"])),
            "toString with 2 field(s)"
        );
    }

    #[test]
    fn empty_fields() {
        assert_eq!(summary(&[]), "toString with 0 field(s)");
        assert_eq!(
            generate("Foo", &[], "kotlin"),
            r#"override fun toString(): String = "Foo()""#
        );
        assert_eq!(
            generate("Foo", &[], "java"),
            r#"@Override public String toString() { return "Foo{}"; }"#
        );
    }
}
