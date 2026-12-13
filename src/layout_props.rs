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

/// Type of an attribute value in the properties panel.
///
/// The panel uses it to pick the right editor widget, to validate what the
/// user typed and to narrow resource references down to the ones that fit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ValueType {
    /// A size such as `12dp` or `@dimen/padding`.
    Dimension,
    /// A color such as `#336699` or `@color/brand`.
    Color,
    /// A resource reference such as `@+id/title`.
    Reference,
    /// Free-form text, possibly a `@string/...` reference.
    Text,
    /// One of a fixed set of values.
    Enum(Vec<String>),
    /// `true` or `false`.
    Bool,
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
    let mut properties = vec![
        Property {
            name: "android:id",
            label: "Id",
        },
        Property {
            name: "android:layout_width",
            label: "Width",
        },
        Property {
            name: "android:layout_height",
            label: "Height",
        },
        Property {
            name: "android:padding",
            label: "Padding",
        },
        Property {
            name: "android:layout_margin",
            label: "Margin",
        },
    ];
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

/// Typed attributes the inspector offers for `tag`.
///
/// The shared rows (id, size, padding, margin, text color and visibility) are
/// present for every view; text views add `android:text` and `LinearLayout`
/// adds `android:orientation`, matching [`editable_for`]. The tag is compared
/// by its local name, case-sensitively.
pub fn typed_for(tag: &str) -> Vec<(String, ValueType)> {
    let mut typed = vec![
        ("android:id".to_string(), ValueType::Reference),
        ("android:layout_width".to_string(), ValueType::Dimension),
        ("android:layout_height".to_string(), ValueType::Dimension),
        ("android:padding".to_string(), ValueType::Dimension),
        ("android:layout_margin".to_string(), ValueType::Dimension),
        ("android:textColor".to_string(), ValueType::Color),
        (
            "android:visibility".to_string(),
            ValueType::Enum(vec![
                "visible".to_string(),
                "invisible".to_string(),
                "gone".to_string(),
            ]),
        ),
    ];
    match local_name(tag) {
        "TextView" | "Button" | "EditText" => {
            typed.push(("android:text".to_string(), ValueType::Text))
        }
        "LinearLayout" => typed.push((
            "android:orientation".to_string(),
            ValueType::Enum(vec!["vertical".to_string(), "horizontal".to_string()]),
        )),
        _ => {}
    }
    typed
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
        "id" => {
            let bare = value
                .strip_prefix("@+id/")
                .or_else(|| value.strip_prefix("@id/"))
                .unwrap_or(value);
            let mut chars = bare.chars();
            let valid = matches!(chars.next(), Some(first) if first.is_ascii_alphabetic() || first == '_')
                && chars.all(|c| c.is_ascii_alphanumeric() || c == '_');
            if valid {
                Ok(())
            } else {
                Err(format!(
                    "id must be a Java identifier, optionally prefixed with @+id/, got {value:?}"
                ))
            }
        }
        "layout_width" | "layout_height" => {
            if matches!(value, "wrap_content" | "match_parent" | "fill_parent")
                || is_valid_padding(value)
            {
                Ok(())
            } else {
                Err(format!(
                    "size must be wrap_content, match_parent or a non-negative dimension, got {value:?}"
                ))
            }
        }
        "padding" | "layout_margin" => {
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

/// Check `value` against the declared [`ValueType`] of an attribute.
///
/// Dimensions accept the same shapes as [`validate`] (digits with an optional
/// `dp`/`dip`/`px`/`sp` suffix), the `wrap_content`/`match_parent` keywords for
/// sizes and `@dimen/...` references. Colors accept `#RGB`, `#ARGB`,
/// `#RRGGBB`, `#AARRGGBB` and `@color/...` references. Enum values must be one
/// of the listed options, booleans are exactly `true` or `false`, text is free
/// form and references must look like `@type/name` (ids keep the
/// bare-identifier form [`validate`] allows).
pub fn validate_typed(name: &str, value: &str, ty: &ValueType) -> Result<(), String> {
    match ty {
        ValueType::Text => Ok(()),
        ValueType::Bool => {
            if matches!(value, "true" | "false") {
                Ok(())
            } else {
                Err(format!("boolean must be true or false, got {value:?}"))
            }
        }
        ValueType::Enum(options) => {
            if options.iter().any(|option| option == value) {
                Ok(())
            } else {
                Err(format!(
                    "value must be one of {}, got {value:?}",
                    options.join(", ")
                ))
            }
        }
        ValueType::Dimension => {
            if matches!(local_name(name), "layout_width" | "layout_height")
                && matches!(value, "wrap_content" | "match_parent" | "fill_parent")
            {
                return Ok(());
            }
            if is_valid_padding(value) || is_resource_reference(value, "dimen") {
                Ok(())
            } else {
                Err(format!(
                    "dimension must be a non-negative number with an optional dp, dip, px or sp suffix or a @dimen/ reference, got {value:?}"
                ))
            }
        }
        ValueType::Color => {
            if is_valid_color(value) || is_resource_reference(value, "color") {
                Ok(())
            } else {
                Err(format!(
                    "color must be #RGB, #ARGB, #RRGGBB, #AARRGGBB or a @color/ reference, got {value:?}"
                ))
            }
        }
        ValueType::Reference => {
            if local_name(name) == "id" {
                validate(name, value)
            } else if is_any_reference(value) {
                Ok(())
            } else {
                Err(format!("reference must look like @type/name, got {value:?}"))
            }
        }
    }
}

/// Resource references from `available` that fit `ty`, keeping their order.
///
/// Colors are offered `@color/...` entries and dimensions `@dimen/...`;
/// references accept any `@...` entry and text accepts `@string/...`. Enum and
/// boolean attributes have no resource choices.
pub fn resource_choices(ty: &ValueType, available: &[String]) -> Vec<String> {
    let prefix = match ty {
        ValueType::Color => "@color/",
        ValueType::Dimension => "@dimen/",
        ValueType::Reference => "@",
        ValueType::Text => "@string/",
        ValueType::Enum(_) | ValueType::Bool => return Vec::new(),
    };
    available
        .iter()
        .filter(|value| value.starts_with(prefix))
        .cloned()
        .collect()
}

/// The edit to undo, counted from the newest entry.
///
/// `history` records applied source changes in order as `(before, after)`
/// pairs; `index` is `0` for the most recent change, `1` for the one before it
/// and so on. Returns the pair to revert, or `None` once `index` is past the
/// oldest entry.
pub fn undo_edit(history: &[(String, String)], index: usize) -> Option<(String, String)> {
    // Count from the end without `len() - index`, which would underflow for
    // an out-of-range index.
    let position = history.len().checked_sub(index)?.checked_sub(1)?;
    history.get(position).cloned()
}

/// Whether `value` is `#` followed by 3, 4, 6 or 8 hex digits.
fn is_valid_color(value: &str) -> bool {
    let Some(digits) = value.strip_prefix('#') else {
        return false;
    };
    matches!(digits.len(), 3 | 4 | 6 | 8) && digits.bytes().all(|byte| byte.is_ascii_hexdigit())
}

/// Whether `value` references a resource of `kind`: `@color/x` or
/// `@android:color/x`.
fn is_resource_reference(value: &str, kind: &str) -> bool {
    let Some(rest) = value.strip_prefix('@') else {
        return false;
    };
    let rest = rest.strip_prefix("android:").unwrap_or(rest);
    match rest.strip_prefix(kind) {
        Some(name) => name.starts_with('/') && name.len() > 1,
        None => false,
    }
}

/// Whether `value` looks like any `@type/name` resource reference.
fn is_any_reference(value: &str) -> bool {
    let Some(rest) = value.strip_prefix('@') else {
        return false;
    };
    let rest = rest.strip_prefix('+').unwrap_or(rest);
    match rest.split_once('/') {
        Some((kind, name)) => !kind.is_empty() && !name.is_empty(),
        None => false,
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

    fn base() -> Vec<&'static str> {
        vec![
            "android:id",
            "android:layout_width",
            "android:layout_height",
            "android:padding",
            "android:layout_margin",
        ]
    }

    #[test]
    fn padding_for_every_view() {
        assert_eq!(names("View"), base());
        assert_eq!(names("ImageView"), base());
        assert_eq!(names("com.example.CustomView"), base());
    }

    #[test]
    fn text_for_text_views_only() {
        let mut expected = base();
        expected.push("android:text");
        assert_eq!(names("TextView"), expected);
        assert_eq!(names("Button"), expected);
        assert_eq!(names("EditText"), expected);
        assert!(!names("ImageView").contains(&"android:text"));
    }

    #[test]
    fn orientation_for_linear_layout_only() {
        let mut expected = base();
        expected.push("android:orientation");
        assert_eq!(names("LinearLayout"), expected);
        assert_eq!(names("android.widget.LinearLayout"), expected);
        assert!(!names("RelativeLayout").contains(&"android:orientation"));
    }

    #[test]
    fn id_size_and_margin_validation() {
        assert!(validate("android:id", "@+id/title").is_ok());
        assert!(validate("android:id", "title_2").is_ok());
        assert!(validate("android:id", "2bad").is_err());
        assert!(validate("android:layout_width", "match_parent").is_ok());
        assert!(validate("android:layout_height", "wrap_content").is_ok());
        assert!(validate("android:layout_width", "120dp").is_ok());
        assert!(validate("android:layout_height", "wide").is_err());
        assert!(validate("android:layout_margin", "8dp").is_ok());
        assert!(validate("android:layout_margin", "-1dp").is_err());
    }

    #[test]
    fn namespaced_tag_uses_local_name_case_sensitively() {
        let mut expected = base();
        expected.push("android:text");
        assert_eq!(names("android.widget.TextView"), expected);
        // Local name comparison is case-sensitive: these are not TextView.
        assert_eq!(names("textview"), base());
        assert_eq!(names("android.widget.TEXTVIEW"), base());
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

    fn ty_of(tag: &str, name: &str) -> Option<ValueType> {
        typed_for(tag)
            .into_iter()
            .find(|(key, _)| key == name)
            .map(|(_, ty)| ty)
    }

    #[test]
    fn typed_for_assigns_a_type_per_attribute() {
        assert_eq!(ty_of("View", "android:id"), Some(ValueType::Reference));
        assert_eq!(
            ty_of("View", "android:layout_width"),
            Some(ValueType::Dimension)
        );
        assert_eq!(
            ty_of("View", "android:padding"),
            Some(ValueType::Dimension)
        );
        assert_eq!(ty_of("View", "android:textColor"), Some(ValueType::Color));
        assert_eq!(
            ty_of("View", "android:visibility"),
            Some(ValueType::Enum(vec![
                "visible".to_string(),
                "invisible".to_string(),
                "gone".to_string()
            ]))
        );
        assert_eq!(ty_of("TextView", "android:text"), Some(ValueType::Text));
        assert_eq!(
            ty_of("android.widget.LinearLayout", "android:orientation"),
            Some(ValueType::Enum(vec![
                "vertical".to_string(),
                "horizontal".to_string()
            ]))
        );
        // Tag-specific rows stay tag-specific.
        assert_eq!(ty_of("View", "android:orientation"), None);
        assert_eq!(ty_of("ImageView", "android:text"), None);
    }

    #[test]
    fn validate_typed_dimensions() {
        for value in ["12dp", "0", "16dip", "24px", "12sp", "@dimen/gutter"] {
            assert_eq!(
                validate_typed("android:padding", value, &ValueType::Dimension),
                Ok(()),
                "{value}"
            );
        }
        for value in ["", "-1dp", "dp", "8pt", "8.5dp", "wide", "@color/red"] {
            assert!(
                validate_typed("android:padding", value, &ValueType::Dimension).is_err(),
                "{value}"
            );
        }
        assert_eq!(
            validate_typed("android:layout_width", "match_parent", &ValueType::Dimension),
            Ok(())
        );
        assert_eq!(
            validate_typed("android:layout_height", "wrap_content", &ValueType::Dimension),
            Ok(())
        );
        assert!(validate_typed(
            "android:layout_width",
            "wide",
            &ValueType::Dimension
        )
        .is_err());
    }

    #[test]
    fn validate_typed_colors() {
        for value in ["#fff", "#8fff", "#336699", "#80336699", "@color/brand"] {
            assert_eq!(
                validate_typed("android:textColor", value, &ValueType::Color),
                Ok(()),
                "{value}"
            );
        }
        for value in [
            "",
            "fff",
            "#ff",
            "#ggg",
            "#12345",
            "@dimen/not-a-color",
            "red",
        ] {
            assert!(
                validate_typed("android:textColor", value, &ValueType::Color).is_err(),
                "{value}"
            );
        }
    }

    #[test]
    fn validate_typed_enums_and_bools() {
        let orientation = ValueType::Enum(vec![
            "vertical".to_string(),
            "horizontal".to_string(),
        ]);
        assert_eq!(
            validate_typed("android:orientation", "vertical", &orientation),
            Ok(())
        );
        assert!(validate_typed("android:orientation", "diagonal", &orientation).is_err());
        // Enum membership is exact: the panel offers the canonical values.
        assert!(validate_typed("android:orientation", "VERTICAL", &orientation).is_err());

        for value in ["true", "false"] {
            assert_eq!(
                validate_typed("android:checked", value, &ValueType::Bool),
                Ok(()),
                "{value}"
            );
        }
        for value in ["", "yes", "TRUE", "1"] {
            assert!(
                validate_typed("android:checked", value, &ValueType::Bool).is_err(),
                "{value}"
            );
        }
    }

    #[test]
    fn validate_typed_references() {
        for value in ["@+id/title", "@id/title", "title_2"] {
            assert_eq!(
                validate_typed("android:id", value, &ValueType::Reference),
                Ok(()),
                "{value}"
            );
        }
        assert!(validate_typed("android:id", "2bad", &ValueType::Reference).is_err());
        assert_eq!(
            validate_typed("android:background", "@drawable/bg", &ValueType::Reference),
            Ok(())
        );
        for value in ["drawable", "@drawable/", "@"] {
            assert!(
                validate_typed("android:background", value, &ValueType::Reference).is_err(),
                "{value}"
            );
        }
    }

    #[test]
    fn validate_typed_text_is_free_form() {
        assert_eq!(
            validate_typed("android:text", "anything at all", &ValueType::Text),
            Ok(())
        );
        assert_eq!(validate_typed("android:text", "", &ValueType::Text), Ok(()));
    }

    #[test]
    fn resource_choices_filter_by_type_prefix() {
        let available = vec![
            "@color/red".to_string(),
            "@dimen/gutter".to_string(),
            "@string/greeting".to_string(),
            "@color/brand".to_string(),
            "plain".to_string(),
        ];
        assert_eq!(
            resource_choices(&ValueType::Color, &available),
            vec!["@color/red".to_string(), "@color/brand".to_string()]
        );
        assert_eq!(
            resource_choices(&ValueType::Dimension, &available),
            vec!["@dimen/gutter".to_string()]
        );
        assert_eq!(
            resource_choices(&ValueType::Text, &available),
            vec!["@string/greeting".to_string()]
        );
        assert_eq!(
            resource_choices(&ValueType::Reference, &available),
            available[..4].to_vec()
        );
        assert!(resource_choices(&ValueType::Bool, &available).is_empty());
        assert!(resource_choices(&ValueType::Enum(vec!["x".to_string()]), &available).is_empty());
        assert!(resource_choices(&ValueType::Color, &[]).is_empty());
    }

    #[test]
    fn undo_edit_counts_from_the_newest_entry() {
        let history = vec![
            ("8dp".to_string(), "12dp".to_string()),
            ("12dp".to_string(), "16dp".to_string()),
        ];
        assert_eq!(
            undo_edit(&history, 0),
            Some(("12dp".to_string(), "16dp".to_string()))
        );
        assert_eq!(
            undo_edit(&history, 1),
            Some(("8dp".to_string(), "12dp".to_string()))
        );
        assert_eq!(undo_edit(&history, 2), None);
        assert_eq!(undo_edit(&[], 0), None);
    }
}
