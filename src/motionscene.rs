//! MotionScene transition authoring (RS-781).
//!
//! A MotionLayout animation is described by a MotionScene document: two or
//! more `<ConstraintSet>` blocks holding the start and end layout, plus one
//! `<Transition>` element that names the pair and its duration. This module
//! parses such a document, exposes one set's constraints, builds the
//! Transition element, and checks the document before the editor saves it and
//! the fixture plays it on a device.
//!
//! Everything is std only and free of crate references, so this file compiles
//! and tests on its own as a crate root
//! (`rustc --edition 2021 --test src/motionscene.rs`).

/// One `<ConstraintSet>` and the constraints it applies.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConstraintSet {
    /// Set name without the `@id/` prefix, e.g. `start`.
    pub name: String,
    /// `(view id, flattened attributes)` per `<Constraint>`, sorted.
    pub constraints: Vec<(String, String)>,
}

/// Every `<ConstraintSet>` in document order with its constraints.
///
/// Set and view ids are reduced to their bare names (`@+id/start` -> `start`)
/// so callers can match them against layout references. Each constraint is
/// `(id, attributes)` where the attributes are sorted and flattened as
/// `attr=value` pairs joined by one space.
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
                constraints: Vec::new(),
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
                set.constraints.push(constraint_entry(&tag));
            }
        }
    }

    // An unclosed final set still holds real constraints; report it.
    if let Some(set) = current.take() {
        sets.push(set);
    }
    for set in &mut sets {
        set.constraints.sort();
    }
    sets
}

/// Constraints of one set, matched by name with or without the `@id/` prefix.
pub fn constraints(text: &str, set: &str) -> Vec<(String, String)> {
    let wanted = resource_id(set);
    parse(text)
        .into_iter()
        .find(|candidate| candidate.name == wanted)
        .map(|candidate| candidate.constraints)
        .unwrap_or_default()
}

/// The `<Transition>` element that animates from one set to another.
///
/// Bare names are turned into `@id/` references; explicit references are kept
/// as written. The duration matches the MotionScene default used by the editor.
pub fn transition(from: &str, to: &str) -> String {
    format!(
        "<Transition app:constraintSetStart=\"{}\" app:constraintSetEnd=\"{}\" app:duration=\"300\" />",
        reference(from),
        reference(to)
    )
}

/// A complete MotionScene with one Transition between two constraint sets.
///
/// Each set contributes its name and constraints; an `android:id` attribute in
/// the constraint text is dropped because the id is written from the view key,
/// so sets returned by [`parse`] can be passed back in. The result is meant to
/// pass [`validate`] and to be played by the fixture.
pub fn scene(start: &ConstraintSet, end: &ConstraintSet, duration: u64) -> String {
    let mut out = String::from(
        "<MotionScene xmlns:android=\"http://schemas.android.com/apk/res/android\" xmlns:app=\"http://schemas.android.com/apk/res-auto\">\n",
    );
    for set in [start, end] {
        out.push_str(&format!(
            "    <ConstraintSet android:id=\"@+id/{}\">\n",
            set.name
        ));
        for (view, attributes) in &set.constraints {
            let kept: Vec<String> = attributes
                .split_whitespace()
                .filter(|token| !token.starts_with("android:id="))
                .map(|token| match token.split_once('=') {
                    Some((name, value)) if !(value.starts_with('"') && value.ends_with('"')) => {
                        format!("{name}=\"{value}\"")
                    }
                    _ => token.to_string(),
                })
                .collect();
            out.push_str(&format!(
                "        <Constraint android:id=\"@id/{view}\" {} />\n",
                kept.join(" ")
            ));
        }
        out.push_str("    </ConstraintSet>\n");
    }
    out.push_str(&format!(
        "    <Transition app:constraintSetStart=\"@id/{}\" app:constraintSetEnd=\"@id/{}\" app:duration=\"{duration}\" />\n",
        start.name, end.name
    ));
    out.push_str("</MotionScene>\n");
    out
}

/// Check a document is playable: at least two sets and exactly one transition.
pub fn validate(text: &str) -> Result<(), String> {
    let set_count = parse(text).len();
    if set_count < 2 {
        return Err(format!(
            "MotionScene needs at least two constraint sets, found {set_count}"
        ));
    }
    // A Transition with keyframes has an opening and a closing tag; only the
    // opening tag is the element itself.
    let transition_count = tags(text)
        .iter()
        .filter(|tag| tag.name == "Transition" && !tag.closing)
        .count();
    if transition_count != 1 {
        return Err(format!(
            "MotionScene needs exactly one transition, found {transition_count}"
        ));
    }
    Ok(())
}

/// One-line overview: `2 constraint set(s), 3 constraint(s)`.
pub fn summary(text: &str) -> String {
    let sets = parse(text);
    let constraint_count: usize = sets.iter().map(|set| set.constraints.len()).sum();
    format!(
        "{} constraint set(s), {} constraint(s)",
        sets.len(),
        constraint_count
    )
}

/// One start tag: its name, raw attributes and shape.
struct Tag {
    name: String,
    attributes: Vec<(String, String)>,
    closing: bool,
    self_closing: bool,
}

impl Tag {
    fn attribute(&self, name: &str) -> Option<&str> {
        self.attributes
            .iter()
            .find(|(key, _)| key == name)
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
fn constraint_entry(tag: &Tag) -> (String, String) {
    let id = tag
        .attribute("android:id")
        .map(resource_id)
        .unwrap_or_default();
    let mut attributes = tag.attributes.clone();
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

/// A resource reference for XML output: `start` -> `@id/start`.
fn reference(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.starts_with('@') {
        trimmed.to_string()
    } else {
        format!("@id/{trimmed}")
    }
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
        <Constraint
            android:id="@id/label"
            android:layout_width="wrap_content"
            app:layout_constraintStart_toStartOf="parent" />
        <Constraint
            android:id="@id/box"
            android:layout_width="48dp"
            app:layout_constraintEnd_toEndOf="parent"
            app:layout_constraintTop_toTopOf="parent" />
    </ConstraintSet>
    <ConstraintSet android:id="@+id/end">
        <Constraint
            android:id="@id/box"
            android:layout_width="96dp"
            app:layout_constraintBottom_toBottomOf="parent"
            app:layout_constraintEnd_toEndOf="parent" />
    </ConstraintSet>
    <Transition
        app:constraintSetStart="@id/start"
        app:constraintSetEnd="@id/end"
        app:duration="300" />
</MotionScene>"#;

    const ONE_SET: &str = r#"
<MotionScene>
    <ConstraintSet android:id="@+id/start">
        <Constraint android:id="@id/box" android:layout_width="48dp" />
    </ConstraintSet>
    <Transition app:constraintSetStart="@id/start" app:constraintSetEnd="@id/end" />
</MotionScene>"#;

    const TWO_SETS_WITHOUT_TRANSITION: &str = r#"
<MotionScene>
    <ConstraintSet android:id="@+id/start" />
    <ConstraintSet android:id="@+id/end" />
</MotionScene>"#;

    const TWO_TRANSITIONS: &str = r#"
<MotionScene>
    <ConstraintSet android:id="@+id/start" />
    <ConstraintSet android:id="@+id/end" />
    <Transition app:constraintSetStart="@id/start" app:constraintSetEnd="@id/end" />
    <Transition app:constraintSetStart="@id/end" app:constraintSetEnd="@id/start" />
</MotionScene>"#;

    #[test]
    fn parse_reads_two_sets_in_document_order() {
        let sets = parse(SCENE);
        assert_eq!(sets.len(), 2);
        assert_eq!(sets[0].name, "start");
        assert_eq!(sets[1].name, "end");
    }

    #[test]
    fn parse_sorts_constraints_by_view_id() {
        let sets = parse(SCENE);
        // The fixture lists label before box; parse reports box first.
        let ids: Vec<&str> = sets[0]
            .constraints
            .iter()
            .map(|(id, _)| id.as_str())
            .collect();
        assert_eq!(ids, vec!["box", "label"]);
    }

    #[test]
    fn parse_flattens_constraint_attributes() {
        let sets = parse(SCENE);
        assert_eq!(
            sets[0].constraints[0],
            (
                "box".to_string(),
                "android:id=@id/box android:layout_width=48dp app:layout_constraintEnd_toEndOf=parent app:layout_constraintTop_toTopOf=parent".to_string(),
            )
        );
    }

    #[test]
    fn constraints_find_a_set_with_or_without_the_id_prefix() {
        let by_name = constraints(SCENE, "end");
        assert_eq!(by_name, constraints(SCENE, "@id/end"));
        assert_eq!(by_name, constraints(SCENE, "@+id/end"));
        assert_eq!(by_name.len(), 1);
        assert_eq!(by_name[0].0, "box");
    }

    #[test]
    fn constraints_of_a_missing_set_are_empty() {
        assert!(constraints(SCENE, "middle").is_empty());
    }

    #[test]
    fn transition_names_start_end_and_duration() {
        assert_eq!(
            transition("start", "end"),
            "<Transition app:constraintSetStart=\"@id/start\" app:constraintSetEnd=\"@id/end\" app:duration=\"300\" />"
        );
        // Explicit references are kept as written.
        assert_eq!(
            transition("@id/start", "@id/end"),
            transition("start", "end")
        );
    }

    #[test]
    fn scene_round_trips_through_parse_and_validate() {
        let start = ConstraintSet {
            name: "start".to_string(),
            constraints: vec![(
                "box".to_string(),
                "android:id=@id/box android:layout_width=48dp".to_string(),
            )],
        };
        let end = ConstraintSet {
            name: "end".to_string(),
            constraints: vec![("box".to_string(), "android:layout_width=96dp".to_string())],
        };
        let text = scene(&start, &end, 250);
        assert!(validate(&text).is_ok());
        let sets = parse(&text);
        assert_eq!(sets.len(), 2);
        assert_eq!(sets[1].constraints[0].0, "box");
        // The id is written once, from the view key.
        assert_eq!(text.matches("android:id=\"@id/box\"").count(), 2);
        assert!(text.contains("app:duration=\"250\""));
    }

    #[test]
    fn validate_accepts_a_complete_scene() {
        assert!(validate(SCENE).is_ok());
    }

    #[test]
    fn validate_rejects_incomplete_scenes() {
        assert!(validate("").is_err());
        assert!(validate(ONE_SET).is_err());
        assert!(validate(TWO_SETS_WITHOUT_TRANSITION).is_err());
        assert!(validate(TWO_TRANSITIONS).is_err());
    }

    #[test]
    fn summary_counts_sets_and_constraints() {
        assert_eq!(summary(SCENE), "2 constraint set(s), 3 constraint(s)");
    }

    #[test]
    fn empty_text_is_handled() {
        assert!(parse("").is_empty());
        assert!(constraints("", "start").is_empty());
        assert!(validate("").is_err());
        assert_eq!(summary(""), "0 constraint set(s), 0 constraint(s)");
    }
}
