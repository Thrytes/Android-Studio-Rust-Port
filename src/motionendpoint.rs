//! Jump to motion transition endpoint (RS-791).
//!
//! While editing a MotionScene the user can jump from a transition to the end
//! constraint set and see that state's geometry. This module parses the
//! `<ConstraintSet>` blocks, resolves the set named by `app:constraintSetEnd`,
//! and renders the small labels the editor shows for it.
//!
//! Everything is std only and free of crate references, so this file compiles
//! and tests on its own as a crate root
//! (`rustc --edition 2021 --test src/motionendpoint.rs`).

/// One `<ConstraintSet>` and the geometry it applies.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConstraintSet {
    /// Set name without the `@id/` prefix, e.g. `end`.
    pub name: String,
    /// `(view id, flattened attributes)` per `<Constraint>`, sorted.
    pub geometry: Vec<(String, String)>,
}

/// Every `<ConstraintSet>` sorted by name, each with sorted geometry.
///
/// Set and view ids are reduced to their bare names (`@+id/end` -> `end`) so
/// callers can match them against transition references. Attributes are
/// flattened as `attr=value` pairs joined by one space; `android:id` is left
/// out because it is already the key of the pair.
pub fn parse(text: &str) -> Vec<ConstraintSet> {
    let mut sets = Vec::new();
    let mut current: Option<ConstraintSet> = None;

    for tag in tags(text) {
        if tag.name == "ConstraintSet" {
            if tag.closing {
                if let Some(set) = current.take() {
                    sets.push(set);
                }
                continue;
            }
            let set = ConstraintSet {
                name: set_name(&tag),
                geometry: Vec::new(),
            };
            if tag.self_closing {
                sets.push(set);
            } else {
                // Constraint sets do not nest: a second opening tag means the
                // earlier set was never closed, so keep what was read instead
                // of silently dropping it.
                if let Some(previous) = current.take() {
                    sets.push(previous);
                }
                current = Some(set);
            }
            continue;
        }
        if tag.name == "Constraint" && !tag.closing {
            if let Some(set) = current.as_mut() {
                set.geometry.push(geometry_entry(&tag));
            }
        }
    }

    // An unclosed final set still holds real geometry; report it.
    if let Some(set) = current.take() {
        sets.push(set);
    }
    for set in &mut sets {
        set.geometry.sort();
    }
    // The editor lists sets by name, and sorting makes the output stable no
    // matter in which order the XML author wrote the blocks.
    sets.sort_by(|left, right| left.name.cmp(&right.name));
    sets
}

/// End set named by the transition, e.g. `end` for `@+id/end`.
pub fn end_id(text: &str) -> Option<String> {
    // The reference can sit on <Transition> or on the MotionScene root, and
    // files in the wild use both the app: and motion: namespaces, so match the
    // local attribute name and keep the first reference in document order.
    tags(text)
        .iter()
        .find_map(|tag| tag.attribute_local("constraintSetEnd"))
        .map(resource_id)
}

/// The end set from an already parsed document, if it is declared.
pub fn endpoint<'a>(sets: &'a [ConstraintSet], text: &str) -> Option<&'a ConstraintSet> {
    let wanted = end_id(text)?;
    sets.iter().find(|set| set.name == wanted)
}

/// Geometry rows of the end set, as `view: attributes`, sorted.
///
/// Empty when the transition names no end set or the document does not declare
/// it; [`missing_end`] distinguishes the dangling case. A constraint without
/// attributes is shown by its view id alone.
pub fn endpoint_geometry(text: &str) -> Vec<String> {
    endpoint(&parse(text), text)
        .map(|set| {
            set.geometry
                .iter()
                .map(|(view, attributes)| {
                    if attributes.is_empty() {
                        view.clone()
                    } else {
                        format!("{view}: {attributes}")
                    }
                })
                .collect()
        })
        .unwrap_or_default()
}

/// Editor command that jumps to a set: `jump to end`.
pub fn command(set: &ConstraintSet) -> String {
    format!("jump to {}", set.name)
}

/// True when the transition names an end set the document never declares.
pub fn missing_end(text: &str) -> bool {
    match end_id(text) {
        Some(wanted) => !parse(text).iter().any(|set| set.name == wanted),
        // No end reference at all is not a dangling reference.
        None => false,
    }
}

/// One-line state for the editor header: `2 set(s), end: end (3 constraint(s))`.
pub fn summary(text: &str) -> String {
    let sets = parse(text);
    let Some(wanted) = end_id(text) else {
        return format!("{} set(s), end: none", sets.len());
    };
    match sets.iter().find(|set| set.name == wanted) {
        Some(set) => format!(
            "{} set(s), end: {} ({} constraint(s))",
            sets.len(),
            set.name,
            set.geometry.len()
        ),
        // The transition still names the set it wants, so show it even when
        // the document never declares it.
        None => format!("{} set(s), end: {} (missing)", sets.len(), wanted),
    }
}

/// One start or end tag: its name, raw attributes and shape.
struct Tag {
    name: String,
    attributes: Vec<(String, String)>,
    closing: bool,
    self_closing: bool,
}

impl Tag {
    /// Value of an attribute by exact name, e.g. `android:id`.
    fn attribute(&self, name: &str) -> Option<&str> {
        self.attributes
            .iter()
            .find(|(key, _)| key == name)
            .map(|(_, value)| value.as_str())
    }

    /// Value of an attribute by local name, ignoring the namespace prefix.
    fn attribute_local(&self, local: &str) -> Option<&str> {
        self.attributes
            .iter()
            .find(|(key, _)| key.rsplit(':').next() == Some(local))
            .map(|(_, value)| value.as_str())
    }
}

/// Name of a `<ConstraintSet>`, normalized like a layout id.
fn set_name(tag: &Tag) -> String {
    tag.attribute("android:id")
        .map(resource_id)
        .unwrap_or_default()
}

/// `(view id, flattened attributes)` for one `<Constraint>` tag.
fn geometry_entry(tag: &Tag) -> (String, String) {
    let id = tag
        .attribute("android:id")
        .map(resource_id)
        .unwrap_or_default();
    let mut attributes: Vec<(String, String)> = tag
        .attributes
        .iter()
        .filter(|(name, _)| name != "android:id")
        .cloned()
        .collect();
    // Android attributes are unordered, so sorting makes the output stable
    // and comparable between two versions of the same document.
    attributes.sort_by(|left, right| left.0.cmp(&right.0));
    let flattened = attributes
        .into_iter()
        .map(|(name, value)| format!("{name}={value}"))
        .collect::<Vec<_>>()
        .join(" ");
    (id, flattened)
}

/// `@+id/foo` / `@id/foo` -> `foo`; anything else (e.g. `parent`) is kept.
fn resource_id(raw: &str) -> String {
    let trimmed = raw.trim();
    trimmed
        .strip_prefix("@+id/")
        .or_else(|| trimmed.strip_prefix("@id/"))
        .unwrap_or(trimmed)
        .to_string()
}

/// Every start and end tag in document order; comments and declarations are
/// skipped, and attributes may span lines exactly like real MotionScene XML.
fn tags(text: &str) -> Vec<Tag> {
    let bytes = text.as_bytes();
    let mut out = Vec::new();
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] != b'<' {
            index += 1;
            continue;
        }
        if text[index..].starts_with("<!--") {
            // A comment may contain '>', so stop only at its real end.
            index = text[index + 4..]
                .find("-->")
                .map(|end| index + 4 + end + 3)
                .unwrap_or(bytes.len());
            continue;
        }
        if matches!(bytes.get(index + 1), Some(b'!') | Some(b'?')) {
            // Declaration, doctype or processing instruction: no element data.
            while index < bytes.len() && bytes[index] != b'>' {
                index += 1;
            }
            index += 1;
            continue;
        }
        let closing = bytes.get(index + 1) == Some(&b'/');
        let (tag, next) = tag_at(text, index, closing);
        out.push(tag);
        index = next;
    }
    out
}

/// Parse the tag at `start` (which must be `<`), returning it and the offset
/// just after its `>`.
fn tag_at(text: &str, start: usize, closing: bool) -> (Tag, usize) {
    let bytes = text.as_bytes();
    let mut index = start + 1;
    if closing {
        index += 1; // Skip '/'.
    }
    let name_start = index;
    while index < bytes.len()
        && !bytes[index].is_ascii_whitespace()
        && !matches!(bytes[index], b'>' | b'/')
    {
        index += 1;
    }
    let name = text[name_start..index].to_string();

    let mut attributes = Vec::new();
    let mut self_closing = false;
    while index < bytes.len() {
        while index < bytes.len() && bytes[index].is_ascii_whitespace() {
            index += 1;
        }
        if index >= bytes.len() {
            break;
        }
        match bytes[index] {
            b'>' => {
                index += 1;
                break;
            }
            b'/' => {
                self_closing = true;
                index += 1;
                continue;
            }
            _ => {}
        }

        let name_start = index;
        while index < bytes.len()
            && !bytes[index].is_ascii_whitespace()
            && !matches!(bytes[index], b'=' | b'>' | b'/')
        {
            index += 1;
        }
        let attribute_name = &text[name_start..index];
        if attribute_name.is_empty() {
            index += 1;
            continue;
        }
        while index < bytes.len() && bytes[index].is_ascii_whitespace() {
            index += 1;
        }
        if bytes.get(index) != Some(&b'=') {
            // Boolean attribute: no value to read.
            attributes.push((attribute_name.to_string(), String::new()));
            continue;
        }
        index += 1;
        while index < bytes.len() && bytes[index].is_ascii_whitespace() {
            index += 1;
        }
        let Some(&quote) = bytes
            .get(index)
            .filter(|byte| **byte == b'"' || **byte == b'\'')
        else {
            continue;
        };
        index += 1;
        let value_start = index;
        while index < bytes.len() && bytes[index] != quote {
            index += 1;
        }
        let value = &text[value_start..index];
        if index < bytes.len() {
            index += 1;
        }
        attributes.push((attribute_name.to_string(), value.to_string()));
    }

    (
        Tag {
            name,
            attributes,
            closing,
            self_closing,
        },
        index,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    const SCENE: &str = r#"<?xml version="1.0" encoding="utf-8"?>
<MotionScene xmlns:android="http://schemas.android.com/apk/res/android"
    xmlns:app="http://schemas.android.com/apk/res-auto">
    <ConstraintSet android:id="@+id/start">
        <Constraint android:id="@id/box" android:layout_width="48dp" />
    </ConstraintSet>
    <ConstraintSet android:id="@+id/end">
        <Constraint
            android:id="@id/label"
            android:layout_width="wrap_content"
            app:layout_constraintTop_toTopOf="parent" />
        <Constraint android:id="@id/box" android:layout_width="96dp" />
        <Constraint android:id="@id/button" android:layout_width="120dp" />
    </ConstraintSet>
    <Transition
        app:constraintSetStart="@id/start"
        app:constraintSetEnd="@+id/end"
        app:duration="300" />
</MotionScene>"#;

    const DANGLING_END: &str = r#"
<MotionScene>
    <ConstraintSet android:id="@+id/start" />
    <Transition app:constraintSetEnd="@+id/missing" />
</MotionScene>"#;

    #[test]
    fn parse_reads_two_sets_sorted_by_name() {
        let sets = parse(SCENE);
        assert_eq!(sets.len(), 2);
        let names: Vec<&str> = sets.iter().map(|set| set.name.as_str()).collect();
        // The fixture writes start first; the editor lists sets by name.
        assert_eq!(names, vec!["end", "start"]);
    }

    #[test]
    fn parse_sorts_geometry_by_view_id() {
        let sets = parse(SCENE);
        let ids: Vec<&str> = sets[0]
            .geometry
            .iter()
            .map(|(id, _)| id.as_str())
            .collect();
        // The fixture writes label, box, button; geometry reports them sorted.
        assert_eq!(ids, vec!["box", "button", "label"]);
    }

    #[test]
    fn parse_flattens_geometry_attributes() {
        let sets = parse(SCENE);
        assert_eq!(
            sets[0].geometry[2],
            (
                "label".to_string(),
                "android:layout_width=wrap_content app:layout_constraintTop_toTopOf=parent"
                    .to_string(),
            )
        );
    }

    #[test]
    fn end_id_reads_the_transition_reference() {
        assert_eq!(end_id(SCENE), Some("end".to_string()));
        // motion: is the same reference as app: for the motion editor.
        let motion = r#"<Transition motion:constraintSetEnd="@id/end" />"#;
        assert_eq!(end_id(motion), Some("end".to_string()));
        assert_eq!(end_id("<MotionScene />"), None);
    }

    #[test]
    fn endpoint_finds_the_end_set() {
        let sets = parse(SCENE);
        let end = endpoint(&sets, SCENE).expect("end set is declared");
        assert_eq!(end.name, "end");
        assert_eq!(end.geometry.len(), 3);
    }

    #[test]
    fn endpoint_is_none_when_the_end_set_is_missing() {
        let sets = parse(DANGLING_END);
        assert!(endpoint(&sets, DANGLING_END).is_none());
    }

    #[test]
    fn endpoint_geometry_lists_the_end_set_views() {
        assert_eq!(
            endpoint_geometry(SCENE),
            vec![
                "box: android:layout_width=96dp".to_string(),
                "button: android:layout_width=120dp".to_string(),
                "label: android:layout_width=wrap_content app:layout_constraintTop_toTopOf=parent"
                    .to_string(),
            ]
        );
        // A dangling end reference and a missing reference both show nothing.
        assert!(endpoint_geometry(DANGLING_END).is_empty());
        assert!(endpoint_geometry("<MotionScene />").is_empty());
        // A constraint without attributes is still one row.
        let bare = r#"<MotionScene>
            <ConstraintSet android:id="@id/end"><Constraint android:id="@id/bare" /></ConstraintSet>
            <Transition app:constraintSetEnd="@id/end" />
        </MotionScene>"#;
        assert_eq!(endpoint_geometry(bare), vec!["bare".to_string()]);
    }

    #[test]
    fn command_jumps_to_the_set() {
        let sets = parse(SCENE);
        assert_eq!(command(&sets[0]), "jump to end");
    }

    #[test]
    fn missing_end_reports_a_dangling_reference() {
        assert!(missing_end(DANGLING_END));
        assert!(!missing_end(SCENE));
        // No reference at all is not a dangling reference.
        assert!(!missing_end("<MotionScene />"));
    }

    #[test]
    fn summary_names_the_end_set_and_its_geometry() {
        assert_eq!(summary(SCENE), "2 set(s), end: end (3 constraint(s))");
        assert_eq!(summary(DANGLING_END), "1 set(s), end: missing (missing)");
    }

    #[test]
    fn empty_text_is_handled() {
        assert!(parse("").is_empty());
        assert_eq!(end_id(""), None);
        assert!(endpoint(&[], "").is_none());
        assert!(!missing_end(""));
        assert_eq!(summary(""), "0 set(s), end: none");
    }
}
