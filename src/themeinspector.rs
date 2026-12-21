//! Parsing and inspection of Android style/theme resources.
//!
//! Covers the Theme editor rows of `docs/re/feature-gap-tools-ui.md` that can
//! be served without a running layoutlib: the style/theme editor model, the
//! color resource picker data, the style hierarchy preview and attribute
//! completion input. `res/values/themes.xml` and `res/values/colors.xml` are
//! read with a small, tolerant XML scanner - no external crates, no I/O, and
//! malformed input never panics.
//!
//! Parent chains follow the Android convention: `parent="A.B.C"` (or an
//! implicit parent derived from `Theme.App.Foo`) is expanded to
//! `["A.B.C", "A.B", "A"]`, nearest first, so an attribute lookup can walk the
//! whole hierarchy.

use std::collections::{HashMap, HashSet, VecDeque};

/// One `<item>` of a style: the attribute name (namespace prefix kept, e.g.
/// `android:textColor`) and its raw value.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StyleItem {
    pub name: String,
    pub value: String,
}

/// One `<style>` resource.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Style {
    pub name: String,
    /// Ancestor names, nearest first. Empty when the style has no parent.
    pub parents: Vec<String>,
    pub items: Vec<StyleItem>,
}

/// One `<color>` resource.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ColorEntry {
    pub name: String,
    pub value: String,
}

// ---------------------------------------------------------------------------
// Tolerant XML scanner
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, Default)]
struct Element {
    tag: String,
    attrs: Vec<(String, String)>,
    children: Vec<Element>,
    text: String,
}

impl Element {
    /// Attribute by exact name, falling back to the local name so a
    /// namespace-qualified attribute still matches.
    fn attr(&self, name: &str) -> Option<&str> {
        self.attrs
            .iter()
            .find(|(key, _)| key == name)
            .or_else(|| self.attrs.iter().find(|(key, _)| local_name(key) == name))
            .map(|(_, value)| value.as_str())
    }
}

/// The part of an XML name after the last `:` (`android:textColor` -> `textColor`).
fn local_name(name: &str) -> &str {
    name.rsplit(':').next().unwrap_or(name)
}

fn matches_at(chars: &[char], at: usize, needle: &str) -> bool {
    needle
        .chars()
        .enumerate()
        .all(|(offset, expected)| chars.get(at + offset) == Some(&expected))
}

fn find_seq(chars: &[char], from: usize, needle: &str) -> Option<usize> {
    (from..chars.len()).find(|&index| matches_at(chars, index, needle))
}

fn skip_past(chars: &[char], from: usize, terminator: &str) -> usize {
    match find_seq(chars, from, terminator) {
        Some(found) => found + terminator.chars().count(),
        None => chars.len(),
    }
}

/// Parse a document into a virtual root whose children are the top-level
/// elements. Comments, declarations and processing instructions are dropped;
/// unbalanced tags are closed at end of input.
fn parse_document(xml: &str) -> Element {
    let chars: Vec<char> = xml.chars().collect();
    let mut root = Element::default();
    let mut stack: Vec<Element> = Vec::new();
    let mut index = 0;
    while index < chars.len() {
        if chars[index] != '<' {
            let start = index;
            while index < chars.len() && chars[index] != '<' {
                index += 1;
            }
            let text: String = chars[start..index].iter().collect();
            if let Some(top) = stack.last_mut() {
                top.text.push_str(&text);
            }
            continue;
        }
        if matches_at(&chars, index, "<!--") {
            index = skip_past(&chars, index + 4, "-->");
        } else if matches_at(&chars, index, "<![CDATA[") {
            let start = index + "<![CDATA[".len();
            let end = find_seq(&chars, start, "]]>").unwrap_or(chars.len());
            let text: String = chars[start..end].iter().collect();
            if let Some(top) = stack.last_mut() {
                top.text.push_str(&text);
            }
            index = if end < chars.len() { end + 3 } else { end };
        } else if matches_at(&chars, index, "<?") {
            index = skip_past(&chars, index + 2, "?>");
        } else if matches_at(&chars, index, "<!") {
            index = skip_past(&chars, index + 2, ">");
        } else if chars.get(index + 1) == Some(&'/') {
            // Closing tag: pop one element, whatever its name (tolerant).
            let mut end = index + 2;
            while end < chars.len() && chars[end] != '>' {
                end += 1;
            }
            if let Some(done) = stack.pop() {
                attach(done, &mut stack, &mut root);
            }
            index = if end < chars.len() { end + 1 } else { end };
        } else {
            let (element, next, self_closing) = parse_start_tag(&chars, index);
            index = next;
            if self_closing {
                attach(element, &mut stack, &mut root);
            } else {
                stack.push(element);
            }
        }
    }
    while let Some(done) = stack.pop() {
        attach(done, &mut stack, &mut root);
    }
    root
}

fn attach(done: Element, stack: &mut [Element], root: &mut Element) {
    match stack.last_mut() {
        Some(top) => top.children.push(done),
        None => root.children.push(done),
    }
}

/// Parse `<tag attr="value" ...>` starting at `start` (which must be `<`).
/// Returns the element, the index after the tag and whether it was self-closing.
fn parse_start_tag(chars: &[char], start: usize) -> (Element, usize, bool) {
    let mut index = start + 1;
    let mut tag = String::new();
    while index < chars.len() && !chars[index].is_whitespace() && !matches!(chars[index], '>' | '/')
    {
        tag.push(chars[index]);
        index += 1;
    }
    let mut attrs = Vec::new();
    loop {
        while index < chars.len() && chars[index].is_whitespace() {
            index += 1;
        }
        if index >= chars.len() {
            break;
        }
        if chars[index] == '>' {
            index += 1;
            break;
        }
        if chars[index] == '/' {
            index += 1;
            if index < chars.len() && chars[index] == '>' {
                index += 1;
            }
            return (
                Element {
                    tag,
                    attrs,
                    ..Element::default()
                },
                index,
                true,
            );
        }
        let mut name = String::new();
        while index < chars.len()
            && !chars[index].is_whitespace()
            && !matches!(chars[index], '=' | '>' | '/')
        {
            name.push(chars[index]);
            index += 1;
        }
        while index < chars.len() && chars[index].is_whitespace() {
            index += 1;
        }
        let mut value = String::new();
        if index < chars.len() && chars[index] == '=' {
            index += 1;
            while index < chars.len() && chars[index].is_whitespace() {
                index += 1;
            }
            if index < chars.len() && (chars[index] == '"' || chars[index] == '\'') {
                let quote = chars[index];
                index += 1;
                let mut raw = String::new();
                while index < chars.len() && chars[index] != quote {
                    raw.push(chars[index]);
                    index += 1;
                }
                if index < chars.len() {
                    index += 1;
                }
                value = unescape(&raw);
            } else {
                let mut raw = String::new();
                while index < chars.len() && !chars[index].is_whitespace() && chars[index] != '>' {
                    raw.push(chars[index]);
                    index += 1;
                }
                value = unescape(&raw);
            }
        } else if name.is_empty() {
            // Unknown character with no name consumed: guarantee progress.
            index += 1;
        }
        if !name.is_empty() {
            attrs.push((name, value));
        }
    }
    (
        Element {
            tag,
            attrs,
            ..Element::default()
        },
        index,
        false,
    )
}

fn unescape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(position) = rest.find('&') {
        out.push_str(&rest[..position]);
        let tail = &rest[position..];
        if let Some(end) = tail.find(';') {
            if let Some(decoded) = decode_entity(&tail[1..end]) {
                out.push(decoded);
                rest = &tail[end + 1..];
                continue;
            }
        }
        out.push('&');
        rest = &tail[1..];
    }
    out.push_str(rest);
    out
}

fn decode_entity(entity: &str) -> Option<char> {
    match entity {
        "amp" => Some('&'),
        "lt" => Some('<'),
        "gt" => Some('>'),
        "quot" => Some('"'),
        "apos" => Some('\''),
        _ => {
            let code = entity.strip_prefix('#')?;
            let number = match code.strip_prefix('x').or_else(|| code.strip_prefix('X')) {
                Some(hex) => u32::from_str_radix(hex, 16).ok()?,
                None => code.parse::<u32>().ok()?,
            };
            char::from_u32(number)
        }
    }
}

// ---------------------------------------------------------------------------
// Styles and colors
// ---------------------------------------------------------------------------

/// All `<style>` elements of a values XML document, in document order.
///
/// Styles without a non-empty `name` are skipped. `<item>` children become
/// [`StyleItem`]s; the namespace prefix of the attribute name is preserved.
pub fn parse_styles(xml: &str) -> Vec<Style> {
    let document = parse_document(xml);
    let mut out = Vec::new();
    collect_styles(&document, &mut out);
    out
}

fn collect_styles(element: &Element, out: &mut Vec<Style>) {
    for child in &element.children {
        if local_name(&child.tag) == "style" {
            if let Some(name) = child.attr("name").map(str::trim) {
                if !name.is_empty() {
                    let parents = parent_chain(name, child.attr("parent"));
                    let items = child
                        .children
                        .iter()
                        .filter(|item| local_name(&item.tag) == "item")
                        .filter_map(|item| {
                            let item_name = item.attr("name")?.trim();
                            if item_name.is_empty() {
                                return None;
                            }
                            Some(StyleItem {
                                name: item_name.to_string(),
                                value: unescape(item.text.trim()),
                            })
                        })
                        .collect();
                    out.push(Style {
                        name: name.to_string(),
                        parents,
                        items,
                    });
                }
            }
        }
        collect_styles(child, out);
    }
}

/// Resolve the ancestor chain of a style, nearest first.
///
/// An explicit `parent` wins (an empty one means "no parent"); without one the
/// parent is implied by the style's own dotted name. The chosen name is then
/// expanded into its dotted prefixes, matching how Android resolves implicit
/// inheritance.
fn parent_chain(style_name: &str, explicit: Option<&str>) -> Vec<String> {
    let base = match explicit {
        Some(parent) => {
            let parent = parent.trim();
            if parent.is_empty() {
                return Vec::new();
            }
            strip_style_reference(parent).to_string()
        }
        None => match style_name.rfind('.') {
            Some(position) => style_name[..position].to_string(),
            None => return Vec::new(),
        },
    };
    let mut chain = Vec::new();
    let mut current = base.as_str();
    loop {
        chain.push(current.to_string());
        match current.rfind('.') {
            Some(position) => current = &current[..position],
            None => break,
        }
    }
    chain
}

fn strip_style_reference(value: &str) -> &str {
    for prefix in ["@*android:style/", "@android:style/", "@style/"] {
        if let Some(rest) = value.strip_prefix(prefix) {
            return rest;
        }
    }
    value
}

/// All `<color>` elements of a values XML document, in document order.
///
/// Colors without a non-empty `name` are skipped.
pub fn parse_colors(xml: &str) -> Vec<ColorEntry> {
    let document = parse_document(xml);
    let mut out = Vec::new();
    collect_colors(&document, &mut out);
    out
}

fn collect_colors(element: &Element, out: &mut Vec<ColorEntry>) {
    for child in &element.children {
        if local_name(&child.tag) == "color" {
            if let Some(name) = child.attr("name").map(str::trim) {
                if !name.is_empty() {
                    out.push(ColorEntry {
                        name: name.to_string(),
                        value: unescape(child.text.trim()),
                    });
                }
            }
        }
        collect_colors(child, out);
    }
}

/// Value of `attribute` in `style` or its ancestors, nearest definition first.
///
/// When an attribute is declared more than once in one style the last
/// declaration wins, matching Android resource merging. Cycles in parent
/// chains are tolerated.
pub fn resolve_attribute(styles: &[Style], style: &str, attribute: &str) -> Option<String> {
    let mut queue: VecDeque<String> = VecDeque::new();
    let mut visited: HashSet<String> = HashSet::new();
    queue.push_back(style.to_string());
    while let Some(current) = queue.pop_front() {
        if !visited.insert(current.clone()) {
            continue;
        }
        let Some(found) = styles.iter().find(|candidate| candidate.name == current) else {
            continue;
        };
        if let Some(item) = found.items.iter().rev().find(|item| item.name == attribute) {
            return Some(item.value.clone());
        }
        for parent in &found.parents {
            queue.push_back(parent.clone());
        }
    }
    None
}

/// Consistency problems in a parsed set of styles and colors.
///
/// Reports, in a stable order: duplicate style names, a style's direct parent
/// missing from `styles`, `@color/...` references (in items and color values)
/// missing from `colors`, and item values that look like a color literal but
/// are not valid `#RGB`/`#ARGB`/`#RRGGBB`/`#AARRGGBB` hex.
///
/// Parents inherited from the framework or libraries are not part of these
/// files, so they are reported as missing too; treat the list as advisory.
pub fn validate(styles: &[Style], colors: &[ColorEntry]) -> Vec<String> {
    let mut messages = Vec::new();
    let known_styles: HashSet<&str> = styles.iter().map(|style| style.name.as_str()).collect();
    let known_colors: HashSet<&str> = colors.iter().map(|color| color.name.as_str()).collect();

    let mut counts: HashMap<&str, usize> = HashMap::new();
    for style in styles {
        *counts.entry(style.name.as_str()).or_insert(0) += 1;
    }
    let mut reported: HashSet<&str> = HashSet::new();
    for style in styles {
        let count = counts.get(style.name.as_str()).copied().unwrap_or(0);
        if count > 1 && reported.insert(style.name.as_str()) {
            messages.push(format!(
                "duplicate style name '{}' ({} definitions)",
                style.name, count
            ));
        }
    }

    for style in styles {
        if let Some(parent) = style.parents.first() {
            if !known_styles.contains(parent.as_str()) {
                messages.push(format!(
                    "style '{}' has unknown parent '{}'",
                    style.name, parent
                ));
            }
        }
        for item in &style.items {
            if let Some(reference) = color_reference(&item.value) {
                if !known_colors.contains(reference) {
                    messages.push(format!(
                        "style '{}' item '{}' references missing color '@color/{}'",
                        style.name, item.name, reference
                    ));
                }
            }
            if item.value.trim().starts_with('#') && !is_valid_hex_color(&item.value) {
                messages.push(format!(
                    "style '{}' item '{}' has invalid color literal '{}'",
                    style.name,
                    item.name,
                    item.value.trim()
                ));
            }
        }
    }

    for color in colors {
        if let Some(reference) = color_reference(&color.value) {
            if !known_colors.contains(reference) {
                messages.push(format!(
                    "color '{}' references missing color '@color/{}'",
                    color.name, reference
                ));
            }
        }
    }

    messages
}

/// The name of a local `@color/name` reference, if the value is one.
fn color_reference(value: &str) -> Option<&str> {
    let rest = value.trim().strip_prefix("@color/")?;
    if rest.is_empty() {
        None
    } else {
        Some(rest)
    }
}

fn is_valid_hex_color(value: &str) -> bool {
    let Some(hex) = value.trim().strip_prefix('#') else {
        return false;
    };
    matches!(hex.chars().count(), 3 | 4 | 6 | 8) && hex.chars().all(|ch| ch.is_ascii_hexdigit())
}

#[cfg(test)]
mod tests {
    use super::*;

    const THEMES: &str = r##"<?xml version="1.0" encoding="utf-8"?>
<resources xmlns:android="http://schemas.android.com/apk/res/android">

    <!-- Base application theme. -->
    <style name="Theme.MyApp" parent="Theme.MaterialComponents.DayNight.NoActionBar">
        <item name="colorPrimary">@color/brand_primary</item>
        <item name="android:statusBarColor">@color/brand_dark</item>
        <item name="android:windowLightStatusBar">true</item>
    </style>

    <style name="Theme.MyApp.Splash" parent="Theme.MyApp">
        <item name="android:windowBackground">@drawable/splash</item>
    </style>

    <style name="Widget.MyApp.Button">
        <item name="android:textColor">@color/on_primary</item>
    </style>
</resources>
"##;

    const COLORS: &str = r##"<?xml version="1.0" encoding="utf-8"?>
<resources>
    <!-- Brand palette -->
    <color name="brand_primary">#FF6200EE</color>
    <color name="brand_dark">#FF3700B3</color>
    <color name="on_primary">#FFFFFFFF</color>
    <dimen name="spacing">8dp</dimen>
</resources>
"##;

    fn names(styles: &[Style]) -> Vec<&str> {
        styles.iter().map(|style| style.name.as_str()).collect()
    }

    #[test]
    fn parses_realistic_themes_xml() {
        let styles = parse_styles(THEMES);
        assert_eq!(
            names(&styles),
            vec!["Theme.MyApp", "Theme.MyApp.Splash", "Widget.MyApp.Button"]
        );
        assert_eq!(styles[0].items.len(), 3);
        assert_eq!(styles[0].items[0].name, "colorPrimary");
        assert_eq!(styles[0].items[0].value, "@color/brand_primary");
        assert_eq!(styles[0].items[1].name, "android:statusBarColor");
        assert_eq!(styles[0].items[1].value, "@color/brand_dark");
        assert_eq!(styles[0].items[2].value, "true");
    }

    #[test]
    fn explicit_parent_is_expanded_into_chain() {
        let styles = parse_styles(THEMES);
        assert_eq!(
            styles[0].parents,
            vec![
                "Theme.MaterialComponents.DayNight.NoActionBar",
                "Theme.MaterialComponents.DayNight",
                "Theme.MaterialComponents",
                "Theme",
            ]
        );
        assert_eq!(styles[1].parents, vec!["Theme.MyApp", "Theme"]);
    }

    #[test]
    fn implicit_parent_comes_from_dotted_name() {
        let styles = parse_styles(THEMES);
        assert_eq!(styles[2].parents, vec!["Widget.MyApp", "Widget"]);
    }

    #[test]
    fn empty_parent_stops_inheritance() {
        let styles =
            parse_styles(r##"<style name="Theme.Flat" parent=""><item name="a">1</item></style>"##);
        assert_eq!(styles.len(), 1);
        assert!(styles[0].parents.is_empty());
    }

    #[test]
    fn style_reference_parent_is_unwrapped() {
        let styles = parse_styles(
            r##"<resources>
                <style name="Theme.App" parent="@style/Theme.Base"/>
                <style name="Theme.Fw" parent="@android:style/Theme.Material"/>
            </resources>"##,
        );
        assert_eq!(styles[0].parents, vec!["Theme.Base", "Theme"]);
        assert_eq!(styles[1].parents, vec!["Theme.Material", "Theme"]);
    }

    #[test]
    fn attribute_order_and_quotes_do_not_matter() {
        let styles = parse_styles(
            r##"<resources>
                <style parent="Theme.Base" name="Theme.Ordered">
                    <item name="a">1</item>
                </style>
                <style name='Theme.Single' parent='Theme.Ordered'/>
            </resources>"##,
        );
        assert_eq!(styles[0].name, "Theme.Ordered");
        assert_eq!(styles[0].parents[0], "Theme.Base");
        assert_eq!(styles[1].name, "Theme.Single");
        assert_eq!(styles[1].parents[0], "Theme.Ordered");
        assert!(styles[1].items.is_empty());
    }

    #[test]
    fn comments_and_declarations_are_ignored() {
        let styles = parse_styles(
            r##"<?xml version="1.0" encoding="utf-8"?>
            <resources>
                <!-- <style name="Fake"><item name="x">1</item></style> -->
                <style name="Real"><!-- inline --><item name="a">v</item></style>
            </resources>"##,
        );
        assert_eq!(names(&styles), vec!["Real"]);
        assert_eq!(styles[0].items.len(), 1);
        assert_eq!(styles[0].items[0].value, "v");
    }

    #[test]
    fn cdata_is_text_not_markup() {
        let xml = r##"<resources><![CDATA[<style name="Fake"><item name="x">1</item></style>]]></resources>"##;
        assert!(parse_styles(xml).is_empty());
    }

    #[test]
    fn entities_in_values_are_decoded() {
        let styles = parse_styles(
            r##"<resources><style name="A"><item name="label">&lt;b&gt; &amp; &#35;FF0000</item></style></resources>"##,
        );
        assert_eq!(styles[0].items[0].value, "<b> & #FF0000");
    }

    #[test]
    fn style_without_name_is_skipped() {
        let styles = parse_styles(
            r##"<resources><style parent="Theme.Base"><item name="a">1</item></style></resources>"##,
        );
        assert!(styles.is_empty());
    }

    #[test]
    fn parses_colors_and_ignores_other_resources() {
        let colors = parse_colors(COLORS);
        assert_eq!(colors.len(), 3);
        assert_eq!(
            colors[0],
            ColorEntry {
                name: "brand_primary".into(),
                value: "#FF6200EE".into()
            }
        );
        assert_eq!(colors[2].name, "on_primary");
        assert_eq!(colors[2].value, "#FFFFFFFF");
    }

    #[test]
    fn color_values_are_unescaped() {
        let colors = parse_colors(
            r##"<resources><color name="amp">&#35;FF0000 &amp; more</color></resources>"##,
        );
        assert_eq!(colors[0].value, "#FF0000 & more");
    }

    #[test]
    fn night_mode_variant_values_are_kept_apart() {
        let day = parse_styles(
            r##"<resources>
                <style name="Theme.MyApp" parent="Theme.MaterialComponents.DayNight.NoActionBar">
                    <item name="android:windowBackground">#FFFFFFFF</item>
                </style>
            </resources>"##,
        );
        let night = parse_styles(
            r##"<resources>
                <style name="Theme.MyApp" parent="Theme.MaterialComponents.DayNight.NoActionBar">
                    <item name="android:windowBackground">#FF000000</item>
                </style>
            </resources>"##,
        );
        assert_eq!(day[0].items[0].value, "#FFFFFFFF");
        assert_eq!(night[0].items[0].value, "#FF000000");
        let mut merged = day.clone();
        merged.extend(night);
        assert!(validate(&merged, &[])
            .iter()
            .any(|message| message.contains("duplicate style name 'Theme.MyApp'")));
    }

    #[test]
    fn resolve_attribute_returns_own_item() {
        let styles = parse_styles(THEMES);
        assert_eq!(
            resolve_attribute(&styles, "Theme.MyApp", "colorPrimary").as_deref(),
            Some("@color/brand_primary")
        );
    }

    #[test]
    fn resolve_attribute_walks_parent_chain() {
        let styles = parse_styles(
            r##"<resources>
                <style name="Theme.App" parent="Theme.Base">
                    <item name="android:windowBackground">@color/bg</item>
                </style>
                <style name="Theme.Base">
                    <item name="android:textColor">@color/text</item>
                </style>
            </resources>"##,
        );
        assert_eq!(
            resolve_attribute(&styles, "Theme.App", "android:textColor").as_deref(),
            Some("@color/text")
        );
        assert_eq!(
            resolve_attribute(&styles, "Theme.App", "android:windowBackground").as_deref(),
            Some("@color/bg")
        );
    }

    #[test]
    fn resolve_attribute_uses_expanded_prefixes() {
        let styles = parse_styles(
            r##"<resources>
                <style name="Child" parent="Grand.Middle">
                    <item name="a">own</item>
                </style>
                <style name="Grand">
                    <item name="b">grand</item>
                </style>
            </resources>"##,
        );
        // Grand.Middle is not defined, but the chain still reaches Grand.
        assert_eq!(
            resolve_attribute(&styles, "Child", "b").as_deref(),
            Some("grand")
        );
        assert_eq!(
            resolve_attribute(&styles, "Child", "a").as_deref(),
            Some("own")
        );
        assert_eq!(resolve_attribute(&styles, "Child", "missing"), None);
    }

    #[test]
    fn resolve_attribute_last_item_wins() {
        let styles = parse_styles(
            r##"<resources><style name="A">
                <item name="color">#111</item>
                <item name="color">#222</item>
            </style></resources>"##,
        );
        assert_eq!(
            resolve_attribute(&styles, "A", "color").as_deref(),
            Some("#222")
        );
    }

    #[test]
    fn resolve_attribute_survives_cycles() {
        let styles = parse_styles(
            r##"<resources>
                <style name="A" parent="B"/>
                <style name="B" parent="A"/>
            </resources>"##,
        );
        assert_eq!(resolve_attribute(&styles, "A", "missing"), None);
        assert_eq!(resolve_attribute(&styles, "A", "color"), None);
    }

    #[test]
    fn resolve_attribute_unknown_style_returns_none() {
        let styles = parse_styles(THEMES);
        assert_eq!(
            resolve_attribute(&styles, "Theme.Nope", "colorPrimary"),
            None
        );
    }

    #[test]
    fn validate_flags_missing_parent() {
        let styles = parse_styles(
            r##"<resources>
                <style name="Theme.App" parent="Theme.Missing"/>
                <style name="Orphan.Child"/>
            </resources>"##,
        );
        let messages = validate(&styles, &[]);
        assert!(messages
            .iter()
            .any(|message| message.contains("unknown parent 'Theme.Missing'")));
        assert!(messages
            .iter()
            .any(|message| message.contains("unknown parent 'Orphan'")));
        assert_eq!(messages.len(), 2);
    }

    #[test]
    fn validate_flags_missing_color_reference() {
        let styles = parse_styles(
            r##"<resources><style name="App">
                <item name="android:textColor">@color/ghost</item>
                <item name="android:colorAccent">@android:color/white</item>
            </style></resources>"##,
        );
        let messages = validate(&styles, &[]);
        assert_eq!(messages.len(), 1, "{messages:?}");
        assert!(messages[0].contains("missing color '@color/ghost'"));
        assert!(messages[0].contains("android:textColor"));
    }

    #[test]
    fn validate_flags_missing_color_in_color_value() {
        let colors =
            parse_colors(r##"<resources><color name="alias">@color/absent</color></resources>"##);
        let messages = validate(&[], &colors);
        assert_eq!(messages.len(), 1);
        assert!(messages[0].contains("color 'alias' references missing color '@color/absent'"));
    }

    #[test]
    fn validate_flags_duplicate_style_names_once() {
        let styles = parse_styles(
            r##"<resources>
                <style name="Theme.Dup"><item name="a">1</item></style>
                <style name="Theme.Other"/>
                <style name="Theme.Dup"><item name="a">2</item></style>
                <style name="Theme.Dup"/>
            </resources>"##,
        );
        let messages = validate(&styles, &[]);
        let duplicates: Vec<&String> = messages
            .iter()
            .filter(|message| message.contains("duplicate style name"))
            .collect();
        assert_eq!(duplicates.len(), 1);
        assert!(duplicates[0].contains("Theme.Dup"));
        assert!(duplicates[0].contains("3 definitions"));
    }

    #[test]
    fn validate_flags_invalid_hex_literals() {
        let styles = parse_styles(
            r##"<resources><style name="Colors">
                <item name="bad_short">#12345</item>
                <item name="bad_chars">#GGGGGG</item>
                <item name="ok_rgb">#ABC</item>
                <item name="ok_argb">#AABBCCDD</item>
                <item name="not_a_color">@color/x</item>
            </style></resources>"##,
        );
        let messages: Vec<String> = validate(&styles, &[])
            .into_iter()
            .filter(|message| message.contains("invalid color literal"))
            .collect();
        assert_eq!(messages.len(), 2, "{messages:?}");
        assert!(messages.iter().any(|message| message.contains("bad_short")));
        assert!(messages.iter().any(|message| message.contains("bad_chars")));
    }

    #[test]
    fn validate_accepts_consistent_theme() {
        let styles = parse_styles(
            r##"<resources>
                <style name="Base"><item name="android:textColor">@color/text</item></style>
                <style name="App" parent="Base"><item name="android:background">#FF112233</item></style>
            </resources>"##,
        );
        let colors =
            parse_colors(r##"<resources><color name="text">#FF000000</color></resources>"##);
        assert_eq!(validate(&styles, &colors), Vec::<String>::new());
    }

    #[test]
    fn unquoted_attribute_values_are_tolerated() {
        let styles = parse_styles("<style name=A parent=B></style>");
        assert_eq!(styles.len(), 1);
        assert_eq!(styles[0].name, "A");
        assert_eq!(styles[0].parents, vec!["B"]);
    }

    #[test]
    fn malformed_xml_never_panics() {
        let snippets = [
            "",
            "<",
            "<resources",
            "<resources><style name=\"A\"><item name=\"android:textColor\">",
            "<!-- unterminated comment",
            "<style name='unterminated>text",
            "<resources><style name=\"A\" parent=\"B\"",
            "<resources><style name=\"A\"><item name=\"x\">&bogus;&#xZZ;</item></style></resources>",
            "<resources><color name=\"c\">#fff</color",
            "<style name=\"A\" parent=\"\"/><style name=\"B\" parent=\"A\"/>",
            "]]><<>>&&;;",
            "<style name=\"Cycle\" parent=\"Cycle\"/>",
            "<item name=\"orphan\">v</item>",
        ];
        for snippet in snippets {
            let styles = parse_styles(snippet);
            let colors = parse_colors(snippet);
            let _ = validate(&styles, &colors);
            for style in &styles {
                let _ = resolve_attribute(&styles, &style.name, "android:textColor");
            }
        }
    }
}
