//! Theme inheritance explorer.
//!
//! Parses `<style>` blocks from a values XML file and traces one attribute
//! through the child theme, its parent chain and finally the platform
//! default. Parent links follow Android's rule: an explicit `parent`
//! attribute wins, otherwise the dotted name implies one (`Theme.App` ->
//! `Theme`). The scanner is tolerant: unknown tags are skipped, single and
//! double quotes are accepted, and malformed input never panics.

use std::collections::{BTreeMap, HashSet};

/// One `<style>` element and the items declared directly inside it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Theme {
    pub name: String,
    /// Effective parent: explicit attribute first, dotted-name prefix second.
    pub parent: Option<String>,
    pub items: Vec<(String, String)>,
}

/// A tag as read from the document, before any element-specific handling.
struct Tag {
    name: String,
    closing: bool,
    self_closing: bool,
    attrs: Vec<(String, String)>,
}

impl Tag {
    fn attr(&self, name: &str) -> Option<&str> {
        self.attrs
            .iter()
            .find(|(key, _)| key == name)
            .map(|(_, value)| value.as_str())
    }
}

// ---------------------------------------------------------------------------
// Tolerant XML scanning
// ---------------------------------------------------------------------------

fn matches_at(chars: &[char], at: usize, needle: &str) -> bool {
    let mut index = at;
    for expected in needle.chars() {
        if chars.get(index) != Some(&expected) {
            return false;
        }
        index += 1;
    }
    true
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

/// XML name characters that matter for style files (`style`, `item`,
/// `android:name`, ...). Anything else ends the token.
fn is_name_char(ch: char) -> bool {
    ch.is_alphanumeric() || matches!(ch, ':' | '_' | '-' | '.')
}

/// The part of an XML name after the last `:`.
fn local_name(name: &str) -> &str {
    name.rsplit(':').next().unwrap_or(name)
}

/// Read one tag starting at `chars[start] == '<'`.
///
/// Returns the tag and the index just past its `>`. `None` means the input is
/// not a tag we can read (for example a stray `<` in text).
fn parse_tag(chars: &[char], start: usize) -> Option<(Tag, usize)> {
    let mut index = start + 1;
    let closing = chars.get(index) == Some(&'/');
    if closing {
        index += 1;
    }

    let name_start = index;
    while index < chars.len() && is_name_char(chars[index]) {
        index += 1;
    }
    if index == name_start {
        return None;
    }
    let name: String = chars[name_start..index].iter().collect();

    let mut attrs = Vec::new();
    let mut self_closing = false;
    loop {
        while index < chars.len() && chars[index].is_ascii_whitespace() {
            index += 1;
        }
        match chars.get(index) {
            None => break,
            Some('>') => {
                index += 1;
                break;
            }
            Some('/') => {
                self_closing = true;
                index += 1;
            }
            Some(_) => {
                let key_start = index;
                while index < chars.len() && is_name_char(chars[index]) {
                    index += 1;
                }
                if index == key_start {
                    // Punctuation we do not understand: skip it and retry.
                    index += 1;
                    continue;
                }
                let key: String = chars[key_start..index].iter().collect();

                while index < chars.len() && chars[index].is_ascii_whitespace() {
                    index += 1;
                }
                if chars.get(index) != Some(&'=') {
                    // Valueless attribute: keep the name with an empty value.
                    attrs.push((key, String::new()));
                    continue;
                }
                index += 1;
                while index < chars.len() && chars[index].is_ascii_whitespace() {
                    index += 1;
                }

                let Some(&quote) = chars.get(index) else {
                    break;
                };
                if quote != '"' && quote != '\'' {
                    // Unquoted value: ends at whitespace or the tag close.
                    let value_start = index;
                    while index < chars.len()
                        && !chars[index].is_ascii_whitespace()
                        && chars[index] != '>'
                    {
                        index += 1;
                    }
                    attrs.push((key, chars[value_start..index].iter().collect()));
                    continue;
                }

                index += 1;
                let value_start = index;
                while index < chars.len() && chars[index] != quote {
                    index += 1;
                }
                attrs.push((key, chars[value_start..index].iter().collect()));
                if index < chars.len() {
                    index += 1;
                }
            }
        }
    }

    Some((
        Tag {
            name,
            closing,
            self_closing,
            attrs,
        },
        index,
    ))
}

fn finish_item(current: &mut Option<Theme>, item: &mut Option<(String, String)>) {
    let Some((name, value)) = item.take() else {
        return;
    };
    if let Some(theme) = current.as_mut() {
        theme.items.push((name, value.trim().to_string()));
    }
}

fn finish_theme(themes: &mut Vec<Theme>, current: &mut Option<Theme>) {
    if let Some(theme) = current.take() {
        themes.push(theme);
    }
}

fn apply_tag(
    themes: &mut Vec<Theme>,
    current: &mut Option<Theme>,
    item: &mut Option<(String, String)>,
    tag: Tag,
) {
    let name = local_name(&tag.name);
    if tag.closing {
        match name {
            "item" => finish_item(current, item),
            "style" => {
                finish_item(current, item);
                finish_theme(themes, current);
            }
            _ => {}
        }
        return;
    }

    match name {
        "style" => {
            // A style cannot nest inside another: close whatever was open.
            finish_item(current, item);
            finish_theme(themes, current);
            let style_name = tag.attr("name").map(str::trim).unwrap_or("");
            if !style_name.is_empty() {
                *current = Some(Theme {
                    name: style_name.to_string(),
                    parent: tag
                        .attr("parent")
                        .map(str::trim)
                        .filter(|parent| !parent.is_empty())
                        .map(str::to_string),
                    items: Vec::new(),
                });
            }
            if tag.self_closing {
                finish_theme(themes, current);
            }
        }
        "item" => {
            finish_item(current, item);
            let Some(item_name) = tag
                .attr("name")
                .map(str::trim)
                .filter(|name| !name.is_empty())
            else {
                return;
            };
            *item = Some((item_name.to_string(), String::new()));
            if tag.self_closing {
                finish_item(current, item);
            }
        }
        _ => {}
    }
}

// ---------------------------------------------------------------------------
// Public API
// ---------------------------------------------------------------------------

/// Parse every `<style>` in `text`, sorted by name.
///
/// `parent` is the effective parent: the explicit `parent` attribute when
/// present, otherwise the dotted-name prefix. Items keep document order and
/// their text is trimmed.
pub fn parse(text: &str) -> Vec<Theme> {
    let chars: Vec<char> = text.chars().collect();
    let mut themes: Vec<Theme> = Vec::new();
    let mut current: Option<Theme> = None;
    let mut item: Option<(String, String)> = None;
    let mut pos = 0;

    while pos < chars.len() {
        let Some(offset) = chars[pos..].iter().position(|&ch| ch == '<') else {
            // Trailing text still belongs to an item left open at EOF.
            if let Some((_, value)) = item.as_mut() {
                value.extend(chars[pos..].iter());
            }
            break;
        };
        let start = pos + offset;
        if let Some((_, value)) = item.as_mut() {
            value.extend(chars[pos..start].iter());
        }

        if matches_at(&chars, start, "<!--") {
            pos = skip_past(&chars, start + 4, "-->");
            continue;
        }
        if matches_at(&chars, start, "<![CDATA[") {
            // CDATA is text for the item being read, not markup.
            let content_start = start + "<![CDATA[".len();
            match find_seq(&chars, content_start, "]]>") {
                Some(end) => {
                    if let Some((_, value)) = item.as_mut() {
                        value.extend(chars[content_start..end].iter());
                    }
                    pos = end + 3;
                }
                None => {
                    if let Some((_, value)) = item.as_mut() {
                        value.extend(chars[content_start..].iter());
                    }
                    pos = chars.len();
                }
            }
            continue;
        }
        if matches_at(&chars, start, "<?") {
            pos = skip_past(&chars, start + 2, "?>");
            continue;
        }
        if matches_at(&chars, start, "<!") {
            // DOCTYPE and other declarations: skip to their closing '>'.
            pos = chars[start..]
                .iter()
                .position(|&ch| ch == '>')
                .map_or(chars.len(), |end| start + end + 1);
            continue;
        }

        let Some((tag, end)) = parse_tag(&chars, start) else {
            // Not a tag we understand; treat '<' as text and keep scanning.
            pos = start + 1;
            continue;
        };
        apply_tag(&mut themes, &mut current, &mut item, tag);
        pos = end;
    }

    // An item whose closing tag is missing still carries useful text.
    finish_item(&mut current, &mut item);
    finish_theme(&mut themes, &mut current);

    // Only fill in the implied parent when the style did not name one.
    for theme in &mut themes {
        if theme.parent.is_none() {
            theme.parent = dotted_parent(&theme.name);
        }
    }

    // Sorted so callers get a stable catalogue regardless of document order.
    themes.sort_by(|left, right| left.name.cmp(&right.name));
    themes
}

/// Android infers a parent from the dotted name unless one is explicit.
///
/// `Theme.App` inherits `Theme`; a name without a dot has no implied parent.
fn dotted_parent(name: &str) -> Option<String> {
    match name.rsplit_once('.') {
        Some((prefix, _)) if !prefix.is_empty() => Some(prefix.to_string()),
        _ => None,
    }
}

/// The inheritance chain for `name`: the theme itself, then each known
/// ancestor, nearest first.
///
/// The walk is cycle-safe: a malformed file where `A` inherits `B` and `B`
/// inherits `A` still terminates. It also stops at the last theme present in
/// `themes`; framework parents are not in the file, so they are not returned.
pub fn chain<'a>(themes: &'a [Theme], name: &str) -> Vec<&'a Theme> {
    let mut by_name: BTreeMap<&str, &Theme> = BTreeMap::new();
    for theme in themes {
        // First definition wins so duplicate names stay deterministic.
        by_name.entry(theme.name.as_str()).or_insert(theme);
    }

    let mut out = Vec::new();
    let mut visited = HashSet::new();
    let mut current = name;
    while visited.insert(current) {
        let Some(theme) = by_name.get(current).copied() else {
            break;
        };
        out.push(theme);
        let Some(parent) = theme.parent.as_deref() else {
            break;
        };
        current = parent;
    }
    out
}

/// Value of `attribute` nearest to `name` in the inheritance chain.
///
/// Within one theme the last declaration wins, matching Android resource
/// merging. The platform default is not consulted: `None` means no theme in
/// the chain declares the attribute.
pub fn resolve(themes: &[Theme], name: &str, attribute: &str) -> Option<String> {
    for theme in chain(themes, name) {
        if let Some((_, value)) = theme
            .items
            .iter()
            .rev()
            .find(|(key, _)| key == attribute)
        {
            return Some(value.clone());
        }
    }
    None
}

/// Framework value for `attribute`, used when no theme declares it.
///
/// These are the Material baseline values the explorer shows at the end of
/// the chain; unknown attributes have no platform entry.
pub fn platform_default(attribute: &str) -> Option<&'static str> {
    match attribute {
        "colorPrimary" => Some("#FF6200EE"),
        "colorPrimaryDark" => Some("#FF3700B3"),
        "colorAccent" => Some("#FF03DAC5"),
        "colorSecondary" => Some("#FF03DAC5"),
        "textColorPrimary" => Some("#FF000000"),
        "textColorSecondary" => Some("#FF000000"),
        "textSize" => Some("14sp"),
        "windowBackground" => Some("#FFFFFFFF"),
        _ => None,
    }
}

/// One line per theme in the chain, then the platform default when known.
///
/// A theme that declares `attribute` shows its value; otherwise the line says
/// `not defined` so the explorer can show where the value finally comes from.
pub fn trace(themes: &[Theme], name: &str, attribute: &str) -> Vec<String> {
    let mut lines = Vec::new();
    for theme in chain(themes, name) {
        match theme.items.iter().rev().find(|(key, _)| key == attribute) {
            Some((_, value)) => lines.push(format!("{}: {} (defined)", theme.name, value)),
            None => lines.push(format!("{}: not defined", theme.name)),
        }
    }
    if let Some(value) = platform_default(attribute) {
        lines.push(format!("platform default: {value}"));
    }
    lines
}

/// Header line for the explorer: chain size and distinct attributes offered.
///
/// Attributes are counted by name: a parent re-declaring an attribute does
/// not change how many attributes the chain can resolve.
pub fn summary(themes: &[Theme], name: &str) -> String {
    let chain = chain(themes, name);
    let mut attributes = HashSet::new();
    for theme in &chain {
        for (attribute, _) in &theme.items {
            attributes.insert(attribute.as_str());
        }
    }
    format!(
        "{}: {} theme(s) in the chain, {} attribute(s)",
        name,
        chain.len(),
        attributes.len()
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn theme(name: &str, parent: Option<&str>, items: &[(&str, &str)]) -> Theme {
        Theme {
            name: name.to_string(),
            parent: parent.map(str::to_string),
            items: items
                .iter()
                .map(|(key, value)| (key.to_string(), value.to_string()))
                .collect(),
        }
    }

    fn names(themes: &[Theme], start: &str) -> Vec<String> {
        chain(themes, start)
            .iter()
            .map(|theme| theme.name.clone())
            .collect()
    }

    #[test]
    fn parse_reads_two_themes() {
        let themes = parse(
            r#"
            <resources>
                <style name="Theme.App" parent="Theme.Material">
                    <item name="colorPrimary">@color/brand</item>
                    <item name="textSize">16sp</item>
                </style>
                <style name="Theme.Material">
                    <item name="colorPrimary">@color/material</item>
                </style>
            </resources>
            "#,
        );

        assert_eq!(themes.len(), 2);
        assert_eq!(themes[0].name, "Theme.App");
        assert_eq!(themes[0].parent.as_deref(), Some("Theme.Material"));
        assert_eq!(
            themes[0].items,
            vec![
                ("colorPrimary".to_string(), "@color/brand".to_string()),
                ("textSize".to_string(), "16sp".to_string()),
            ]
        );
        assert_eq!(themes[1].name, "Theme.Material");
        // No explicit parent: the dotted name implies one.
        assert_eq!(themes[1].parent.as_deref(), Some("Theme"));
    }

    #[test]
    fn dotted_name_implies_parent() {
        let themes = parse(
            r#"<style name="Theme.App"><item name="colorPrimary">@color/x</item></style>"#,
        );

        assert_eq!(themes.len(), 1);
        assert_eq!(themes[0].parent.as_deref(), Some("Theme"));
    }

    #[test]
    fn explicit_parent_wins() {
        let themes = parse(
            r#"<style name="Theme.App" parent="Theme.Material"><item name="colorPrimary">@color/x</item></style>"#,
        );

        assert_eq!(themes[0].parent.as_deref(), Some("Theme.Material"));
    }

    #[test]
    fn chain_runs_child_to_parent() {
        let themes = vec![
            theme("Theme.App", Some("Theme.Material"), &[]),
            theme("Theme.Material", Some("Theme.Base"), &[]),
            theme("Theme.Base", None, &[]),
        ];

        assert_eq!(
            names(&themes, "Theme.App"),
            vec!["Theme.App", "Theme.Material", "Theme.Base"]
        );
        // A missing ancestor ends the chain instead of inventing a theme.
        assert_eq!(
            names(&themes, "Theme.Material"),
            vec!["Theme.Material", "Theme.Base"]
        );
    }

    #[test]
    fn chain_terminates_on_cycle() {
        let themes = vec![
            theme("Theme.A", Some("Theme.B"), &[]),
            theme("Theme.B", Some("Theme.A"), &[]),
        ];

        assert_eq!(names(&themes, "Theme.A"), vec!["Theme.A", "Theme.B"]);
    }

    #[test]
    fn resolve_prefers_nearest_definition() {
        let themes = vec![
            theme(
                "Theme.App",
                Some("Theme.Material"),
                &[("colorPrimary", "@color/app")],
            ),
            theme(
                "Theme.Material",
                None,
                &[("colorPrimary", "@color/material"), ("textSize", "18sp")],
            ),
        ];

        assert_eq!(
            resolve(&themes, "Theme.App", "colorPrimary").as_deref(),
            Some("@color/app")
        );
        // Not in the child: the parent's value is inherited.
        assert_eq!(
            resolve(&themes, "Theme.App", "textSize").as_deref(),
            Some("18sp")
        );
    }

    #[test]
    fn resolve_returns_none_when_nothing_defines_attribute() {
        let themes = vec![theme(
            "Theme.App",
            Some("Theme.Missing"),
            &[("colorPrimary", "@color/app")],
        )];

        assert_eq!(resolve(&themes, "Theme.App", "textSize"), None);
        assert_eq!(resolve(&themes, "Theme.Unknown", "colorPrimary"), None);
    }

    #[test]
    fn trace_ends_at_platform_default() {
        let themes = vec![
            theme(
                "Theme.App",
                Some("Theme.Material"),
                &[("colorPrimary", "@color/app")],
            ),
            theme("Theme.Material", None, &[]),
        ];

        assert_eq!(
            trace(&themes, "Theme.App", "colorPrimary"),
            vec![
                "Theme.App: @color/app (defined)".to_string(),
                "Theme.Material: not defined".to_string(),
                "platform default: #FF6200EE".to_string(),
            ]
        );
    }

    #[test]
    fn trace_missing_attribute_lists_every_theme() {
        let themes = vec![
            theme("Theme.App", Some("Theme.Material"), &[]),
            theme("Theme.Material", None, &[]),
        ];

        assert_eq!(
            trace(&themes, "Theme.App", "textSize"),
            vec![
                "Theme.App: not defined".to_string(),
                "Theme.Material: not defined".to_string(),
                "platform default: 14sp".to_string(),
            ]
        );
        // Unknown platform attributes still list the chain, without a last line.
        assert_eq!(
            trace(&themes, "Theme.App", "unknownAttr"),
            vec![
                "Theme.App: not defined".to_string(),
                "Theme.Material: not defined".to_string(),
            ]
        );
    }

    #[test]
    fn summary_counts_chain_and_distinct_attributes() {
        let themes = vec![
            theme(
                "Theme.App",
                Some("Theme.Material"),
                &[("colorPrimary", "@color/app"), ("textSize", "16sp")],
            ),
            theme(
                "Theme.Material",
                None,
                &[
                    ("textColorPrimary", "@color/on"),
                    ("colorPrimary", "@color/material"),
                ],
            ),
        ];

        assert_eq!(
            summary(&themes, "Theme.App"),
            "Theme.App: 2 theme(s) in the chain, 3 attribute(s)"
        );
    }

    #[test]
    fn empty_input_stays_empty() {
        let themes = parse("");

        assert!(themes.is_empty());
        assert!(chain(&themes, "Theme.App").is_empty());
        assert_eq!(resolve(&themes, "Theme.App", "colorPrimary"), None);
        assert_eq!(
            summary(&themes, "Theme.App"),
            "Theme.App: 0 theme(s) in the chain, 0 attribute(s)"
        );
        assert_eq!(
            trace(&themes, "Theme.App", "colorPrimary"),
            vec!["platform default: #FF6200EE".to_string()]
        );
    }
}
