//! Attributes panel for the visual layout editor.
//!
//! Each view tag exposes a small set of editable properties, values are shown
//! to the user (with `@string/...` references resolved), validated before they
//! are applied, and serialized back into XML source. Everything is std only so
//! the module can be compiled and tested on its own as a crate root.

/// One editable attribute row in the properties panel.
pub struct Property {
    pub name: &'static str,
    pub label: &'static str,
}

/// Local part of a namespaced XML name: `android.widget.TextView` -> `TextView`.
///
/// Android tags carry their namespace either with a colon (`android:TextView`)
/// or as a fully-qualified class name (`android.widget.TextView`), so both
/// prefixes are stripped from the right. A name without either is untouched.
fn local_name(name: &str) -> &str {
    let after_namespace = match name.rsplit_once(':') {
        Some((_, local)) => local,
        None => name,
    };
    match after_namespace.rsplit_once('.') {
        Some((_, local)) => local,
        None => after_namespace,
    }
}

/// Properties the panel offers for `tag`.
///
/// Every view gets `android:padding`; text views add `android:text` and
/// `LinearLayout` adds `android:orientation`. The local tag name is compared
/// case-sensitively, exactly like the XML element it comes from.
pub fn editable_for(tag: &str) -> Vec<Property> {
    let mut properties = vec![Property {
        name: "android:padding",
        label: "Padding",
    }];
    match local_name(tag) {
        "TextView" | "Button" | "EditText" => properties.push(Property {
            name: "android:text",
            label: "Text",
        }),
        "LinearLayout" => properties.push(Property {
            name: "android:orientation",
            label: "Orientation",
        }),
        _ => {}
    }
    properties
}

/// Human-readable form of an attribute value.
///
/// `@string/greeting` becomes `Hello (@string/greeting)` when the string table
/// knows it, so the user sees both the resolved text and the reference. Any
/// other value (plain text, dimensions, unknown references) is returned as is.
pub fn display_value(value: &str, strings: &[(String, String)]) -> String {
    let name = match value.strip_prefix("@string/") {
        Some(name) => name,
        None => return value.to_string(),
    };
    match strings.iter().find(|(key, _)| key == name) {
        Some((_, resolved)) => format!("{} ({})", resolved, value),
        None => value.to_string(),
    }
}

/// Check an attribute value before applying it.
///
/// `text` is free-form, `padding` must be a non-negative integer with an
/// optional `dp`/`dip`/`px`/`sp` suffix, and `orientation` must be `vertical`
/// or `horizontal` in any case. Unknown property names are accepted: the
/// panel is allowed to show attributes this milestone does not police yet.
pub fn validate(name: &str, value: &str) -> Result<(), String> {
    match local_name(name) {
        "padding" => {
            if is_valid_padding(value) {
                Ok(())
            } else {
                Err(format!(
                    "padding must be a non-negative integer with an optional dp, dip, px or sp suffix, got {:?}",
                    value
                ))
            }
        }
        "orientation" => {
            if value.eq_ignore_ascii_case("vertical") || value.eq_ignore_ascii_case("horizontal") {
                Ok(())
            } else {
                Err(format!(
                    "orientation must be vertical or horizontal, got {:?}",
                    value
                ))
            }
        }
        // `text` and anything unknown: no restriction.
        _ => Ok(()),
    }
}

/// Whether `value` is digits plus an optional dimension suffix.
///
/// The numeric part is checked byte-wise for ASCII digits, so an empty part
/// (`dp`), a sign (`-1dp`) or a fraction (`8.5dp`) is rejected without ever
/// indexing into the string.
fn is_valid_padding(value: &str) -> bool {
    let number = if let Some(rest) = value.strip_suffix("dip") {
        rest
    } else if let Some(rest) = value.strip_suffix("dp") {
        rest
    } else if let Some(rest) = value.strip_suffix("px") {
        rest
    } else if let Some(rest) = value.strip_suffix("sp") {
        rest
    } else {
        value
    };
    !number.is_empty() && number.bytes().all(|byte| byte.is_ascii_digit())
}

/// Serialize an attribute as XML source: `android:padding="8dp"`.
///
/// Orientation is stored lowercase because the editor normalizes accepted
/// values; everything else is kept verbatim apart from XML escaping.
pub fn to_source(name: &str, value: &str) -> String {
    let normalized;
    let value = if local_name(name) == "orientation" {
        normalized = value.to_ascii_lowercase();
        normalized.as_str()
    } else {
        value
    };
    let mut out = String::with_capacity(name.len() + value.len() + 4);
    out.push_str(name);
    out.push_str("=\"");
    escape_xml_into(value, &mut out);
    out.push('"');
    out
}

/// Append `value` with the four XML text/attribute escapes applied.
fn escape_xml_into(value: &str, out: &mut String) {
    for character in value.chars() {
        match character {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            other => out.push(other),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(tag: &str) -> Vec<&'static str> {
        editable_for(tag).into_iter().map(|p| p.name).collect()
    }

    #[test]
    fn padding_for_every_view() {
        assert_eq!(names("View"), vec!["android:padding"]);
        assert_eq!(names("ImageView"), vec!["android:padding"]);
        assert_eq!(names("com.example.CustomView"), vec!["android:padding"]);
    }

    #[test]
    fn text_for_text_views_only() {
        assert_eq!(names("TextView"), vec!["android:padding", "android:text"]);
        assert_eq!(names("Button"), vec!["android:padding", "android:text"]);
        assert_eq!(names("EditText"), vec!["android:padding", "android:text"]);
        assert!(!names("ImageView").contains(&"android:text"));
    }

    #[test]
    fn orientation_for_linear_layout_only() {
        assert_eq!(
            names("LinearLayout"),
            vec!["android:padding", "android:orientation"]
        );
        assert_eq!(
            names("android.widget.LinearLayout"),
            vec!["android:padding", "android:orientation"]
        );
        assert!(!names("RelativeLayout").contains(&"android:orientation"));
    }

    #[test]
    fn namespaced_tag_uses_local_name_case_sensitively() {
        assert_eq!(
            names("android.widget.TextView"),
            vec!["android:padding", "android:text"]
        );
        // Local name comparison is case-sensitive: these are not TextView.
        assert_eq!(names("textview"), vec!["android:padding"]);
        assert_eq!(names("android.widget.TEXTVIEW"), vec!["android:padding"]);
    }

    #[test]
    fn display_value_resolves_known_string_reference() {
        let strings = vec![("greeting".to_string(), "Hello".to_string())];
        assert_eq!(
            display_value("@string/greeting", &strings),
            "Hello (@string/greeting)"
        );
    }

    #[test]
    fn display_value_keeps_unknown_reference() {
        let strings = vec![("greeting".to_string(), "Hello".to_string())];
        assert_eq!(display_value("@string/missing", &strings), "@string/missing");
        assert_eq!(display_value("@string/", &strings), "@string/");
        assert_eq!(display_value("@string/greeting", &[]), "@string/greeting");
    }

    #[test]
    fn display_value_leaves_plain_values_alone() {
        let strings = vec![("greeting".to_string(), "Hello".to_string())];
        assert_eq!(display_value("8dp", &strings), "8dp");
        assert_eq!(display_value("Hello", &strings), "Hello");
        assert_eq!(display_value("", &strings), "");
    }

    #[test]
    fn validate_padding_accepts_non_negative_dimensions() {
        for value in ["0", "7", "0dp", "8dp", "16dip", "24px", "12sp", "007dp"] {
            assert_eq!(validate("android:padding", value), Ok(()), "{value}");
        }
    }

    #[test]
    fn validate_padding_rejects_bad_dimensions() {
        for value in ["", "-1dp", "dp", "8pt", "8.5dp", "8 dp", "+8dp", "dp8"] {
            assert!(validate("android:padding", value).is_err(), "{value}");
        }
    }

    #[test]
    fn validate_orientation_accepts_vertical_and_horizontal_any_case() {
        for value in ["vertical", "horizontal", "VERTICAL", "Horizontal"] {
            assert_eq!(validate("android:orientation", value), Ok(()), "{value}");
        }
        for value in ["", "diagonal", "vertically"] {
            assert!(validate("android:orientation", value).is_err(), "{value}");
        }
    }

    #[test]
    fn validate_text_is_free_and_unknown_names_are_accepted() {
        assert_eq!(validate("android:text", "anything at all"), Ok(()));
        assert_eq!(validate("android:text", ""), Ok(()));
        assert_eq!(validate("android:gravity", "not-checked"), Ok(()));
        assert_eq!(validate("padding", "8dp"), Ok(()));
    }

    #[test]
    fn to_source_quotes_and_escapes_xml() {
        assert_eq!(
            to_source("android:padding", "8dp"),
            "android:padding=\"8dp\""
        );
        assert_eq!(
            to_source("android:text", "a & b < c > d \"e\""),
            "android:text=\"a &amp; b &lt; c &gt; d &quot;e&quot;\""
        );
        assert_eq!(to_source("android:text", ""), "android:text=\"\"");
    }

    #[test]
    fn to_source_stores_orientation_lowercase() {
        assert_eq!(
            to_source("android:orientation", "VERTICAL"),
            "android:orientation=\"vertical\""
        );
        assert_eq!(
            to_source("android:orientation", "Horizontal"),
            "android:orientation=\"horizontal\""
        );
    }
}
