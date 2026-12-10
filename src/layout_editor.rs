//! Shared selection model for the layout editor's three views.
//!
//! The Design preview, the component tree and the Code editor all point at the
//! same XML element, so they share one [`EditorState`] instead of each keeping
//! its own index. An index alone is not an identity: two `<Button>`s can have
//! the same text, the same id (or no id at all), and any edit shifts every
//! offset. The state therefore remembers the selected [`ElementRef`] and
//! re-resolves it against the new element list:
//!
//! * an id that was unique before and is still unique now identifies the
//!   element even when it moved or was reordered;
//! * otherwise the nearest start offset wins, but only among elements with the
//!   same tag name - a removed button must not become a text view;
//! * when nothing plausibly matches, the selection is dropped and reported as
//!   stale instead of silently pointing somewhere else.
//!
//! `start` and `end` are character offsets, matching the caret positions the
//! code editor reports. Nothing here slices text, so multi-byte documents are
//! safe by construction.

/// One XML element as the three views see it: a tag, an optional id and the
/// `[start, end)` character offsets of the whole element in the document.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ElementRef {
    pub tag: String,
    pub id: Option<String>,
    pub start: usize,
    pub end: usize,
}

/// Selection shared by the preview, the tree and the code editor.
#[derive(Debug, Clone)]
pub struct EditorState {
    elements: Vec<ElementRef>,
    /// Index into `elements`; always in range while it is `Some`.
    selected: Option<usize>,
    /// True after an edit dropped the selection. Cleared by `select`/`refresh`.
    stale: bool,
}

impl EditorState {
    pub fn new() -> Self {
        Self {
            elements: Vec::new(),
            selected: None,
            stale: false,
        }
    }

    /// Replace the element list and re-resolve the selection through it.
    ///
    /// A refresh is a trusted resync (the caller just re-parsed the document),
    /// so it clears staleness whether or not the old element survived.
    pub fn refresh(&mut self, elements: Vec<ElementRef>) {
        self.selected = self.remap_into(&elements);
        self.elements = elements;
        self.stale = false;
    }

    /// Select an element by its position in the current list.
    pub fn select(&mut self, index: usize) {
        // An out-of-range index selects nothing instead of clamping to a
        // neighbour, which would silently point at the wrong element.
        self.selected = if index < self.elements.len() {
            Some(index)
        } else {
            None
        };
        self.stale = false;
    }

    pub fn selected(&self) -> Option<&ElementRef> {
        self.elements.get(self.selected?)
    }

    pub fn selected_index(&self) -> Option<usize> {
        self.selected.filter(|&index| index < self.elements.len())
    }

    /// Apply a new element list after the XML changed, keeping the selection
    /// on the same element when it can be identified.
    pub fn after_edit(&mut self, elements: Vec<ElementRef>) {
        let had_selection = self.selected.is_some();
        let remapped = self.remap_into(&elements);
        self.selected = remapped;
        // Losing the element is not the same as "nothing was selected": stay
        // stale until the user selects again or a refresh resyncs the list.
        if had_selection && remapped.is_none() {
            self.stale = true;
        }
        self.elements = elements;
    }

    /// True when an edit dropped the selection and nothing replaced it yet.
    pub fn is_stale(&self) -> bool {
        self.stale
    }

    pub fn elements(&self) -> &[ElementRef] {
        &self.elements
    }

    /// Resolve the current selection in `next`, if there is one.
    fn remap_into(&self, next: &[ElementRef]) -> Option<usize> {
        let old = self.selected()?;
        remap(old, &self.elements, next)
    }
}

/// Find `old` in `next`, using the previous list to judge whether its id can
/// be trusted as an identity.
fn remap(old: &ElementRef, previous: &[ElementRef], next: &[ElementRef]) -> Option<usize> {
    follow_unique_id(old, previous, next).or_else(|| nearest_by_start(old, next))
}

/// Follow the id only when it named exactly one element on each side.
///
/// A duplicate id cannot tell twins apart, and following it would silently
/// move the selection to a different element - exactly what the state must
/// never do. Ambiguity falls through to the offset rule, which deliberately
/// ignores ids so a twin's id cannot bias the choice.
fn follow_unique_id(
    old: &ElementRef,
    previous: &[ElementRef],
    next: &[ElementRef],
) -> Option<usize> {
    let id = old.id.as_deref()?;
    if count_with_id(previous, id) != 1 {
        return None;
    }
    let mut matches = next
        .iter()
        .enumerate()
        .filter(|(_, element)| element.id.as_deref() == Some(id));
    let (index, _) = matches.next()?;
    // The id was unique before but is not anymore: the first match could be a
    // twin, so leave the decision to the offsets.
    if matches.next().is_some() {
        return None;
    }
    Some(index)
}

fn count_with_id(elements: &[ElementRef], id: &str) -> usize {
    elements
        .iter()
        .filter(|element| element.id.as_deref() == Some(id))
        .count()
}

/// Nearest start offset among elements with the same tag.
///
/// Ties break on the smaller start and then on list order so every view that
/// remaps the same list agrees on the result.
fn nearest_by_start(old: &ElementRef, next: &[ElementRef]) -> Option<usize> {
    let mut best: Option<(usize, usize, usize)> = None;
    for (index, element) in next.iter().enumerate() {
        if element.tag != old.tag {
            continue;
        }
        let candidate = (element.start.abs_diff(old.start), element.start, index);
        if best.map_or(true, |best| candidate < best) {
            best = Some(candidate);
        }
    }
    best.map(|(_, _, index)| index)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn element(tag: &str, id: Option<&str>, start: usize, end: usize) -> ElementRef {
        ElementRef {
            tag: tag.to_string(),
            id: id.map(str::to_string),
            start,
            end,
        }
    }

    #[test]
    fn select_by_index_tracks_the_same_element_in_every_view() {
        let mut state = EditorState::new();
        let elements = vec![
            element("LinearLayout", Some("root"), 0, 100),
            element("Button", Some("ok"), 10, 30),
            element("TextView", None, 40, 60),
        ];
        state.refresh(elements.clone());
        assert_eq!(state.selected(), None);
        state.select(1);
        assert_eq!(state.selected_index(), Some(1));
        assert_eq!(state.selected(), Some(&elements[1]));
        assert_eq!(state.elements(), elements.as_slice());
    }

    #[test]
    fn unique_id_survives_reordering() {
        let mut state = EditorState::new();
        state.refresh(vec![
            element("Button", Some("ok"), 0, 10),
            element("Button", Some("cancel"), 20, 30),
        ]);
        state.select(1);
        state.after_edit(vec![
            element("Button", Some("cancel"), 200, 210),
            element("Button", Some("ok"), 0, 10),
        ]);
        assert_eq!(state.selected_index(), Some(0));
        assert_eq!(
            state.selected().and_then(|element| element.id.as_deref()),
            Some("cancel")
        );
        assert!(!state.is_stale());
    }

    #[test]
    fn no_id_selection_follows_the_nearest_offset() {
        let mut state = EditorState::new();
        state.refresh(vec![
            element("TextView", None, 10, 20),
            element("TextView", None, 100, 110),
        ]);
        state.select(0);
        // Reordered: the old element is second now, but still the nearest.
        state.after_edit(vec![
            element("TextView", None, 100, 110),
            element("TextView", None, 14, 24),
        ]);
        assert_eq!(state.selected_index(), Some(1));
    }

    #[test]
    fn nearest_offset_wins_over_list_order() {
        let mut state = EditorState::new();
        state.refresh(vec![element("Button", None, 50, 60)]);
        state.select(0);
        // Two same-tag candidates: the first one in the list is far away, the
        // second is the element that actually moved a little.
        state.after_edit(vec![
            element("Button", None, 0, 10),
            element("Button", None, 45, 55),
        ]);
        assert_eq!(state.selected_index(), Some(1));
    }

    #[test]
    fn removed_element_drops_the_selection_and_reports_stale() {
        let mut state = EditorState::new();
        state.refresh(vec![
            element("Button", None, 10, 20),
            element("TextView", None, 30, 40),
        ]);
        state.select(0);
        // The Button is gone; the remaining TextView must not inherit it.
        state.after_edit(vec![element("TextView", None, 10, 20)]);
        assert_eq!(state.selected(), None);
        assert_eq!(state.selected_index(), None);
        assert!(state.is_stale());
        // A refresh is a trusted resync and clears the warning.
        state.refresh(vec![element("TextView", None, 10, 20)]);
        assert!(!state.is_stale());
    }

    #[test]
    fn duplicate_ids_do_not_jump_to_a_twin() {
        let mut state = EditorState::new();
        state.refresh(vec![
            element("Button", Some("save"), 0, 10),
            element("Button", Some("save"), 40, 50),
        ]);
        state.select(1);
        // The twin moved next to the old selection; following the id by first
        // match would land on it. Offsets keep the selection on its own twin.
        state.after_edit(vec![
            element("Button", Some("save"), 5, 15),
            element("Button", Some("save"), 42, 52),
        ]);
        assert_eq!(state.selected_index(), Some(1));
    }

    #[test]
    fn refresh_keeps_the_selection_by_the_same_rules() {
        let mut state = EditorState::new();
        state.refresh(vec![
            element("Button", Some("ok"), 0, 10),
            element("Button", Some("cancel"), 20, 30),
        ]);
        state.select(1);
        state.refresh(vec![
            element("Button", Some("cancel"), 200, 210),
            element("Button", Some("ok"), 0, 10),
        ]);
        assert_eq!(state.selected_index(), Some(0));
        assert_eq!(
            state.selected().and_then(|element| element.id.as_deref()),
            Some("cancel")
        );
        assert!(!state.is_stale());
    }
}
