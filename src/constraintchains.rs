//! ConstraintLayout chain detection and layout.
//!
//! A chain is a run of three or more views linked in both directions: the end
//! of one view is constrained to the start of the next, and that next view's
//! start is constrained back to the first. This module parses those
//! constraints out of layout XML, keeps the chain style (`spread`,
//! `spread_inside`, `packed`) and computes the start offset of every view for
//! a given container size. Everything is std only, so the module compiles and
//! tests on its own as a crate root.

/// How free space is distributed between the views of a chain.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChainStyle {
    Spread,
    SpreadInside,
    Packed,
}

/// A run of three or more views linked into a chain.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Chain {
    pub views: Vec<String>,
    /// `"horizontal"` or `"vertical"`.
    pub orientation: String,
    pub style: ChainStyle,
}

const HORIZONTAL: &str = "horizontal";
const VERTICAL: &str = "vertical";

/// Build a chain from explicit views; the style starts as [`ChainStyle::Spread`].
pub fn create(views: &[String], orientation: &str) -> Chain {
    Chain {
        views: views.to_vec(),
        orientation: normalize_orientation(orientation).to_string(),
        style: ChainStyle::Spread,
    }
}

/// Change the style of an existing chain (the chain editor's style spinner).
pub fn set_style(chain: &mut Chain, style: ChainStyle) {
    chain.style = style;
}

/// Find every horizontal and vertical chain in a layout document.
///
/// Runs are reported in the order their first view appears in the document,
/// and each chain's views are ordered head to tail along the constraints
/// (which is declaration order for a normally written layout).
pub fn detect_from_layout(text: &str) -> Vec<Chain> {
    let elements = elements(text);
    let mut chains = chains_for(
        &elements,
        HORIZONTAL,
        "app:layout_constraintStart_toStartOf",
        "app:layout_constraintEnd_toStartOf",
        "app:layout_constraintHorizontal_chainStyle",
    );
    chains.extend(chains_for(
        &elements,
        VERTICAL,
        "app:layout_constraintTop_toTopOf",
        "app:layout_constraintBottom_toTopOf",
        "app:layout_constraintVertical_chainStyle",
    ));
    // The two orientations are detected separately, so restore the document
    // order the user sees in the outline.
    chains.sort_by_key(|chain| {
        let head = chain.views.first().map(String::as_str);
        elements
            .iter()
            .position(|element| element.id.as_deref() == head)
            .unwrap_or(usize::MAX)
    });
    chains
}

/// Start offset of every view of `chain` inside a container of `container` dp.
///
/// Missing sizes count as zero. Spread and SpreadInside both anchor the ends
/// (first at 0, last flush) and split the free space evenly between the inner
/// gaps; Packed keeps the views contiguous and centers the group. Android's
/// plain spread additionally reserves equal edge margins, but the anchored
/// ends are what the chain editor draws on the canvas.
pub fn positions(chain: &Chain, container: f32, sizes: &[(String, f32)]) -> Vec<(String, f32)> {
    let measured: Vec<f32> = chain
        .views
        .iter()
        .map(|view| size_of(view, sizes))
        .collect();
    if chain.views.is_empty() {
        return Vec::new();
    }
    if chain.views.len() == 1 {
        // With one view there is no gap to distribute; keep it at the start.
        return vec![(chain.views[0].clone(), 0.0)];
    }
    let total: f32 = measured.iter().sum();
    match chain.style {
        ChainStyle::Packed => {
            let mut cursor = ((container - total) / 2.0).max(0.0);
            let mut out = Vec::with_capacity(chain.views.len());
            for (view, size) in chain.views.iter().zip(&measured) {
                out.push((view.clone(), cursor));
                cursor += size;
            }
            out
        }
        ChainStyle::Spread | ChainStyle::SpreadInside => {
            let gap = (container - total).max(0.0) / (chain.views.len() - 1) as f32;
            let mut cursor = 0.0;
            let mut out = Vec::with_capacity(chain.views.len());
            for (view, size) in chain.views.iter().zip(&measured) {
                out.push((view.clone(), cursor));
                cursor += size + gap;
            }
            if let Some(last) = out.last_mut() {
                // Snap the last view exactly onto the container edge so float
                // rounding cannot leave a visible sub-pixel gap.
                last.1 = (container - measured[measured.len() - 1]).max(0.0);
            }
            out
        }
    }
}

/// XML attributes that carry `chain`'s style, to be set on its first view.
pub fn xml_attributes(chain: &Chain) -> Vec<(String, String)> {
    if chain.views.is_empty() {
        return Vec::new();
    }
    let axis = if is_vertical(&chain.orientation) {
        "Vertical"
    } else {
        "Horizontal"
    };
    let value = match chain.style {
        ChainStyle::Spread => "spread",
        ChainStyle::SpreadInside => "spread_inside",
        ChainStyle::Packed => "packed",
    };
    vec![(
        format!("app:layout_constraint{}_chainStyle", axis),
        value.to_string(),
    )]
}

/// The empty space after each view, one value per adjacent pair.
///
/// The last view has no successor in `positions`, so it has no gap entry;
/// the container edge is not known here.
pub fn gaps(positions: &[(String, f32)], sizes: &[(String, f32)]) -> Vec<f32> {
    positions
        .windows(2)
        .map(|pair| pair[1].1 - (pair[0].1 + size_of(&pair[0].0, sizes)))
        .collect()
}

fn size_of(view: &str, sizes: &[(String, f32)]) -> f32 {
    sizes
        .iter()
        .find(|(name, _)| name == view)
        .map(|(_, size)| *size)
        .unwrap_or(0.0)
}

fn normalize_orientation(orientation: &str) -> &'static str {
    if orientation.eq_ignore_ascii_case(VERTICAL) {
        VERTICAL
    } else {
        HORIZONTAL
    }
}

fn is_vertical(orientation: &str) -> bool {
    orientation.eq_ignore_ascii_case(VERTICAL)
}

/// One start tag: its view id (when it has `android:id`) and raw attributes.
struct Element {
    id: Option<String>,
    attributes: Vec<(String, String)>,
}

/// Every start tag in document order; comments, declarations and closing tags
/// are skipped. Attributes may span lines, exactly like real layout XML.
fn elements(text: &str) -> Vec<Element> {
    let bytes = text.as_bytes();
    let mut out = Vec::new();
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] != b'<' {
            index += 1;
            continue;
        }
        if matches!(bytes.get(index + 1), Some(b'!') | Some(b'?') | Some(b'/')) {
            if text[index..].starts_with("<!--") {
                // A comment may contain '>', so stop only at its real end.
                index = text[index + 4..]
                    .find("-->")
                    .map(|end| index + 4 + end + 3)
                    .unwrap_or(bytes.len());
            } else {
                while index < bytes.len() && bytes[index] != b'>' {
                    index += 1;
                }
                index += 1;
            }
            continue;
        }
        let (element, next) = start_tag(text, index);
        out.push(element);
        index = next;
    }
    out
}

/// Parse the start tag at `start` (which must be `<`), returning the element
/// and the offset just after its `>`.
fn start_tag(text: &str, start: usize) -> (Element, usize) {
    let bytes = text.as_bytes();
    let mut index = start + 1;
    // Skip the tag name; the chain logic only cares about attributes.
    while index < bytes.len()
        && !bytes[index].is_ascii_whitespace()
        && bytes[index] != b'>'
        && bytes[index] != b'/'
    {
        index += 1;
    }
    let mut attributes = Vec::new();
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
        let name = &text[name_start..index];
        if name.is_empty() {
            index += 1;
            continue;
        }
        while index < bytes.len() && bytes[index].is_ascii_whitespace() {
            index += 1;
        }
        if bytes.get(index) != Some(&b'=') {
            // Boolean attribute: no value to read.
            attributes.push((name.to_string(), String::new()));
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
        attributes.push((name.to_string(), value.to_string()));
    }
    let id = attributes
        .iter()
        .find(|(name, _)| name == "android:id")
        .map(|(_, value)| view_id(value));
    (Element { id, attributes }, index)
}

/// `@+id/foo` / `@id/foo` -> `foo`; anything else (e.g. `parent`) is kept.
fn view_id(raw: &str) -> String {
    let trimmed = raw.trim();
    trimmed
        .strip_prefix("@+id/")
        .or_else(|| trimmed.strip_prefix("@id/"))
        .unwrap_or(trimmed)
        .to_string()
}

fn attribute<'a>(element: &'a Element, name: &str) -> Option<&'a str> {
    element
        .attributes
        .iter()
        .find(|(key, _)| key == name)
        .map(|(_, value)| value.as_str())
}

/// Successor of each element along one axis. A pair is linked only when the
/// constraints point at each other, so a one-way constraint never chains.
fn links(elements: &[Element], start_attribute: &str, end_attribute: &str) -> Vec<Option<usize>> {
    let mut next = vec![None; elements.len()];
    for (index, element) in elements.iter().enumerate() {
        let Some(id) = element.id.as_deref() else {
            continue;
        };
        let Some(target) = attribute(element, end_attribute) else {
            continue;
        };
        let target = view_id(target);
        let Some(target_index) = elements
            .iter()
            .position(|candidate| candidate.id.as_deref() == Some(target.as_str()))
        else {
            continue;
        };
        let back = attribute(&elements[target_index], start_attribute).map(view_id);
        if back.as_deref() == Some(id) {
            next[index] = Some(target_index);
        }
    }
    next
}

fn chains_for(
    elements: &[Element],
    orientation: &str,
    start_attribute: &str,
    end_attribute: &str,
    style_attribute: &str,
) -> Vec<Chain> {
    let next = links(elements, start_attribute, end_attribute);
    let mut has_predecessor = vec![false; elements.len()];
    for target in next.iter().flatten() {
        has_predecessor[*target] = true;
    }
    let mut chains = Vec::new();
    for head in 0..elements.len() {
        if next[head].is_none() || has_predecessor[head] {
            continue;
        }
        let mut run = vec![head];
        let mut current = head;
        while let Some(target) = next[current] {
            if run.contains(&target) {
                // Defensive: a malformed layout can point back into itself.
                break;
            }
            run.push(target);
            current = target;
        }
        if run.len() < 3 {
            // Two views are a pair, not a chain.
            continue;
        }
        let views: Vec<String> = run
            .iter()
            .filter_map(|index| elements[*index].id.clone())
            .collect();
        // The style may sit on any view of the chain; the first one wins.
        let style = run
            .iter()
            .find_map(|index| attribute(&elements[*index], style_attribute))
            .map(parse_style)
            .unwrap_or(ChainStyle::Spread);
        chains.push(Chain {
            views,
            orientation: orientation.to_string(),
            style,
        });
    }
    chains
}

fn parse_style(value: &str) -> ChainStyle {
    match value.trim().to_ascii_lowercase().as_str() {
        "spread_inside" => ChainStyle::SpreadInside,
        "packed" => ChainStyle::Packed,
        // "spread" and unknown values fall back to the ConstraintLayout default.
        _ => ChainStyle::Spread,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn named(views: &[&str], orientation: &str, style: ChainStyle) -> Chain {
        Chain {
            views: views.iter().map(|view| view.to_string()).collect(),
            orientation: orientation.to_string(),
            style,
        }
    }

    fn sizes(entries: &[(&str, f32)]) -> Vec<(String, f32)> {
        entries
            .iter()
            .map(|(name, size)| (name.to_string(), *size))
            .collect()
    }

    fn starts(positions: &[(String, f32)]) -> Vec<f32> {
        positions.iter().map(|(_, start)| *start).collect()
    }

    const HORIZONTAL_CHAIN: &str = r#"
<androidx.constraintlayout.widget.ConstraintLayout
    xmlns:android="http://schemas.android.com/apk/res/android"
    xmlns:app="http://schemas.android.com/apk/res-auto">
    <Button
        android:id="@+id/first"
        app:layout_constraintStart_toStartOf="parent"
        app:layout_constraintEnd_toStartOf="@id/second" />
    <Button
        android:id="@+id/second"
        app:layout_constraintStart_toStartOf="@id/first"
        app:layout_constraintEnd_toStartOf="@id/third" />
    <Button
        android:id="@+id/third"
        app:layout_constraintStart_toStartOf="@id/second"
        app:layout_constraintEnd_toEndOf="parent" />
</androidx.constraintlayout.widget.ConstraintLayout>
"#;

    const VERTICAL_CHAIN: &str = r#"
<View
    android:id="@+id/top"
    app:layout_constraintTop_toTopOf="parent"
    app:layout_constraintBottom_toTopOf="@id/middle" />
<View
    android:id="@+id/middle"
    app:layout_constraintTop_toTopOf="@id/top"
    app:layout_constraintBottom_toTopOf="@id/bottom" />
<View
    android:id="@+id/bottom"
    app:layout_constraintTop_toTopOf="@id/middle"
    app:layout_constraintBottom_toBottomOf="parent" />
"#;

    #[test]
    fn detects_a_three_view_horizontal_chain() {
        let chains = detect_from_layout(HORIZONTAL_CHAIN);
        assert_eq!(chains.len(), 1);
        assert_eq!(chains[0].views, vec!["first", "second", "third"]);
        assert_eq!(chains[0].orientation, "horizontal");
        assert_eq!(chains[0].style, ChainStyle::Spread);
    }

    #[test]
    fn detects_a_vertical_chain() {
        let chains = detect_from_layout(VERTICAL_CHAIN);
        assert_eq!(chains.len(), 1);
        assert_eq!(chains[0].views, vec!["top", "middle", "bottom"]);
        assert_eq!(chains[0].orientation, "vertical");
    }

    #[test]
    fn reads_the_chain_style_from_the_first_view() {
        let layout = r#"
<View android:id="@+id/a"
    app:layout_constraintStart_toStartOf="parent"
    app:layout_constraintEnd_toStartOf="@id/b"
    app:layout_constraintHorizontal_chainStyle="packed" />
<View android:id="@+id/b"
    app:layout_constraintStart_toStartOf="@id/a"
    app:layout_constraintEnd_toStartOf="@id/c" />
<View android:id="@+id/c"
    app:layout_constraintStart_toStartOf="@id/b"
    app:layout_constraintEnd_toEndOf="parent" />
"#;
        assert_eq!(detect_from_layout(layout)[0].style, ChainStyle::Packed);

        let layout = layout.replace("packed", "spread_inside");
        assert_eq!(
            detect_from_layout(&layout)[0].style,
            ChainStyle::SpreadInside
        );
    }

    #[test]
    fn two_views_are_not_a_chain() {
        let layout = r#"
<View android:id="@+id/a"
    app:layout_constraintStart_toStartOf="parent"
    app:layout_constraintEnd_toStartOf="@id/b" />
<View android:id="@+id/b"
    app:layout_constraintStart_toStartOf="@id/a"
    app:layout_constraintEnd_toEndOf="parent" />
"#;
        assert!(detect_from_layout(layout).is_empty());
    }

    #[test]
    fn a_one_way_constraint_is_not_a_chain() {
        let layout = r#"
<View android:id="@+id/a"
    app:layout_constraintStart_toStartOf="parent"
    app:layout_constraintEnd_toStartOf="@id/b" />
<View android:id="@+id/b"
    app:layout_constraintStart_toStartOf="parent"
    app:layout_constraintEnd_toStartOf="@id/c" />
<View android:id="@+id/c"
    app:layout_constraintStart_toStartOf="parent"
    app:layout_constraintEnd_toEndOf="parent" />
"#;
        assert!(detect_from_layout(layout).is_empty());
    }

    #[test]
    fn spread_puts_equal_gaps_between_the_views() {
        let chain = named(&["a", "b", "c"], "horizontal", ChainStyle::Spread);
        let sizes = sizes(&[("a", 10.0), ("b", 20.0), ("c", 30.0)]);
        let starts = positions(&chain, 120.0, &sizes);
        assert_eq!(
            starts,
            vec![
                ("a".to_string(), 0.0),
                ("b".to_string(), 40.0),
                ("c".to_string(), 90.0),
            ]
        );
        assert_eq!(gaps(&starts, &sizes), vec![30.0, 30.0]);
    }

    #[test]
    fn spread_inside_anchors_the_ends_and_splits_inner_gaps() {
        let chain = named(&["a", "b", "c"], "horizontal", ChainStyle::SpreadInside);
        let sizes = sizes(&[("a", 10.0), ("b", 20.0), ("c", 30.0)]);
        let starts = positions(&chain, 120.0, &sizes);
        assert_eq!(starts.first().unwrap().1, 0.0);
        // Last view flush: 120 - 30.
        assert_eq!(starts.last().unwrap().1, 90.0);
        assert_eq!(gaps(&starts, &sizes), vec![30.0, 30.0]);
    }

    #[test]
    fn packed_is_contiguous_and_centered() {
        let chain = named(&["a", "b", "c"], "horizontal", ChainStyle::Packed);
        let sizes = sizes(&[("a", 10.0), ("b", 20.0), ("c", 30.0)]);
        let offsets = positions(&chain, 120.0, &sizes);
        // Total width 60, so the group starts at (120 - 60) / 2.
        assert_eq!(starts(&offsets), vec![30.0, 40.0, 60.0]);
        assert_eq!(gaps(&offsets, &sizes), vec![0.0, 0.0]);
    }

    #[test]
    fn xml_attributes_name_the_axis_and_the_style() {
        let chain = named(&["a"], "horizontal", ChainStyle::Spread);
        assert_eq!(
            xml_attributes(&chain),
            vec![(
                "app:layout_constraintHorizontal_chainStyle".to_string(),
                "spread".to_string(),
            )]
        );

        let chain = named(&["a"], "horizontal", ChainStyle::SpreadInside);
        assert_eq!(xml_attributes(&chain)[0].1, "spread_inside");

        let chain = named(&["a"], "vertical", ChainStyle::Packed);
        assert_eq!(
            xml_attributes(&chain),
            vec![(
                "app:layout_constraintVertical_chainStyle".to_string(),
                "packed".to_string(),
            )]
        );
    }

    #[test]
    fn gaps_measure_the_space_after_each_view() {
        let positions = vec![
            ("a".to_string(), 0.0),
            ("b".to_string(), 40.0),
            ("c".to_string(), 90.0),
        ];
        let sizes = sizes(&[("a", 10.0), ("b", 20.0), ("c", 30.0)]);
        assert_eq!(gaps(&positions, &sizes), vec![30.0, 30.0]);
        // Missing sizes count as zero.
        assert_eq!(gaps(&positions, &[]), vec![40.0, 50.0]);
    }

    #[test]
    fn create_starts_spread_and_set_style_changes_it() {
        let views = vec!["a".to_string(), "b".to_string(), "c".to_string()];
        let mut chain = create(&views, "Vertical");
        assert_eq!(chain.views, views);
        assert_eq!(chain.orientation, "vertical");
        assert_eq!(chain.style, ChainStyle::Spread);

        set_style(&mut chain, ChainStyle::Packed);
        assert_eq!(chain.style, ChainStyle::Packed);
    }
}
