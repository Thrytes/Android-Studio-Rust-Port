//! Attribute search for the hierarchy inspector's search view.
//!
//! The inspector shows the selected node's tag attributes as a flat property
//! list. The search box filters that list, so this module owns the matching
//! rules: parse `name="value"` pairs out of the raw tag string, rank matches
//! by where the query hit (name before value), group by namespace and
//! summarize the counts shown in the header.

use std::cmp::Ordering;
use std::collections::BTreeMap;

/// One parsed attribute of a hierarchy node.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Attribute {
    pub name: String,
    pub value: String,
}

/// Parse `name="value"` pairs from a raw tag string.
///
/// Order is preserved because the inspector lists attributes in document
/// order. XML entities are decoded so the search matches what the user reads
/// (`&amp;` in the tag is `&` in the value).
pub fn parse(text: &str) -> Vec<Attribute> {
    let bytes = text.as_bytes();
    let mut attributes = Vec::new();
    let mut cursor = 0;

    while cursor < bytes.len() {
        // Skip tag punctuation, whitespace and anything else that cannot
        // start an attribute name.
        if !is_name_char(bytes[cursor]) {
            cursor += 1;
            continue;
        }

        let name_start = cursor;
        while cursor < bytes.len() && is_name_char(bytes[cursor]) {
            cursor += 1;
        }
        let name = &text[name_start..cursor];

        // XML allows whitespace around the '='.
        let mut after_name = cursor;
        while after_name < bytes.len() && bytes[after_name].is_ascii_whitespace() {
            after_name += 1;
        }
        if after_name >= bytes.len() || bytes[after_name] != b'=' {
            // Not an attribute (the tag name, for example): resume at the
            // next token instead of treating the name as a property.
            cursor = after_name;
            continue;
        }

        after_name += 1;
        while after_name < bytes.len() && bytes[after_name].is_ascii_whitespace() {
            after_name += 1;
        }
        let quote = match bytes.get(after_name) {
            Some(&byte) if byte == b'"' || byte == b'\'' => byte,
            // Unquoted values are not part of the XML shape this view parses.
            _ => {
                cursor = after_name;
                continue;
            }
        };

        let value_start = after_name + 1;
        let mut value_end = value_start;
        while value_end < bytes.len() && bytes[value_end] != quote {
            value_end += 1;
        }

        attributes.push(Attribute {
            name: name.to_string(),
            value: decode_entities(&text[value_start..value_end]),
        });

        // Resume after the closing quote; an unterminated value ends parsing.
        cursor = if value_end < bytes.len() {
            value_end + 1
        } else {
            bytes.len()
        };
    }

    attributes
}

/// Filter attributes by `query`, best matches first.
///
/// Scores: exact name 300, name prefix 200, name substring 100, value
/// substring 50. An empty query returns every attribute sorted by name.
pub fn filter<'a>(attributes: &'a [Attribute], query: &str) -> Vec<&'a Attribute> {
    let query = query.trim().to_lowercase();

    if query.is_empty() {
        let mut all: Vec<&Attribute> = attributes.iter().collect();
        all.sort_by(|a, b| compare_names(&a.name, &b.name));
        return all;
    }

    let mut matches: Vec<(u32, &Attribute)> = attributes
        .iter()
        .filter_map(|attribute| score(attribute, &query).map(|score| (score, attribute)))
        .collect();

    // Highest score first; equal scores fall back to the name so the list
    // stays stable and predictable while the user types.
    matches.sort_by(|(left_score, left), (right_score, right)| {
        right_score
            .cmp(left_score)
            .then_with(|| compare_names(&left.name, &right.name))
    });

    matches
        .into_iter()
        .map(|(_, attribute)| attribute)
        .collect()
}

/// Group attributes by the namespace before ':', sorted for display.
///
/// Attributes without a prefix land in the `""` group. Groups and the
/// attributes inside each group are name-sorted, matching the inspector's
/// property list.
pub fn grouped<'a>(attributes: &[&'a Attribute]) -> Vec<(String, Vec<&'a Attribute>)> {
    let mut groups: BTreeMap<String, Vec<&'a Attribute>> = BTreeMap::new();
    for attribute in attributes {
        groups
            .entry(namespace(&attribute.name).to_string())
            .or_default()
            .push(attribute);
    }

    groups
        .into_iter()
        .map(|(namespace, mut items)| {
            items.sort_by(|a, b| compare_names(&a.name, &b.name));
            (namespace, items)
        })
        .collect()
}

/// Find an attribute by name, ignoring case.
pub fn find<'a>(attributes: &'a [Attribute], name: &str) -> Option<&'a Attribute> {
    let wanted = name.to_lowercase();
    attributes
        .iter()
        .find(|attribute| attribute.name.to_lowercase() == wanted)
}

/// One-line header such as `12 attribute(s): 8 android, 4 app`.
pub fn summary(attributes: &[Attribute]) -> String {
    let mut counts: BTreeMap<&str, usize> = BTreeMap::new();
    for attribute in attributes {
        *counts.entry(namespace(&attribute.name)).or_insert(0) += 1;
    }

    if counts.is_empty() {
        return "0 attribute(s):".to_string();
    }

    let parts: Vec<String> = counts
        .iter()
        .map(|(namespace, count)| {
            // Attributes without a prefix still deserve a visible bucket.
            let label = if namespace.is_empty() {
                "none"
            } else {
                namespace
            };
            format!("{count} {label}")
        })
        .collect();

    format!("{} attribute(s): {}", attributes.len(), parts.join(", "))
}

/// Score a single attribute against an already-lowercased query.
fn score(attribute: &Attribute, query: &str) -> Option<u32> {
    let name = attribute.name.to_lowercase();
    if name == query {
        Some(300)
    } else if name.starts_with(query) {
        Some(200)
    } else if name.contains(query) {
        Some(100)
    } else if attribute.value.to_lowercase().contains(query) {
        Some(50)
    } else {
        None
    }
}

/// Namespace prefix of an attribute name, or `""` when it has none.
fn namespace(name: &str) -> &str {
    match name.split_once(':') {
        Some((prefix, _)) => prefix,
        None => "",
    }
}

/// Case-insensitive name order, with the exact spelling as a tiebreaker.
fn compare_names(a: &str, b: &str) -> Ordering {
    a.to_lowercase()
        .cmp(&b.to_lowercase())
        .then_with(|| a.cmp(b))
}

/// Bytes that may appear in an attribute name (`android:id`, `app:foo_bar`).
fn is_name_char(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || matches!(byte, b':' | b'_' | b'-' | b'.')
}

/// Decode the XML entities that appear in layout attribute values.
///
/// Unknown entities are left untouched so user text such as `&nbsp;` is not
/// silently mangled.
fn decode_entities(text: &str) -> String {
    const ENTITIES: [(&str, char); 4] = [
        ("&amp;", '&'),
        ("&lt;", '<'),
        ("&gt;", '>'),
        ("&quot;", '"'),
    ];

    let mut decoded = String::with_capacity(text.len());
    let mut rest = text;

    while let Some(position) = rest.find('&') {
        decoded.push_str(&rest[..position]);
        let tail = &rest[position..];

        match ENTITIES.iter().find(|(entity, _)| tail.starts_with(entity)) {
            Some((entity, character)) => {
                decoded.push(*character);
                rest = &tail[entity.len()..];
            }
            None => {
                decoded.push('&');
                rest = &tail[1..];
            }
        }
    }

    decoded.push_str(rest);
    decoded
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Vec<Attribute> {
        vec![
            Attribute {
                name: "android:id".into(),
                value: "@+id/title".into(),
            },
            Attribute {
                name: "android:layout_width".into(),
                value: "match_parent".into(),
            },
            Attribute {
                name: "app:layout_width".into(),
                value: "wrap_content".into(),
            },
            Attribute {
                name: "android:text".into(),
                value: "hello id".into(),
            },
        ]
    }

    #[test]
    fn parse_keeps_pairs_in_order() {
        let attributes = parse(
            r#"<node android:id="@+id/title" android:text="Hello" app:visible="true" />"#,
        );

        assert_eq!(attributes.len(), 3);
        assert_eq!(attributes[0].name, "android:id");
        assert_eq!(attributes[0].value, "@+id/title");
        assert_eq!(attributes[1].name, "android:text");
        assert_eq!(attributes[2].name, "app:visible");
    }

    #[test]
    fn parse_decodes_xml_entities() {
        let attributes = parse(r#"android:text="a &amp; b &lt; c &gt; d &quot;e&quot;""#);

        assert_eq!(attributes.len(), 1);
        assert_eq!(attributes[0].value, r#"a & b < c > d "e""#);
    }

    #[test]
    fn filter_exact_name_beats_prefix_beats_substring() {
        let attributes = vec![
            Attribute {
                name: "layout_width".into(),
                value: String::new(),
            },
            Attribute {
                name: "widthMode".into(),
                value: String::new(),
            },
            Attribute {
                name: "width".into(),
                value: String::new(),
            },
        ];

        let names: Vec<&str> = filter(&attributes, "width")
            .iter()
            .map(|attribute| attribute.name.as_str())
            .collect();

        assert_eq!(names, ["width", "widthMode", "layout_width"]);
    }

    #[test]
    fn filter_matches_value_substring() {
        let attributes = vec![
            Attribute {
                name: "app:text".into(),
                value: "match_parent".into(),
            },
            Attribute {
                name: "app:other".into(),
                value: "wrap_content".into(),
            },
        ];

        let hits = filter(&attributes, "PARENT");
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].name, "app:text");
    }

    #[test]
    fn filter_empty_query_returns_all_sorted_by_name() {
        let attributes = vec![
            Attribute {
                name: "app:z".into(),
                value: String::new(),
            },
            Attribute {
                name: "android:b".into(),
                value: String::new(),
            },
            Attribute {
                name: "android:a".into(),
                value: String::new(),
            },
        ];

        let names: Vec<&str> = filter(&attributes, "")
            .iter()
            .map(|attribute| attribute.name.as_str())
            .collect();

        assert_eq!(names, ["android:a", "android:b", "app:z"]);
    }

    #[test]
    fn filter_without_matches_is_empty() {
        assert!(filter(&sample(), "does-not-exist").is_empty());
    }

    #[test]
    fn grouped_counts_and_sorts_by_namespace() {
        let id = Attribute {
            name: "android:id".into(),
            value: String::new(),
        };
        let text = Attribute {
            name: "android:text".into(),
            value: String::new(),
        };
        let tag = Attribute {
            name: "app:tag".into(),
            value: String::new(),
        };
        let plain = Attribute {
            name: "plain".into(),
            value: String::new(),
        };

        let groups = grouped(&[&tag, &text, &id, &plain]);

        assert_eq!(groups.len(), 3);
        assert_eq!(groups[0].0, "");
        assert_eq!(groups[0].1.len(), 1);
        assert_eq!(groups[1].0, "android");
        assert_eq!(groups[1].1.len(), 2);
        assert_eq!(groups[1].1[0].name, "android:id");
        assert_eq!(groups[1].1[1].name, "android:text");
        assert_eq!(groups[2].0, "app");
    }

    #[test]
    fn find_is_case_insensitive_and_reports_missing() {
        let attributes = sample();

        assert_eq!(
            find(&attributes, "ANDROID:ID").map(|attribute| attribute.value.as_str()),
            Some("@+id/title")
        );
        assert!(find(&attributes, "android:missing").is_none());
    }

    #[test]
    fn summary_counts_namespaces() {
        let attributes = vec![
            Attribute {
                name: "android:id".into(),
                value: String::new(),
            },
            Attribute {
                name: "android:text".into(),
                value: String::new(),
            },
            Attribute {
                name: "app:tag".into(),
                value: String::new(),
            },
        ];

        assert_eq!(summary(&attributes), "3 attribute(s): 2 android, 1 app");
    }
}
