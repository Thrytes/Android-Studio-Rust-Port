//! Preview theme catalog: parse `<style>` themes from `values/styles.xml`,
//! walk their parent chains and resolve item/color values.
//!
//! A theme is `<style name="Theme.App" parent="Theme.Material">` with
//! `<item name="colorPrimary">@color/primary</item>` entries. Android infers a
//! parent from a dotted name (`Theme.App.Light` inherits `Theme.App`) unless the
//! element names one explicitly. Parsing is tolerant: comments are skipped,
//! unknown tags are ignored and malformed input never panics.

/// One `<style>` theme and the items declared directly inside it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Theme {
    pub name: String,
    pub parent: Option<String>,
    pub items: Vec<(String, String)>,
}

/// Parse every `<style>` theme in `text`, in document order.
///
/// `parent` is the effective parent: the explicit attribute when present,
/// otherwise the dotted-name prefix. Item values are trimmed. An unterminated
/// block is still returned with whatever items were read.
pub fn parse_themes(text: &str) -> Vec<Theme> {
    let clean = strip_comments(text);
    let mut themes = Vec::new();
    let mut current: Option<Theme> = None;
    let mut rest = clean.as_str();

    while let Some(offset) = rest.find('<') {
        let tail = &rest[offset..];
        // Advance by one by default; tag branches move past their '>' instead.
        rest = &tail[1..];

        if starts_tag(tail, "/style") {
            if let Some(end) = tail.find('>') {
                rest = &tail[end + 1..];
            }
            if let Some(theme) = current.take() {
                themes.push(theme);
            }
        } else if starts_tag(tail, "style") {
            let Some(end) = tail.find('>') else {
                break;
            };
            let tag = &tail[..end];
            rest = &tail[end + 1..];

            let name = attr(tag, "name").unwrap_or_default().trim().to_string();
            if name.is_empty() {
                continue;
            }
            let parent = effective_parent(&name, tag);
            if let Some(theme) = current.take() {
                themes.push(theme);
            }
            let theme = Theme {
                name,
                parent,
                items: Vec::new(),
            };
            if tag.trim_end().ends_with('/') {
                themes.push(theme);
            } else {
                current = Some(theme);
            }
        } else if starts_tag(tail, "item") {
            let Some(end) = tail.find('>') else {
                break;
            };
            let tag = &tail[..end];

            if tag.trim_end().ends_with('/') {
                rest = &tail[end + 1..];
                if let Some(theme) = current.as_mut() {
                    if let Some(name) = attr(tag, "name") {
                        theme.items.push((name.trim().to_string(), String::new()));
                    }
                }
            } else {
                let body = &tail[end + 1..];
                let (value, after) = match body.find("</item>") {
                    Some(close) => (&body[..close], &body[close + "</item>".len()..]),
                    None => (body, ""),
                };
                rest = after;
                if let Some(theme) = current.as_mut() {
                    if let Some(name) = attr(tag, "name") {
                        theme
                            .items
                            .push((name.trim().to_string(), value.trim().to_string()));
                    }
                }
            }
        }
    }

    if let Some(theme) = current.take() {
        themes.push(theme);
    }
    themes
}

/// Theme names, sorted for a stable picker order.
pub fn available(themes: &[Theme]) -> Vec<String> {
    let mut names: Vec<String> = themes.iter().map(|theme| theme.name.clone()).collect();
    names.sort();
    names
}

/// The named theme followed by its ancestors, nearest first.
///
/// Stops when a name repeats (a cycle) or a parent is missing, so a broken
/// chain can never hang navigation.
pub fn chain<'a>(themes: &'a [Theme], name: &str) -> Vec<&'a Theme> {
    let mut out = Vec::new();
    let mut seen: Vec<String> = Vec::new();
    let mut current = Some(name.to_string());

    while let Some(wanted) = current {
        if seen.iter().any(|seen| seen == &wanted) {
            break;
        }
        let Some(theme) = themes.iter().find(|theme| theme.name == wanted) else {
            break;
        };
        seen.push(wanted);
        out.push(theme);
        current = theme.parent.clone();
    }

    out
}

/// First definition of `key` along the chain: nearest theme wins.
pub fn item<'a>(themes: &'a [Theme], name: &str, key: &str) -> Option<&'a str> {
    for theme in chain(themes, name) {
        if let Some((_, value)) = theme.items.iter().find(|(item_key, _)| item_key == key) {
            return Some(value.as_str());
        }
    }
    None
}

/// Resolve `key` to a concrete color.
///
/// `@color/name` values are looked up in `colors`; literal `#RRGGBB` values are
/// returned unchanged. Anything else (or an unknown color name) is `None`.
pub fn resolve_color(
    themes: &[Theme],
    name: &str,
    key: &str,
    colors: &[(String, String)],
) -> Option<String> {
    let value = item(themes, name, key)?;
    if let Some(color_name) = value.strip_prefix("@color/") {
        colors
            .iter()
            .find(|(color, _)| color == color_name)
            .map(|(_, hex)| hex.clone())
    } else if value.starts_with('#') {
        Some(value.to_string())
    } else {
        None
    }
}

/// True when the theme name or its parent marks a dark variant.
pub fn is_dark(theme: &Theme) -> bool {
    let dark = |text: &str| text.contains("Dark") || text.contains("Night");
    dark(&theme.name) || theme.parent.as_deref().is_some_and(dark)
}

/// Explicit parent wins; a dotted name supplies one only when none is named.
///
/// An explicitly empty `parent=""` also suppresses the dotted-name parent:
/// Android uses it to cut inheritance on purpose.
fn effective_parent(name: &str, tag: &str) -> Option<String> {
    match attr(tag, "parent") {
        Some(parent) => {
            let parent = parent.trim();
            if parent.is_empty() {
                None
            } else {
                Some(parent.to_string())
            }
        }
        None => implicit_parent(name),
    }
}

/// `Theme.App.Light` -> `Theme.App`.
fn implicit_parent(name: &str) -> Option<String> {
    let dot = name.rfind('.')?;
    if dot == 0 {
        None
    } else {
        Some(name[..dot].to_string())
    }
}

/// True when `text` begins with `<name` followed by a tag boundary.
fn starts_tag(text: &str, name: &str) -> bool {
    match text
        .strip_prefix('<')
        .and_then(|rest| rest.strip_prefix(name))
    {
        Some(rest) => rest
            .chars()
            .next()
            .is_none_or(|ch| ch.is_whitespace() || ch == '>' || ch == '/'),
        None => false,
    }
}

/// Remove `<!-- ... -->` comments, including multi-line ones.
fn strip_comments(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(start) = rest.find("<!--") {
        out.push_str(&rest[..start]);
        match rest[start + 4..].find("-->") {
            Some(end) => rest = &rest[start + 4 + end + 3..],
            None => {
                rest = "";
                break;
            }
        }
    }
    out.push_str(rest);
    out
}

/// First attribute named `key` in a tag, quoted or bare.
fn attr(tag: &str, key: &str) -> Option<String> {
    let bytes = tag.as_bytes();
    let mut from = 0;
    while let Some(offset) = tag[from..].find(key) {
        let pos = from + offset;
        let boundary_before = pos == 0 || !is_name_byte(bytes[pos - 1]);
        let after = tag[pos + key.len()..].trim_start();
        if boundary_before {
            if let Some(value_part) = after.strip_prefix('=') {
                let value_part = value_part.trim_start();
                match value_part.chars().next() {
                    Some(quote) if quote == '"' || quote == '\'' => {
                        let body = &value_part[1..];
                        if let Some(end) = body.find(quote) {
                            return Some(body[..end].to_string());
                        }
                    }
                    Some(_) => {
                        let end = value_part
                            .find(|ch: char| ch.is_whitespace() || ch == '>' || ch == '/')
                            .unwrap_or(value_part.len());
                        return Some(value_part[..end].to_string());
                    }
                    None => {}
                }
            }
        }
        from = pos + key.len();
    }
    None
}

/// Attribute-name characters, so `android:name` does not match `name`.
fn is_name_byte(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'_' || byte == b':'
}

/// Canonical attributes a widget preview can resolve.
const PREVIEW_ATTRIBUTES: [&str; 4] = ["textColor", "textSize", "background", "padding"];

/// Framework default for one widget attribute.
///
/// `widget` accepts a simple name (`TextView`) or a qualified one
/// (`android.widget.TextView`). `attribute` may carry its `android:` prefix.
/// Only attributes that exist on the widget are listed; everything else is
/// `None`.
pub fn widget_default(widget: &str, attribute: &str) -> Option<&'static str> {
    let widget = widget.rsplit('.').next().unwrap_or(widget);
    match (widget, bare_attribute(attribute)) {
        ("TextView", "textColor") => Some("#FF000000"),
        ("TextView", "textSize") => Some("14sp"),
        ("TextView", "background") => Some("#00000000"),
        ("TextView", "padding") => Some("0dp"),

        ("Button", "textColor") => Some("#FFFFFFFF"),
        ("Button", "textSize") => Some("14sp"),
        ("Button", "background") => Some("#FF2196F3"),
        ("Button", "padding") => Some("8dp"),

        ("EditText", "textColor") => Some("#FF000000"),
        ("EditText", "textSize") => Some("14sp"),
        ("EditText", "background") => Some("#00000000"),
        ("EditText", "padding") => Some("4dp"),

        ("ImageView", "background") => Some("#00000000"),
        ("ImageView", "padding") => Some("0dp"),

        _ => None,
    }
}

/// Resolve one widget attribute end to end.
///
/// Order: the theme chain (nearest definition wins), then the framework
/// default for the widget, then `("unknown", "unknown")`. The source is
/// `"theme"`, `"default"` or `"unknown"`.
pub fn resolve_full(
    themes: &[Theme],
    name: &str,
    widget: &str,
    attribute: &str,
    colors: &[(String, String)],
) -> (String, String) {
    if let Some(value) = theme_value(themes, name, attribute, colors) {
        return (value, "theme".to_string());
    }
    // A widget background is the theme's window background unless the
    // attribute itself is defined, so another project theme re-renders it.
    if bare_attribute(attribute) == "background" {
        if let Some(value) = background_color(themes, name, colors) {
            return (value, "theme".to_string());
        }
    }
    if let Some(value) = widget_default(widget, attribute) {
        return (value.to_string(), "default".to_string());
    }
    ("unknown".to_string(), "unknown".to_string())
}

/// Effective window background for a theme.
///
/// Tries `windowBackground` first, then `colorBackground`, with or without
/// the `android:` prefix. References are resolved against `colors`; an
/// unresolvable reference falls through to the next key.
pub fn background_color(
    themes: &[Theme],
    name: &str,
    colors: &[(String, String)],
) -> Option<String> {
    for key in ["windowBackground", "colorBackground"] {
        for candidate in [key.to_string(), format!("android:{key}")] {
            if let Some(value) = theme_value(themes, name, &candidate, colors) {
                return Some(value);
            }
        }
    }
    None
}

/// One-line summary of the preview attributes a theme chain covers.
///
/// The four canonical widget attributes (`textColor`, `textSize`,
/// `background`, `padding`) are counted once each: resolved when the chain
/// defines a non-empty value, defaulted otherwise.
pub fn summary(themes: &[Theme], name: &str) -> String {
    let chain = chain(themes, name);
    let resolved = PREVIEW_ATTRIBUTES
        .iter()
        .filter(|attribute| {
            chain.iter().any(|theme| {
                theme.items.iter().any(|(key, value)| {
                    bare_attribute(key) == **attribute && !value.trim().is_empty()
                })
            })
        })
        .count();
    format!(
        "{name}: {resolved} attribute(s) resolved, {} defaulted",
        PREVIEW_ATTRIBUTES.len() - resolved
    )
}

/// Attribute name without its `android:` namespace.
fn bare_attribute(attribute: &str) -> &str {
    let attribute = attribute.trim();
    attribute.strip_prefix("android:").unwrap_or(attribute)
}

/// First usable value for `key` along the chain, references resolved.
fn theme_value(
    themes: &[Theme],
    name: &str,
    key: &str,
    colors: &[(String, String)],
) -> Option<String> {
    theme_value_inner(themes, name, key, colors, &mut Vec::new())
}

fn theme_value_inner(
    themes: &[Theme],
    name: &str,
    key: &str,
    colors: &[(String, String)],
    seen: &mut Vec<String>,
) -> Option<String> {
    let key = key.trim();
    let bare = bare_attribute(key);
    let mut candidates = vec![key.to_string()];
    if bare == key {
        candidates.push(format!("android:{key}"));
    } else {
        candidates.push(bare.to_string());
    }
    candidates
        .iter()
        .find_map(|candidate| resolve_value(themes, name, candidate, colors, seen))
}

/// Resolve one theme item: `@color/name` through `colors`, `?attr/name`
/// through the same theme chain, literals as-is.
///
/// Other references (`@dimen/...`) cannot be resolved without their resource
/// tables and return `None`, as do empty values and reference cycles.
fn resolve_value(
    themes: &[Theme],
    name: &str,
    key: &str,
    colors: &[(String, String)],
    seen: &mut Vec<String>,
) -> Option<String> {
    let value = item(themes, name, key)?.trim();
    if value.is_empty() {
        return None;
    }
    if let Some(color_name) = value.strip_prefix("@color/") {
        colors
            .iter()
            .find(|(color, _)| color == color_name)
            .map(|(_, hex)| hex.clone())
    } else if let Some(reference) = theme_reference(value) {
        if seen.iter().any(|entry| entry.as_str() == reference) {
            return None;
        }
        seen.push(reference.to_string());
        let resolved = theme_value_inner(themes, name, reference, colors, seen);
        seen.pop();
        resolved
    } else if value.starts_with('@') || value.starts_with('?') {
        None
    } else {
        Some(value.to_string())
    }
}

/// Attribute named by a `?attr/name`, `?name` or `?android:attr/name` value.
fn theme_reference(value: &str) -> Option<&str> {
    let rest = value.strip_prefix('?')?;
    let rest = rest.strip_prefix("android:").unwrap_or(rest);
    let rest = rest.strip_prefix("attr/").unwrap_or(rest);
    if rest.is_empty() {
        None
    } else {
        Some(rest)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Vec<Theme> {
        parse_themes(
            r#"
            <resources>
                <!-- A comment with a fake theme: <style name="Ghost" /> -->
                <style name="Theme.App" parent="Theme.Material">
                    <item name="colorPrimary">@color/primary</item>
                    <item name="windowBackground">#FFFFFF</item>
                </style>
                <style name="Theme.Child" parent="Theme.App">
                    <item name="colorPrimary">#123456</item>
                </style>
            </resources>
            "#,
        )
    }

    #[test]
    fn parses_two_themes() {
        let themes = sample();
        assert_eq!(themes.len(), 2);
        assert_eq!(themes[0].name, "Theme.App");
        assert_eq!(themes[0].parent.as_deref(), Some("Theme.Material"));
        assert_eq!(themes[0].items.len(), 2);
        assert_eq!(themes[1].name, "Theme.Child");
        assert_eq!(themes[1].parent.as_deref(), Some("Theme.App"));
        assert_eq!(
            themes[1].items,
            vec![("colorPrimary".to_string(), "#123456".to_string())]
        );
    }

    #[test]
    fn dotted_name_infers_parent() {
        let themes =
            parse_themes(r#"<style name="Theme.App.Light"><item name="a">b</item></style>"#);
        assert_eq!(themes.len(), 1);
        assert_eq!(themes[0].parent.as_deref(), Some("Theme.App"));
    }

    #[test]
    fn explicit_parent_wins() {
        let themes = parse_themes(
            r#"<style name="Theme.App.Light" parent="Base"><item name="a">b</item></style>"#,
        );
        assert_eq!(themes[0].parent.as_deref(), Some("Base"));
    }

    #[test]
    fn chain_is_child_then_parents() {
        let themes = parse_themes(
            r#"
            <style name="A" parent="B" />
            <style name="B" parent="C" />
            <style name="C" />
            "#,
        );
        let names: Vec<&str> = chain(&themes, "A")
            .iter()
            .map(|theme| theme.name.as_str())
            .collect();
        assert_eq!(names, vec!["A", "B", "C"]);
    }

    #[test]
    fn chain_cycle_terminates() {
        let themes = parse_themes(
            r#"
            <style name="A" parent="B" />
            <style name="B" parent="A" />
            "#,
        );
        let names: Vec<&str> = chain(&themes, "A")
            .iter()
            .map(|theme| theme.name.as_str())
            .collect();
        assert_eq!(names, vec!["A", "B"]);
    }

    #[test]
    fn item_resolves_through_parent() {
        let themes = sample();
        assert_eq!(
            item(&themes, "Theme.Child", "windowBackground"),
            Some("#FFFFFF")
        );
        assert_eq!(
            item(&themes, "Theme.Child", "colorPrimary"),
            Some("#123456")
        );
        assert_eq!(item(&themes, "Theme.Child", "missing"), None);
    }

    #[test]
    fn color_resolution() {
        let mut themes = sample();
        let colors = vec![("primary".to_string(), "#FF0000".to_string())];

        // Child's literal value wins over the parent's reference.
        assert_eq!(
            resolve_color(&themes, "Theme.Child", "colorPrimary", &colors),
            Some("#123456".to_string())
        );
        assert_eq!(
            resolve_color(&themes, "Theme.Child", "windowBackground", &colors),
            Some("#FFFFFF".to_string())
        );

        // Without the override, the parent's @color reference resolves.
        themes[1].items.clear();
        assert_eq!(
            resolve_color(&themes, "Theme.Child", "colorPrimary", &colors),
            Some("#FF0000".to_string())
        );
        assert_eq!(
            resolve_color(&themes, "Theme.Child", "colorPrimary", &[]),
            None
        );
    }

    #[test]
    fn dark_detection() {
        let dark = Theme {
            name: "Theme.App.Dark".to_string(),
            parent: None,
            items: Vec::new(),
        };
        assert!(is_dark(&dark));

        let night = Theme {
            name: "Theme.App".to_string(),
            parent: Some("Theme.Material.Night".to_string()),
            items: Vec::new(),
        };
        assert!(is_dark(&night));

        let light = Theme {
            name: "Theme.App.Light".to_string(),
            parent: Some("Theme.Material".to_string()),
            items: Vec::new(),
        };
        assert!(!is_dark(&light));
    }

    #[test]
    fn available_is_sorted() {
        let themes = parse_themes(
            r#"
            <style name="Zeta" />
            <style name="Alpha" />
            <style name="Beta" />
            "#,
        );
        assert_eq!(available(&themes), vec!["Alpha", "Beta", "Zeta"]);
    }

    #[test]
    fn comments_are_skipped() {
        let themes = parse_themes(
            r#"
            <!-- <style name="Ghost" parent="Base"> -->
            <style name="Real">
                <!-- <item name="ghost">#000000</item> -->
                <item name="kept">#FFFFFF</item>
            </style>
            "#,
        );
        assert_eq!(themes.len(), 1);
        assert_eq!(themes[0].name, "Real");
        assert_eq!(
            themes[0].items,
            vec![("kept".to_string(), "#FFFFFF".to_string())]
        );
    }

    #[test]
    fn widget_defaults_cover_known_widgets() {
        assert_eq!(widget_default("TextView", "textSize"), Some("14sp"));
        assert_eq!(
            widget_default("android.widget.Button", "android:textColor"),
            Some("#FFFFFFFF")
        );
        assert_eq!(widget_default("ImageView", "padding"), Some("0dp"));
        assert_eq!(widget_default("ImageView", "textColor"), None);
        assert_eq!(widget_default("TextView", "hint"), None);
        assert_eq!(widget_default("ProgressBar", "background"), None);
    }

    #[test]
    fn full_resolution_prefers_theme_then_default() {
        let themes = parse_themes(
            r#"
            <style name="Theme.App">
                <item name="android:textColor">@color/ink</item>
                <item name="background">#FF102030</item>
            </style>
            "#,
        );
        let colors = vec![("ink".to_string(), "#FF000000".to_string())];

        assert_eq!(
            resolve_full(&themes, "Theme.App", "TextView", "textColor", &colors),
            ("#FF000000".to_string(), "theme".to_string())
        );
        // No theme item: the widget default is the source.
        assert_eq!(
            resolve_full(&themes, "Theme.App", "TextView", "textSize", &colors),
            ("14sp".to_string(), "default".to_string())
        );
        // Neither theme nor widget knows the attribute.
        assert_eq!(
            resolve_full(&themes, "Theme.App", "Unknown", "textSize", &colors),
            ("unknown".to_string(), "unknown".to_string())
        );
    }

    #[test]
    fn full_resolution_skips_unresolved_theme_reference() {
        let themes =
            parse_themes(r#"<style name="T"><item name="textColor">@color/missing</item></style>"#);
        assert_eq!(
            resolve_full(&themes, "T", "TextView", "textColor", &[]),
            ("#FF000000".to_string(), "default".to_string())
        );
    }

    #[test]
    fn full_resolution_uses_the_theme_background() {
        let themes = parse_themes(
            r#"
            <style name="T">
                <item name="android:windowBackground">@color/paper</item>
            </style>
            <style name="T.Alt" parent="T">
                <item name="android:windowBackground">#FF101010</item>
            </style>
            "#,
        );
        let colors = vec![("paper".to_string(), "#FFFFFFFF".to_string())];
        assert_eq!(
            resolve_full(&themes, "T", "TextView", "background", &colors),
            ("#FFFFFFFF".to_string(), "theme".to_string())
        );
        // Selecting another project theme re-renders the widget background.
        assert_eq!(
            resolve_full(&themes, "T.Alt", "TextView", "background", &colors),
            ("#FF101010".to_string(), "theme".to_string())
        );

        // An explicit background item still wins over the window background.
        let themes = parse_themes(
            r#"<style name="T"><item name="windowBackground">#FFF</item><item name="background">#123</item></style>"#,
        );
        assert_eq!(
            resolve_full(&themes, "T", "TextView", "background", &[]),
            ("#123".to_string(), "theme".to_string())
        );
    }

    #[test]
    fn theme_attribute_references_resolve_along_the_chain() {
        let themes = parse_themes(
            r#"
            <style name="Base">
                <item name="colorPrimary">@color/brand</item>
            </style>
            <style name="App" parent="Base">
                <item name="android:windowBackground">?attr/colorPrimary</item>
                <item name="android:textColor">?android:attr/colorPrimary</item>
            </style>
            "#,
        );
        let colors = vec![("brand".to_string(), "#FF336699".to_string())];
        assert_eq!(
            background_color(&themes, "App", &colors),
            Some("#FF336699".to_string())
        );
        assert_eq!(
            resolve_full(&themes, "App", "TextView", "textColor", &colors),
            ("#FF336699".to_string(), "theme".to_string())
        );
    }

    #[test]
    fn theme_reference_cycles_stop() {
        let themes = parse_themes(
            r#"
            <style name="T">
                <item name="a">?attr/b</item>
                <item name="b">?attr/a</item>
            </style>
            "#,
        );
        assert_eq!(
            resolve_full(&themes, "T", "TextView", "a", &[]),
            ("unknown".to_string(), "unknown".to_string())
        );
    }

    #[test]
    fn background_prefers_window_then_color() {
        let themes = parse_themes(
            r#"
            <style name="T">
                <item name="colorBackground">@color/paper</item>
            </style>
            <style name="T.Dark" parent="T">
                <item name="android:windowBackground">#FF000000</item>
            </style>
            "#,
        );
        let colors = vec![("paper".to_string(), "#FFFFFFFF".to_string())];

        assert_eq!(
            background_color(&themes, "T", &colors),
            Some("#FFFFFFFF".to_string())
        );
        assert_eq!(
            background_color(&themes, "T.Dark", &colors),
            Some("#FF000000".to_string())
        );
        assert_eq!(background_color(&themes, "Missing", &colors), None);
    }

    #[test]
    fn summary_counts_resolved_and_defaulted() {
        let themes = parse_themes(
            r#"
            <style name="Theme.App">
                <item name="textColor">#FF000000</item>
                <item name="textSize">16sp</item>
                <item name="android:background">@color/bg</item>
            </style>
            "#,
        );
        assert_eq!(
            summary(&themes, "Theme.App"),
            "Theme.App: 3 attribute(s) resolved, 1 defaulted"
        );
        assert_eq!(
            summary(&themes, "Ghost"),
            "Ghost: 0 attribute(s) resolved, 4 defaulted"
        );
    }
}
