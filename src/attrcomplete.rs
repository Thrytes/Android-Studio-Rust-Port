//! Framework attribute completion for the layout editor (RS-538).
//!
//! The XML editor offers attribute names only when they make sense for the
//! selected widget and the namespace being typed. This module owns that
//! knowledge as plain data: the attributes every view accepts, the extra ones
//! each widget type adds, and the filtering rules used by the completion popup.
//!
//! Names are kept fully qualified (`android:text`) because that is what the
//! user types and what the editor inserts; `namespace` is the prefix before
//! the `:` so the popup can group and filter without re-parsing every name.

/// One attribute a widget can use, split into its qualified name and prefix.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Attribute {
    pub name: String,
    pub namespace: String,
}

/// Attributes every view accepts, regardless of widget type.
const COMMON: &[&str] = &[
    "android:id",
    "android:layout_height",
    "android:layout_width",
];

/// Attributes `TextView` adds on top of the common set.
const TEXT_VIEW: &[&str] = &["android:maxLines", "android:text", "android:textSize"];

/// Attributes `EditText` adds on top of the common set.
const EDIT_TEXT: &[&str] = &["android:hint", "android:inputType"];

/// Attributes `ImageView` adds on top of the common set.
const IMAGE_VIEW: &[&str] = &["android:contentDescription", "android:src"];

/// Attributes `LinearLayout` adds on top of the common set.
const LINEAR_LAYOUT: &[&str] = &["android:gravity", "android:orientation"];

/// Widget-specific attributes. Inheritance is spelled out because the editor
/// only knows the concrete widget name, not the Android class hierarchy.
///
/// Fully qualified tags (`android.widget.TextView`, `com.example.MyButton`)
/// are matched by their local name, which is the part after the last dot.
fn widget_attributes(widget: &str) -> &'static [&'static str] {
    let local = widget.rsplit('.').next().unwrap_or(widget);
    match local {
        "TextView" => TEXT_VIEW,
        // Button is a TextView subclass, so it accepts everything TextView does.
        "Button" => TEXT_VIEW,
        "EditText" => EDIT_TEXT,
        "ImageView" => IMAGE_VIEW,
        "LinearLayout" => LINEAR_LAYOUT,
        // Unknown or plain `View` widgets still accept the common attributes.
        _ => &[],
    }
}

/// Build an `Attribute` from a fully qualified name.
fn attribute(name: &str) -> Attribute {
    Attribute {
        name: name.to_string(),
        namespace: namespace_of(name).to_string(),
    }
}

/// Every attribute applicable to `widget`, sorted by name.
pub fn applicable(widget: &str) -> Vec<Attribute> {
    let mut names: Vec<&str> = COMMON.to_vec();
    names.extend_from_slice(widget_attributes(widget));
    names.sort_unstable();
    names.into_iter().map(attribute).collect()
}

/// Applicable attribute names that start with `prefix` (case-insensitive).
///
/// `namespace` filters by the part before the `:`; an empty namespace means
/// "all namespaces". The result is sorted and de-duplicated so the popup shows
/// each name once.
pub fn complete(widget: &str, prefix: &str, namespace: &str) -> Vec<String> {
    let prefix = prefix.to_ascii_lowercase();
    let mut names: Vec<String> = applicable(widget)
        .into_iter()
        .filter(|attribute| {
            namespace.is_empty() || attribute.namespace.eq_ignore_ascii_case(namespace)
        })
        .map(|attribute| attribute.name)
        .filter(|name| name.to_ascii_lowercase().starts_with(&prefix))
        .collect();
    names.sort();
    names.dedup();
    names
}

/// The namespace prefix of `name`: the part before `:`, or `""` if unqualified.
pub fn namespace_of(name: &str) -> &str {
    match name.split_once(':') {
        Some((namespace, _local)) => namespace,
        None => "",
    }
}

/// Used attributes that `widget` does not accept, sorted.
///
/// The editor calls this after parsing an existing tag so unknown attributes
/// can be flagged without hiding them.
pub fn unknown(widget: &str, used: &[String]) -> Vec<String> {
    let known: Vec<String> = applicable(widget)
        .into_iter()
        .map(|attribute| attribute.name)
        .collect();
    let mut unknown: Vec<String> = used
        .iter()
        .filter(|name| !known.iter().any(|known| known == *name))
        .cloned()
        .collect();
    unknown.sort();
    unknown.dedup();
    unknown
}

/// One-line description for the completion popup header.
pub fn summary(widget: &str) -> String {
    format!("{}: {} attribute(s)", widget, applicable(widget).len())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(widget: &str) -> Vec<String> {
        applicable(widget)
            .into_iter()
            .map(|attribute| attribute.name)
            .collect()
    }

    #[test]
    fn text_view_includes_common_and_text_attributes() {
        let attributes = names("TextView");
        for expected in [
            "android:id",
            "android:layout_width",
            "android:layout_height",
            "android:text",
            "android:textSize",
            "android:maxLines",
        ] {
            assert!(attributes.contains(&expected.to_string()), "{expected}");
        }
    }

    #[test]
    fn button_inherits_text_view_attributes() {
        assert!(names("Button").contains(&"android:text".to_string()));
        assert_eq!(names("Button"), names("TextView"));
    }

    #[test]
    fn applicable_is_sorted_by_name() {
        let attributes = names("LinearLayout");
        let mut sorted = attributes.clone();
        sorted.sort();
        assert_eq!(attributes, sorted);
    }

    #[test]
    fn complete_by_prefix_is_case_insensitive() {
        assert_eq!(
            complete("TextView", "android:te", ""),
            vec!["android:text".to_string(), "android:textSize".to_string()]
        );
        assert_eq!(
            complete("TextView", "ANDROID:TEXT", "android"),
            vec!["android:text".to_string(), "android:textSize".to_string()]
        );
    }

    #[test]
    fn complete_by_namespace() {
        assert!(complete("TextView", "", "android").contains(&"android:id".to_string()));
        assert!(complete("TextView", "", "app").is_empty());
        assert_eq!(complete("TextView", "", ""), names("TextView"));
    }

    #[test]
    fn namespace_of_splits_before_colon() {
        assert_eq!(namespace_of("android:text"), "android");
        assert_eq!(namespace_of("app:layout_constraintTop_toTopOf"), "app");
        assert_eq!(namespace_of("text"), "");
        assert_eq!(namespace_of(""), "");
    }

    #[test]
    fn unknown_lists_one() {
        let used = vec!["android:id".to_string(), "android:src".to_string()];
        assert_eq!(unknown("TextView", &used), vec!["android:src".to_string()]);
    }

    #[test]
    fn unknown_empty_when_all_known() {
        let used = names("ImageView");
        assert!(unknown("ImageView", &used).is_empty());
    }

    #[test]
    fn summary_counts_applicable_attributes() {
        assert_eq!(summary("TextView"), "TextView: 6 attribute(s)");
        assert_eq!(summary("LinearLayout"), "LinearLayout: 5 attribute(s)");
    }

    #[test]
    fn empty_widget_has_common_only() {
        assert_eq!(
            names(""),
            vec![
                "android:id".to_string(),
                "android:layout_height".to_string(),
                "android:layout_width".to_string()
            ]
        );
    }

    #[test]
    fn qualified_tags_use_their_local_name() {
        assert_eq!(names("android.widget.TextView"), names("TextView"));
        assert_eq!(
            names("com.example.CustomView"),
            vec![
                "android:id".to_string(),
                "android:layout_height".to_string(),
                "android:layout_width".to_string()
            ]
        );
    }
}
