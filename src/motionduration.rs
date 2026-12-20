//! Motion transition duration editing (RS-792).
//!
//! A MotionScene `<Transition>` stores its animation length in the
//! `app:duration` attribute, in milliseconds. This module reads that value,
//! rewrites it in place (or adds it when missing), validates it against the
//! editor's accepted range, and reports the value that survives a scene reload.
//!
//! Everything is std only and free of crate references, so this file compiles
//! and tests on its own as a crate root
//! (`rustc --edition 2021 --test src/motionduration.rs`).

/// Attribute that stores the transition length.
const DURATION_ATTR: &str = "app:duration";

/// Longest transition the editor accepts, in milliseconds.
const MAX_DURATION: u64 = 60_000;

/// Read the transition duration from `text`, in milliseconds.
///
/// The first well-formed `app:duration="..."` attribute wins; in a MotionScene
/// document that attribute belongs to the `<Transition>` element. A missing or
/// non-numeric value is reported as `None` rather than guessed.
pub fn parse(text: &str) -> Option<u64> {
    let mut rest = text;
    while let Some(position) = rest.find(DURATION_ATTR) {
        let after = &rest[position + DURATION_ATTR.len()..];
        if let Some(value) = quoted_value(after) {
            if let Ok(duration) = value.trim().parse() {
                return Some(duration);
            }
        }
        // Keep scanning: an earlier malformed attribute must not hide a later
        // valid one.
        rest = after;
    }
    None
}

/// Rewrite the `app:duration` attribute of the first `<Transition>` tag.
///
/// An existing value is replaced in place; a Transition without the attribute
/// gets one inserted right after its tag name. The rest of the document is
/// returned byte for byte, so saving does not reformat the scene. `None` means
/// the document has no Transition to edit.
pub fn set(text: &str, duration: u64) -> Option<String> {
    let (start, end) = transition_tag(text)?;
    let tag = &text[start..end];
    let updated = match value_span(tag) {
        Some((value_start, value_end)) => {
            let mut updated = String::with_capacity(tag.len() + 8);
            updated.push_str(&tag[..value_start]);
            updated.push_str(&duration.to_string());
            updated.push_str(&tag[value_end..]);
            updated
        }
        None => {
            // Insert after the tag name so both `<Transition>` and
            // `<Transition/>` stay well formed.
            let name_end = tag_name_end(tag);
            let mut updated = String::with_capacity(tag.len() + 20);
            updated.push_str(&tag[..name_end]);
            updated.push_str(&format!(" {DURATION_ATTR}=\"{duration}\""));
            updated.push_str(&tag[name_end..]);
            updated
        }
    };
    let mut out = String::with_capacity(text.len() + 16);
    out.push_str(&text[..start]);
    out.push_str(&updated);
    out.push_str(&text[end..]);
    Some(out)
}

/// Check a duration is inside the range the editor accepts.
///
/// Durations are milliseconds: 0 means "no animation" and one minute is the
/// editor's cap for a transition.
pub fn validate(duration: u64) -> Result<(), String> {
    if duration <= MAX_DURATION {
        Ok(())
    } else {
        Err(format!(
            "transition duration must be 0..={MAX_DURATION} ms, got {duration} ms"
        ))
    }
}

/// Duration read back after the scene is reloaded from disk.
///
/// Reloading re-parses the saved document, so this is exactly [`parse`]: when
/// `reload` returns the value that was entered, the edit persisted. The
/// separate name makes that round-trip check explicit at call sites.
pub fn reload(text: &str) -> Option<u64> {
    parse(text)
}

/// Validate `duration`, write it and read it back from the saved scene.
///
/// This is the editor's Apply step: an out-of-range value is refused before
/// the document is touched, and the second value is what a reload sees, so a
/// caller can compare it with what the user entered.
pub fn apply(text: &str, duration: u64) -> Result<(String, u64), String> {
    validate(duration)?;
    let updated =
        set(text, duration).ok_or_else(|| "the scene has no Transition to edit".to_string())?;
    let persisted =
        reload(&updated).ok_or_else(|| "the saved scene has no readable duration".to_string())?;
    Ok((updated, persisted))
}

/// One-line duration label: `duration 300 ms` or `no duration`.
pub fn summary(text: &str) -> String {
    match parse(text) {
        Some(duration) => format!("duration {duration} ms"),
        None => "no duration".to_string(),
    }
}

/// Value of an attribute, given the text just after its name.
///
/// Only the `= "value"` part is read; surrounding whitespace and either quote
/// style are accepted so hand-edited XML parses the same as generated XML.
fn quoted_value(after_name: &str) -> Option<&str> {
    let rest = after_name.trim_start();
    let rest = rest.strip_prefix('=')?;
    let rest = rest.trim_start();
    let quote = rest.chars().next().filter(|c| *c == '"' || *c == '\'')?;
    let rest = &rest[quote.len_utf8()..];
    let end = rest.find(quote)?;
    Some(&rest[..end])
}

/// Byte range of the first `<Transition ...>` start tag in `text`.
fn transition_tag(text: &str) -> Option<(usize, usize)> {
    let mut index = 0;
    while let Some(found) = text[index..].find("<Transition") {
        let start = index + found;
        let after = start + "<Transition".len();
        // Tag-name boundary: `<TransitionSet>` is a different element.
        match text.as_bytes().get(after) {
            Some(byte) if byte.is_ascii_whitespace() || matches!(byte, b'>' | b'/') => {
                return Some((start, tag_end(text, after)?));
            }
            _ => index = after,
        }
    }
    None
}

/// Offset just past the `>` that closes the tag starting at `from`.
///
/// Quotes are tracked so a `>` inside an attribute value does not end the tag
/// early.
fn tag_end(text: &str, from: usize) -> Option<usize> {
    let bytes = text.as_bytes();
    let mut index = from;
    let mut quote: Option<u8> = None;
    while index < bytes.len() {
        let byte = bytes[index];
        match quote {
            Some(open) if byte == open => quote = None,
            Some(_) => {}
            None if byte == b'"' || byte == b'\'' => quote = Some(byte),
            None if byte == b'>' => return Some(index + 1),
            None => {}
        }
        index += 1;
    }
    None
}

/// Offset just past the element name of one start tag.
fn tag_name_end(tag: &str) -> usize {
    let bytes = tag.as_bytes();
    let mut index = 1; // Skip '<'.
    while index < bytes.len()
        && !bytes[index].is_ascii_whitespace()
        && !matches!(bytes[index], b'>' | b'/')
    {
        index += 1;
    }
    index
}

/// Byte range of the quoted value of `app:duration` inside one tag.
fn value_span(tag: &str) -> Option<(usize, usize)> {
    let bytes = tag.as_bytes();
    let mut index = 0;
    while let Some(found) = tag[index..].find(DURATION_ATTR) {
        let at = index + found;
        let name_end = at + DURATION_ATTR.len();
        index = name_end;
        // XML separates attributes with whitespace; this also stops a longer
        // name that merely ends in `app:duration` from matching.
        if at == 0 || !bytes[at - 1].is_ascii_whitespace() {
            continue;
        }
        let mut cursor = name_end;
        while cursor < bytes.len() && bytes[cursor].is_ascii_whitespace() {
            cursor += 1;
        }
        if bytes.get(cursor) != Some(&b'=') {
            continue;
        }
        cursor += 1;
        while cursor < bytes.len() && bytes[cursor].is_ascii_whitespace() {
            cursor += 1;
        }
        let Some(&quote) = bytes.get(cursor).filter(|b| **b == b'"' || **b == b'\'') else {
            continue;
        };
        cursor += 1;
        let value_start = cursor;
        while cursor < bytes.len() && bytes[cursor] != quote {
            cursor += 1;
        }
        if cursor < bytes.len() {
            return Some((value_start, cursor));
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    const SCENE: &str = r#"<MotionScene xmlns:app="http://schemas.android.com/apk/res-auto">
    <Transition
        app:constraintSetStart="@id/start"
        app:constraintSetEnd="@id/end"
        app:duration="300" />
</MotionScene>"#;

    const SCENE_WITHOUT_DURATION: &str = r#"<MotionScene>
    <Transition app:constraintSetStart="@id/start" app:constraintSetEnd="@id/end" />
</MotionScene>"#;

    #[test]
    fn parse_reads_the_transition_duration() {
        assert_eq!(parse(SCENE), Some(300));
        // The attribute alone is enough; parse does not need the whole scene.
        assert_eq!(parse(r#"app:duration="450""#), Some(450));
    }

    #[test]
    fn parse_reports_none_without_a_numeric_duration() {
        assert_eq!(parse(SCENE_WITHOUT_DURATION), None);
        assert_eq!(parse(r#"app:duration="fast""#), None);
        assert_eq!(parse(r#"app:duration="-1""#), None);
    }

    #[test]
    fn set_replaces_an_existing_duration() {
        let updated = set(SCENE, 500).expect("scene has a Transition");
        assert_eq!(parse(&updated), Some(500));
        assert!(updated.contains(r#"app:duration="500""#));
        // Nothing else in the document changed.
        assert_eq!(
            updated.replace(r#"app:duration="500""#, r#"app:duration="300""#),
            SCENE
        );
    }

    #[test]
    fn set_inserts_a_missing_duration() {
        let updated = set(SCENE_WITHOUT_DURATION, 250).expect("scene has a Transition");
        assert_eq!(parse(&updated), Some(250));
        assert!(updated.contains(r#"app:duration="250""#));
    }

    #[test]
    fn set_without_a_transition_is_none() {
        assert_eq!(set("<MotionScene></MotionScene>", 300), None);
        assert_eq!(set("", 300), None);
    }

    #[test]
    fn validate_accepts_the_editor_range() {
        assert_eq!(validate(0), Ok(()));
        assert_eq!(validate(300), Ok(()));
        assert_eq!(validate(60_000), Ok(()));
    }

    #[test]
    fn validate_rejects_out_of_range_durations() {
        let error = validate(60_001).expect_err("above the one-minute cap");
        assert!(error.contains("60001"));
    }

    #[test]
    fn reload_reads_the_persisted_value() {
        let saved = set(SCENE, 750).expect("scene has a Transition");
        assert_eq!(reload(&saved), Some(750));
        assert_eq!(reload(SCENE_WITHOUT_DURATION), None);
    }

    #[test]
    fn apply_persists_a_valid_duration() {
        let (updated, persisted) = apply(SCENE, 500).unwrap();
        assert_eq!(persisted, 500);
        assert_eq!(reload(&updated), Some(500));
        // Invalid values and scenes without a Transition are refused first.
        assert!(apply(SCENE, 60_001).is_err());
        assert_eq!(
            apply("<MotionScene></MotionScene>", 300).unwrap_err(),
            "the scene has no Transition to edit"
        );
    }

    #[test]
    fn summary_names_the_duration_or_its_absence() {
        assert_eq!(summary(SCENE), "duration 300 ms");
        assert_eq!(summary(SCENE_WITHOUT_DURATION), "no duration");
    }

    #[test]
    fn empty_text_is_handled() {
        assert_eq!(parse(""), None);
        assert_eq!(set("", 300), None);
        assert_eq!(reload(""), None);
        assert_eq!(summary(""), "no duration");
        assert_eq!(validate(0), Ok(()));
    }
}
