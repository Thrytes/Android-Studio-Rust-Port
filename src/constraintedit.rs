//! ConstraintLayout editing: anchors, a tiny solver and a verifier.
//!
//! The visual layout editor lets the user drag a handle from one view side to
//! another; every drag becomes an [`Anchor`]. [`resolve`] turns that anchor
//! graph into concrete rectangles so the editor can draw the result, and
//! [`verify`] compares the solved geometry against what the editor expected.
//!
//! Everything here is `std` only, so the module can be compiled and tested on
//! its own as a crate root.

/// Axis-aligned rectangle in dp, in parent coordinates.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Rect {
    pub left: f32,
    pub top: f32,
    pub right: f32,
    pub bottom: f32,
}

/// One constraint between a side of `from` and a side of `to`.
///
/// Sides are `"start"`, `"end"`, `"top"`, `"bottom"` or `"baseline"`; `to` is
/// `"parent"` for the container itself. `margin` is the dp gap between the two
/// anchored sides.
#[derive(Debug, Clone, PartialEq)]
pub struct Anchor {
    pub from: String,
    pub side: String,
    pub to: String,
    pub to_side: String,
    pub margin: f32,
}

/// Parse ConstraintLayout attributes out of XML source.
///
/// Recognised attributes are `app:layout_constraint<Side>_to<ToSide>Of` and
/// `app:layout_margin<Side>`. The view id comes from `android:id="@+id/name"`
/// and stays current across lines, so a multi-line element keeps working.
/// XML comments are skipped, including comments that span lines.
pub fn parse_layout(text: &str) -> Vec<Anchor> {
    let mut anchors: Vec<Anchor> = Vec::new();
    // Margins are collected separately: an attribute may appear after the
    // constraint it belongs to, or on another line of the same element.
    let mut margins: Vec<(String, String, f32)> = Vec::new();
    let mut current_id: Option<String> = None;
    let mut in_comment = false;

    for raw_line in text.lines() {
        let line = strip_comment(raw_line, &mut in_comment);
        let attrs = attributes(&line);
        if let Some(id) = attrs
            .iter()
            .find(|(name, _)| *name == "android:id")
            .and_then(|(_, value)| view_id(value))
        {
            current_id = Some(id.to_string());
        }
        let from = match &current_id {
            Some(id) => id.clone(),
            // Constraints before the first id cannot belong to a view.
            None => continue,
        };
        for (name, value) in &attrs {
            if let Some(rest) = name.strip_prefix("app:layout_margin") {
                if let Some(side) = side_name(rest) {
                    if let Some(margin) = dp_value(value) {
                        margins.push((from.clone(), side.to_string(), margin));
                    }
                }
            } else if let Some(rest) = name.strip_prefix("app:layout_constraint") {
                if let Some((side, to_side)) = parse_constraint(rest) {
                    if let Some(to) = target(value) {
                        anchors.push(Anchor {
                            from: from.clone(),
                            side: side.to_string(),
                            to,
                            to_side: to_side.to_string(),
                            margin: 0.0,
                        });
                    }
                }
            }
        }
        // An element without an id must not adopt the previous element's.
        if closes_start_tag(&line) {
            current_id = None;
        }
    }

    // Last margin wins, matching how a later XML attribute overrides an
    // earlier one for the same side.
    for anchor in &mut anchors {
        if let Some((_, _, margin)) = margins
            .iter()
            .rev()
            .find(|(id, side, _)| *id == anchor.from && *side == anchor.side)
        {
            anchor.margin = *margin;
        }
    }
    anchors
}

/// Solve anchors into rectangles.
///
/// `sizes` lists every view with its measured `(width, height)`; the result
/// keeps that order. Views start at `(0, 0)` with their own size. Parent
/// anchors pin a view to the container, then anchored sides follow the
/// referenced view. Because a chain may be longer than one pass, the whole
/// anchor list is re-applied until nothing changes, capped at 10 passes.
pub fn resolve(
    anchors: &[Anchor],
    sizes: &[(String, (f32, f32))],
    width: f32,
    height: f32,
) -> Vec<(String, Rect)> {
    let parent = Rect {
        left: 0.0,
        top: 0.0,
        right: width,
        bottom: height,
    };
    let mut solved: Vec<(String, Rect)> = sizes
        .iter()
        .map(|(id, (w, h))| {
            (
                id.clone(),
                Rect {
                    left: 0.0,
                    top: 0.0,
                    right: *w,
                    bottom: *h,
                },
            )
        })
        .collect();

    for _ in 0..10 {
        let mut changed = false;
        for anchor in anchors {
            let from = match solved.iter().position(|(id, _)| id == &anchor.from) {
                Some(index) => index,
                None => continue,
            };
            let target = if anchor.to == "parent" {
                parent
            } else {
                match solved.iter().find(|(id, _)| id == &anchor.to) {
                    Some((_, rect)) => *rect,
                    // Unknown target: the anchor is ignored, the view stays
                    // wherever the previous pass left it.
                    None => continue,
                }
            };
            let before = solved[from].1;
            apply_anchor(&mut solved[from].1, anchor, target);
            if solved[from].1 != before {
                changed = true;
            }
        }
        if !changed {
            break;
        }
    }
    solved
}

/// Compare solved geometry with `expected`.
///
/// Returns one message per mismatched side, for example
/// `title: left 0 != 16 (margin)`, where the first number is the solved
/// position and the second the expected one. `tolerance` is in dp.
pub fn verify(
    anchors: &[Anchor],
    sizes: &[(String, (f32, f32))],
    expected: &[(String, Rect)],
    width: f32,
    height: f32,
    tolerance: f32,
) -> Vec<String> {
    let solved = resolve(anchors, sizes, width, height);
    let mut messages = Vec::new();
    for (id, want) in expected {
        let actual = match solved.iter().find(|(name, _)| name == id) {
            Some((_, rect)) => *rect,
            None => {
                messages.push(format!("{}: missing view", id));
                continue;
            }
        };
        let sides = [
            ("left", actual.left, want.left),
            ("top", actual.top, want.top),
            ("right", actual.right, want.right),
            ("bottom", actual.bottom, want.bottom),
        ];
        for (side, got, expected_pos) in sides {
            // Written with an explicit NaN check so NaN is reported instead of passing.
            let difference = (got - expected_pos).abs();
            if difference > tolerance || difference.is_nan() {
                messages.push(format!(
                    "{}: {} {} != {} ({})",
                    id,
                    side,
                    got,
                    expected_pos,
                    reason(anchors, id, side)
                ));
            }
        }
    }
    messages
}

/// Human-readable anchor, e.g. `title.start -> parent.start (8)`.
pub fn anchor_label(anchor: &Anchor) -> String {
    format!(
        "{}.{} -> {}.{} ({})",
        anchor.from, anchor.side, anchor.to, anchor.to_side, anchor.margin
    )
}

/// Why a side ended up where it did: `margin`, `anchor` or `unanchored`.
fn reason(anchors: &[Anchor], id: &str, rect_side: &str) -> &'static str {
    // Rect sides are named left/right, anchors use start/end.
    let anchor_side = match rect_side {
        "left" => "start",
        "right" => "end",
        other => other,
    };
    match anchors
        .iter()
        .find(|anchor| anchor.from == id && anchor.side == anchor_side)
    {
        Some(anchor) if anchor.margin != 0.0 => "margin",
        Some(_) => "anchor",
        None => "unanchored",
    }
}

/// Apply one anchor to `rect`, keeping the view's size.
fn apply_anchor(rect: &mut Rect, anchor: &Anchor, target: Rect) {
    let width = rect.right - rect.left;
    let height = rect.bottom - rect.top;
    let edge = side_position(target, &anchor.to_side);
    match anchor.side.as_str() {
        "start" => {
            rect.left = edge + anchor.margin;
            rect.right = rect.left + width;
        }
        "end" => {
            rect.right = edge - anchor.margin;
            rect.left = rect.right - width;
        }
        "top" => {
            rect.top = edge + anchor.margin;
            rect.bottom = rect.top + height;
        }
        "bottom" => {
            rect.bottom = edge - anchor.margin;
            rect.top = rect.bottom - height;
        }
        // Baseline alignment needs font metrics we do not have. Aligning the
        // top edges keeps chains deterministic and is exact for equal views.
        _ => {
            rect.top = edge + anchor.margin;
            rect.bottom = rect.top + height;
        }
    }
}

/// Position of `side` on `rect`; baseline is approximated by the top edge.
fn side_position(rect: Rect, side: &str) -> f32 {
    match side {
        "start" => rect.left,
        "end" => rect.right,
        "top" => rect.top,
        "bottom" => rect.bottom,
        _ => rect.top,
    }
}

/// Remove XML comments from one line, carrying the open/closed state across
/// lines so `<!--` on one line and `-->` on the next are handled too.
fn strip_comment(line: &str, in_comment: &mut bool) -> String {
    let mut out = String::new();
    let mut rest = line;
    loop {
        if *in_comment {
            match rest.find("-->") {
                Some(pos) => {
                    rest = &rest[pos + 3..];
                    *in_comment = false;
                }
                None => break,
            }
        } else {
            match rest.find("<!--") {
                Some(pos) => {
                    out.push_str(&rest[..pos]);
                    rest = &rest[pos + 4..];
                    *in_comment = true;
                }
                None => {
                    out.push_str(rest);
                    break;
                }
            }
        }
    }
    out
}

/// Split a line into `(name, value)` attribute pairs.
///
/// This is deliberately not a full XML parser: it only needs to see the
/// attributes of a start tag, and tolerates tag names and `/>` tails.
fn attributes(line: &str) -> Vec<(&str, &str)> {
    let bytes = line.as_bytes();
    let mut attrs = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        let start = i;
        while i < bytes.len() && !bytes[i].is_ascii_whitespace() && bytes[i] != b'=' {
            i += 1;
        }
        if i >= bytes.len() {
            break;
        }
        if bytes[i] != b'=' {
            // Tag name or self-closing tail, not an attribute.
            if i == start {
                i += 1;
            }
            continue;
        }
        let name = &line[start..i];
        i += 1;
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= bytes.len() {
            break;
        }
        let quote = bytes[i];
        if quote == b'"' || quote == b'\'' {
            i += 1;
            let value_start = i;
            while i < bytes.len() && bytes[i] != quote {
                i += 1;
            }
            attrs.push((name, &line[value_start..i]));
            if i < bytes.len() {
                i += 1;
            }
        } else {
            let value_start = i;
            while i < bytes.len() && !bytes[i].is_ascii_whitespace() {
                i += 1;
            }
            attrs.push((name, &line[value_start..i]));
        }
    }
    attrs
}

/// Whether a line contains the end of a start tag (`>` or `/>`) outside a
/// quoted attribute value. An element ends there, so its id must not leak
/// into the next element.
fn closes_start_tag(line: &str) -> bool {
    let mut quote: Option<char> = None;
    for ch in line.chars() {
        match quote {
            Some(q) if ch == q => quote = None,
            Some(_) => {}
            None if ch == '"' || ch == '\'' => quote = Some(ch),
            None if ch == '>' => return true,
            None => {}
        }
    }
    false
}

/// `@+id/title` or `@id/title` -> `title`.
fn view_id(raw: &str) -> Option<&str> {
    let raw = raw.trim();
    raw.strip_prefix("@+id/")
        .or_else(|| raw.strip_prefix("@id/"))
}

/// Anchor target: `parent` stays a keyword, ids lose their `@id/` prefix.
fn target(raw: &str) -> Option<String> {
    let raw = raw.trim();
    if raw == "parent" {
        return Some("parent".to_string());
    }
    view_id(raw).map(str::to_string)
}

/// `Start` -> `start`, and the other ConstraintLayout side names.
fn side_name(raw: &str) -> Option<&'static str> {
    match raw.to_ascii_lowercase().as_str() {
        "start" => Some("start"),
        "end" => Some("end"),
        "top" => Some("top"),
        "bottom" => Some("bottom"),
        "baseline" => Some("baseline"),
        _ => None,
    }
}

/// `Start_toEndOf` -> `(start, end)`.
fn parse_constraint(rest: &str) -> Option<(&'static str, &'static str)> {
    let (from, to) = rest.split_once("_to")?;
    let to = to.strip_suffix("Of")?;
    Some((side_name(from)?, side_name(to)?))
}

/// Parse a dp dimension such as `8dp`; a bare number is accepted as dp too.
fn dp_value(raw: &str) -> Option<f32> {
    let raw = raw.trim();
    let number = raw
        .strip_suffix("dp")
        .or_else(|| raw.strip_suffix("dip"))
        .unwrap_or(raw);
    number.trim().parse().ok()
}

/// Write `anchor` into the start tag at `element_start`.
///
/// Sets `app:layout_constraint<Side>_to<ToSide>Of` to the target id (or
/// `parent`) and, for a non-zero margin, `app:layout_margin<Side>`. Existing
/// values are replaced, missing attributes are inserted before the tag closes,
/// and everything else in the document is preserved. `None` when the element is
/// not a start tag or the side is `baseline` (it needs font metrics).
pub fn set_anchor(xml: &str, element_start: usize, anchor: &Anchor) -> Option<String> {
    let side = capitalize(&anchor.side);
    if !matches!(side.as_str(), "Start" | "End" | "Top" | "Bottom") {
        return None;
    }
    let to_side = capitalize(&anchor.to_side);
    let target = if anchor.to == "parent" {
        "parent".to_string()
    } else {
        format!("@id/{}", anchor.to)
    };
    let name = format!("app:layout_constraint{side}_to{to_side}Of");
    let cleaned = remove_constraints(xml, element_start, &side, &to_side)?;
    let mut out = set_attribute(&cleaned, element_start, &name, &target)?;
    if anchor.margin != 0.0 {
        out = set_attribute(
            &out,
            element_start,
            &format!("app:layout_margin{side}"),
            &dp_string(anchor.margin),
        )?;
    }
    Some(out)
}

/// `start` -> `Start`; attribute names are camel case.
fn capitalize(word: &str) -> String {
    let mut chars = word.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => String::new(),
    }
}

/// `8.0` -> `8dp`, `8.5` -> `8.5dp`.
fn dp_string(value: f32) -> String {
    if value.fract() == 0.0 {
        format!("{}dp", value as i64)
    } else {
        format!("{value}dp")
    }
}

/// Set `name="value"` in the start tag at `element_start`, inserting it when
/// absent. `None` when the element is not a start tag.
fn set_attribute(xml: &str, element_start: usize, name: &str, value: &str) -> Option<String> {
    let chars: Vec<char> = xml.chars().collect();
    let (start, end) = start_tag_range(&chars, element_start)?;
    let tag: Vec<char> = chars[start..=end].to_vec();
    let name_chars: Vec<char> = name.chars().collect();

    let mut quote: Option<char> = None;
    let mut name_at = None;
    let mut index = 0;
    while index < tag.len() {
        let ch = tag[index];
        match quote {
            Some(q) if ch == q => quote = None,
            Some(_) => {}
            None if ch == '"' || ch == '\'' => quote = Some(ch),
            None => {
                if tag[index..].starts_with(&name_chars) {
                    let after = index + name_chars.len();
                    if tag
                        .get(after)
                        .is_some_and(|c| *c == '=' || c.is_whitespace())
                    {
                        name_at = Some(index);
                        break;
                    }
                }
            }
        }
        index += 1;
    }

    let new_tag: String = match name_at {
        Some(name_at) => {
            let mut at = name_at + name_chars.len();
            while tag.get(at).is_some_and(|c| c.is_whitespace()) {
                at += 1;
            }
            if tag.get(at) != Some(&'=') {
                return None;
            }
            at += 1;
            while tag.get(at).is_some_and(|c| c.is_whitespace()) {
                at += 1;
            }
            let (value_start, value_end) = match tag.get(at) {
                Some(&q) if q == '"' || q == '\'' => {
                    let start = at + 1;
                    let mut end = start;
                    while end < tag.len() && tag[end] != q {
                        end += 1;
                    }
                    (start, end)
                }
                Some(_) => {
                    let mut end = at;
                    while end < tag.len()
                        && !tag[end].is_whitespace()
                        && !matches!(tag[end], '>' | '/')
                    {
                        end += 1;
                    }
                    (at, end)
                }
                None => return None,
            };
            let mut new_tag: String = tag[..value_start].iter().collect();
            new_tag.push_str(value);
            new_tag.extend(&tag[value_end..]);
            new_tag
        }
        None => {
            // Insert before the tag close, keeping a `/>` tail intact.
            let mut at = tag.len() - 1;
            while at > 0 && tag[at - 1].is_whitespace() {
                at -= 1;
            }
            if at > 0 && tag[at - 1] == '/' {
                at -= 1;
            }
            while at > 0 && tag[at - 1].is_whitespace() {
                at -= 1;
            }
            let mut new_tag: String = tag[..at].iter().collect();
            new_tag.push_str(&format!(" {name}=\"{value}\""));
            new_tag.extend(&tag[at..]);
            new_tag
        }
    };

    let mut out: String = chars[..start].iter().collect();
    out.push_str(&new_tag);
    out.extend(&chars[end + 1..]);
    Some(out)
}

/// Remove every `app:layout_constraint<side>_to*Of` attribute except the one
/// for `keep_to_side`, so one view side keeps a single constraint.
fn remove_constraints(
    xml: &str,
    element_start: usize,
    side: &str,
    keep_to_side: &str,
) -> Option<String> {
    let prefix = format!("app:layout_constraint{side}_to");
    let keep = format!("{prefix}{keep_to_side}Of");
    let chars: Vec<char> = xml.chars().collect();
    let (start, end) = start_tag_range(&chars, element_start)?;
    let tag: Vec<char> = chars[start..=end].to_vec();
    let mut kept: Vec<char> = Vec::new();
    let mut index = 0;
    while index < tag.len() {
        if tag[index].is_whitespace() {
            let name_start = index + 1;
            let mut name_end = name_start;
            while name_end < tag.len()
                && !tag[name_end].is_whitespace()
                && !matches!(tag[name_end], '=' | '>' | '/')
            {
                name_end += 1;
            }
            let name: String = tag[name_start..name_end].iter().collect();
            if name.starts_with(&prefix) && name.ends_with("Of") && name != keep {
                let mut at = name_end;
                while at < tag.len() && tag[at].is_whitespace() {
                    at += 1;
                }
                if tag.get(at) == Some(&'=') {
                    at += 1;
                    while at < tag.len() && tag[at].is_whitespace() {
                        at += 1;
                    }
                    match tag.get(at) {
                        Some(&quote) if quote == '"' || quote == '\'' => {
                            at += 1;
                            while at < tag.len() && tag[at] != quote {
                                at += 1;
                            }
                            if at < tag.len() {
                                at += 1;
                            }
                        }
                        Some(_) => {
                            while at < tag.len() && !tag[at].is_whitespace() && tag[at] != '>' {
                                at += 1;
                            }
                        }
                        None => {}
                    }
                    index = at;
                    continue;
                }
            }
        }
        kept.push(tag[index]);
        index += 1;
    }
    let mut out: String = chars[..start].iter().collect();
    out.extend(kept);
    out.extend(&chars[end + 1..]);
    Some(out)
}

/// Range of the start tag beginning at `at`: `<` through its matching `>`.
fn start_tag_range(chars: &[char], at: usize) -> Option<(usize, usize)> {
    if chars.get(at) != Some(&'<') || matches!(chars.get(at + 1), Some('/' | '!' | '?')) {
        return None;
    }
    let mut quote: Option<char> = None;
    for (index, ch) in chars.iter().enumerate().skip(at) {
        match quote {
            Some(q) if *ch == q => quote = None,
            Some(_) => {}
            None if *ch == '"' || *ch == '\'' => quote = Some(*ch),
            None if *ch == '>' => return Some((at, index)),
            None => {}
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn size(id: &str, width: f32, height: f32) -> (String, (f32, f32)) {
        (id.to_string(), (width, height))
    }

    const LAYOUT: &str = r#"
<androidx.constraintlayout.widget.ConstraintLayout>
    <TextView
        android:id="@+id/title"
        app:layout_constraintStart_toStartOf="parent"
        app:layout_constraintTop_toTopOf="parent"
        app:layout_marginStart="8dp" />
    <TextView
        android:id="@+id/subtitle"
        app:layout_constraintStart_toEndOf="@id/title"
        app:layout_constraintTop_toBottomOf="@id/title"
        app:layout_marginTop="4dp" />
</androidx.constraintlayout.widget.ConstraintLayout>
"#;

    #[test]
    fn parse_two_constraints_with_margins() {
        let anchors = parse_layout(LAYOUT);
        assert_eq!(anchors.len(), 4);
        assert_eq!(
            anchors[0],
            Anchor {
                from: "title".into(),
                side: "start".into(),
                to: "parent".into(),
                to_side: "start".into(),
                margin: 8.0,
            }
        );
        assert_eq!(anchors[1].side, "top");
        assert_eq!(anchors[1].margin, 0.0);
        assert_eq!(
            anchors[2],
            Anchor {
                from: "subtitle".into(),
                side: "start".into(),
                to: "title".into(),
                to_side: "end".into(),
                margin: 0.0,
            }
        );
        assert_eq!(anchors[3].side, "top");
        assert_eq!(anchors[3].to_side, "bottom");
        assert_eq!(anchors[3].margin, 4.0);
    }

    #[test]
    fn parent_pinning_places_view() {
        let anchors = vec![
            Anchor {
                from: "box".into(),
                side: "start".into(),
                to: "parent".into(),
                to_side: "start".into(),
                margin: 10.0,
            },
            Anchor {
                from: "box".into(),
                side: "top".into(),
                to: "parent".into(),
                to_side: "top".into(),
                margin: 20.0,
            },
        ];
        let sizes = vec![size("box", 100.0, 50.0)];
        let solved = resolve(&anchors, &sizes, 360.0, 640.0);
        assert_eq!(
            solved[0].1,
            Rect {
                left: 10.0,
                top: 20.0,
                right: 110.0,
                bottom: 70.0,
            }
        );
    }

    #[test]
    fn chained_resolve_follows_reference() {
        // Child anchor first on purpose: the solver must iterate so the
        // chain settles even when the parent is pinned later in the list.
        let anchors = vec![
            Anchor {
                from: "subtitle".into(),
                side: "start".into(),
                to: "title".into(),
                to_side: "end".into(),
                margin: 8.0,
            },
            Anchor {
                from: "title".into(),
                side: "start".into(),
                to: "parent".into(),
                to_side: "start".into(),
                margin: 16.0,
            },
        ];
        let sizes = vec![size("title", 50.0, 20.0), size("subtitle", 40.0, 20.0)];
        let solved = resolve(&anchors, &sizes, 360.0, 640.0);
        let title = solved.iter().find(|(id, _)| id == "title").unwrap().1;
        let subtitle = solved.iter().find(|(id, _)| id == "subtitle").unwrap().1;
        assert_eq!(title.left, 16.0);
        assert_eq!(subtitle.left, title.right + 8.0);
    }

    #[test]
    fn margin_applied_to_end_anchor() {
        let anchors = vec![Anchor {
            from: "box".into(),
            side: "end".into(),
            to: "parent".into(),
            to_side: "end".into(),
            margin: 12.0,
        }];
        let sizes = vec![size("box", 40.0, 10.0)];
        let solved = resolve(&anchors, &sizes, 200.0, 100.0);
        assert_eq!(
            solved[0].1,
            Rect {
                left: 148.0,
                top: 0.0,
                right: 188.0,
                bottom: 10.0,
            }
        );
    }

    #[test]
    fn verify_reports_mismatch() {
        // Target is unknown, so the margin never gets applied.
        let anchors = vec![Anchor {
            from: "title".into(),
            side: "start".into(),
            to: "ghost".into(),
            to_side: "start".into(),
            margin: 16.0,
        }];
        let sizes = vec![size("title", 50.0, 20.0)];
        let expected = vec![(
            "title".to_string(),
            Rect {
                left: 16.0,
                top: 0.0,
                right: 50.0,
                bottom: 20.0,
            },
        )];
        let messages = verify(&anchors, &sizes, &expected, 360.0, 640.0, 0.5);
        assert_eq!(messages, vec!["title: left 0 != 16 (margin)".to_string()]);
    }

    #[test]
    fn verify_ok_is_empty() {
        let anchors = vec![Anchor {
            from: "title".into(),
            side: "start".into(),
            to: "parent".into(),
            to_side: "start".into(),
            margin: 16.0,
        }];
        let sizes = vec![size("title", 50.0, 20.0)];
        let expected = vec![(
            "title".to_string(),
            Rect {
                left: 16.0,
                top: 0.0,
                right: 66.0,
                bottom: 20.0,
            },
        )];
        assert!(verify(&anchors, &sizes, &expected, 360.0, 640.0, 0.5).is_empty());
    }

    #[test]
    fn label_reads_like_a_constraint() {
        let anchor = Anchor {
            from: "title".into(),
            side: "start".into(),
            to: "parent".into(),
            to_side: "start".into(),
            margin: 8.0,
        };
        assert_eq!(anchor_label(&anchor), "title.start -> parent.start (8)");
    }

    #[test]
    fn unknown_target_is_ignored() {
        let anchors = vec![Anchor {
            from: "box".into(),
            side: "start".into(),
            to: "ghost".into(),
            to_side: "start".into(),
            margin: 24.0,
        }];
        let sizes = vec![size("box", 30.0, 30.0)];
        let solved = resolve(&anchors, &sizes, 100.0, 100.0);
        assert_eq!(
            solved[0].1,
            Rect {
                left: 0.0,
                top: 0.0,
                right: 30.0,
                bottom: 30.0,
            }
        );
    }

    #[test]
    fn comments_are_skipped() {
        let layout = r#"
<TextView
    android:id="@+id/title"
    <!-- app:layout_constraintStart_toStartOf="parent" -->
    <!--
    app:layout_constraintEnd_toEndOf="parent"
    -->
    app:layout_constraintTop_toTopOf="parent" />
"#;
        let anchors = parse_layout(layout);
        assert_eq!(anchors.len(), 1);
        assert_eq!(anchors[0].side, "top");
    }

    #[test]
    fn a_view_without_id_does_not_inherit_the_previous_one() {
        let layout = r#"
<TextView
    android:id="@+id/title"
    app:layout_constraintStart_toStartOf="parent" />
<Button
    app:layout_constraintStart_toEndOf="@id/title" />
"#;
        let anchors = parse_layout(layout);
        assert_eq!(anchors.len(), 1);
        assert_eq!(anchors[0].from, "title");
    }

    #[test]
    fn a_greater_than_inside_a_value_does_not_end_the_element() {
        let layout = r#"
<TextView
    android:id="@+id/title"
    android:text="a > b"
    app:layout_constraintStart_toStartOf="parent" />
"#;
        let anchors = parse_layout(layout);
        assert_eq!(anchors.len(), 1);
        assert_eq!(anchors[0].from, "title");
    }

    fn anchor(side: &str, to: &str, to_side: &str, margin: f32) -> Anchor {
        Anchor {
            from: "title".into(),
            side: side.into(),
            to: to.into(),
            to_side: to_side.into(),
            margin,
        }
    }

    #[test]
    fn set_anchor_inserts_missing_attributes() {
        let xml = "<TextView\n    android:id=\"@+id/title\" />";
        let updated = set_anchor(xml, 0, &anchor("start", "parent", "start", 8.0)).unwrap();
        assert!(updated.contains("app:layout_constraintStart_toStartOf=\"parent\""));
        assert!(updated.contains("app:layout_marginStart=\"8dp\""));
        assert!(updated.contains("android:id=\"@+id/title\""));
        // The tag stays well formed: attributes before the `/>` tail.
        assert!(updated.trim_end().ends_with("\" />"));
    }

    #[test]
    fn set_anchor_replaces_existing_values() {
        let xml =
            "<TextView app:layout_constraintEnd_toEndOf=\"parent\" app:layout_marginEnd=\"4dp\" />";
        let updated = set_anchor(xml, 0, &anchor("end", "button", "start", 12.0)).unwrap();
        assert!(updated.contains("app:layout_constraintEnd_toStartOf=\"@id/button\""));
        assert!(updated.contains("app:layout_marginEnd=\"12dp\""));
        assert_eq!(updated.matches("app:layout_constraint").count(), 1);
        assert_eq!(updated.matches("app:layout_margin").count(), 1);
    }

    #[test]
    fn set_anchor_zero_margin_leaves_the_margin_alone() {
        let xml = "<TextView app:layout_marginTop=\"4dp\" />";
        let updated = set_anchor(xml, 0, &anchor("top", "parent", "top", 0.0)).unwrap();
        assert!(updated.contains("app:layout_constraintTop_toTopOf=\"parent\""));
        assert!(updated.contains("app:layout_marginTop=\"4dp\""));
        assert_eq!(updated.matches("app:layout_marginTop").count(), 1);
    }

    #[test]
    fn written_anchor_parses_back() {
        let xml = "<TextView android:id=\"@+id/title\" />";
        let wanted = anchor("bottom", "footer", "top", 5.5);
        let updated = set_anchor(xml, 0, &wanted).unwrap();
        assert_eq!(parse_layout(&updated), vec![wanted]);
    }

    #[test]
    fn set_anchor_rejects_baseline_and_non_start_tags() {
        assert_eq!(
            set_anchor("<TextView />", 0, &anchor("baseline", "u", "baseline", 0.0)),
            None
        );
        let xml = "<TextView />\n</LinearLayout>";
        assert_eq!(
            set_anchor(
                xml,
                xml.rfind('<').unwrap(),
                &anchor("start", "u", "start", 0.0)
            ),
            None
        );
        assert_eq!(
            set_anchor(xml, 5, &anchor("start", "u", "start", 0.0)),
            None
        );
    }
}
