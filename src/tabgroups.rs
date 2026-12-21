//! Editor split groups.
//!
//! A tab belongs to exactly one group, and every group keeps its own active
//! tab. Group ids are stable for the lifetime of the workspace: closing a
//! group never renumbers its neighbours and an id is never handed out twice.

/// Orientation of a split that created a group.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SplitDirection {
    Horizontal,
    Vertical,
}

/// One editor pane and the tabs it owns.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Group {
    pub id: usize,
    pub tabs: Vec<usize>,
    /// Index into `tabs`; always 0 when the group is empty.
    pub active: usize,
}

/// The set of editor groups in a window.
pub struct TabGroups {
    groups: Vec<Group>,
    next_id: usize,
    /// Split direction that created each group. Groups made by `add_group`
    /// have no entry because they were not created by a split.
    directions: Vec<(usize, SplitDirection)>,
    /// Group that most recently received focus. Kept separately from the
    /// groups themselves so closing a group cannot leave a dangling index.
    active_group: usize,
    /// Tab ids kept open by `close_others`. Pinning follows the tab rather
    /// than the group, so moving a tab between splits carries its pin along.
    pinned: Vec<usize>,
}

impl TabGroups {
    pub fn new() -> Self {
        Self::single()
    }

    pub fn groups(&self) -> &[Group] {
        &self.groups
    }

    /// A workspace with one empty group.
    pub fn single() -> Self {
        Self {
            groups: vec![Group {
                id: 0,
                tabs: Vec::new(),
                active: 0,
            }],
            next_id: 1,
            directions: Vec::new(),
            active_group: 0,
            pinned: Vec::new(),
        }
    }

    pub fn add_group(&mut self) -> usize {
        let id = self.next_id;
        self.next_id += 1;
        self.groups.push(Group {
            id,
            tabs: Vec::new(),
            active: 0,
        });
        id
    }

    /// Remove a group and return it. The final group is never closed because
    /// an editor window always needs somewhere to put tabs.
    pub fn close_group(&mut self, id: usize) -> Option<Group> {
        if self.groups.len() <= 1 {
            return None;
        }
        let index = self.index_of(id)?;
        self.directions.retain(|(group, _)| *group != id);
        let closed = self.groups.remove(index);
        if self.active_group == id {
            // Prefer the group that took the closed group's place, otherwise
            // fall back to the last remaining group.
            self.active_group = self.groups[index.min(self.groups.len() - 1)].id;
        }
        // The closed group's tabs left the workspace; keeping their pins
        // would let a future tab that reuses an id inherit one.
        self.prune_pins();
        Some(closed)
    }

    /// Put a tab in a group, taking it away from any previous owner.
    pub fn open(&mut self, group: usize, tab: usize) {
        let Some(target) = self.index_of(group) else {
            return;
        };

        // Opening an already visible tab should focus it, not move it to the
        // end of the strip.
        if let Some(index) = self.groups[target]
            .tabs
            .iter()
            .position(|candidate| *candidate == tab)
        {
            self.groups[target].active = index;
            self.active_group = group;
            return;
        }

        self.remove_tab(tab);
        let Some(target) = self.index_of(group) else {
            return;
        };
        let target_group = &mut self.groups[target];
        target_group.tabs.push(tab);
        target_group.active = target_group.tabs.len() - 1;
        self.active_group = group;
    }

    /// Move a tab between groups. Returns false when either endpoint or the
    /// tab itself is not present, or when no move would happen.
    pub fn move_tab(&mut self, from: usize, tab: usize, to: usize) -> bool {
        if from == to {
            return false;
        }
        let Some(from_index) = self.index_of(from) else {
            return false;
        };
        let Some(to_index) = self.index_of(to) else {
            return false;
        };
        let Some(tab_index) = self.groups[from_index]
            .tabs
            .iter()
            .position(|candidate| *candidate == tab)
        else {
            return false;
        };

        remove_tab_at(&mut self.groups[from_index], tab_index);
        let target = &mut self.groups[to_index];
        target.tabs.push(tab);
        target.active = target.tabs.len() - 1;
        self.active_group = to;
        true
    }

    /// Close a tab wherever it lives, keeping the owning group's active index
    /// valid. An explicit close also drops the tab's pin.
    pub fn close_tab(&mut self, tab: usize) {
        let mut closed = false;
        for group in &mut self.groups {
            if let Some(index) = group
                .tabs
                .iter()
                .position(|candidate| *candidate == tab)
            {
                remove_tab_at(group, index);
                closed = true;
                break;
            }
        }
        if closed {
            self.pinned.retain(|candidate| *candidate != tab);
        }
    }

    /// Split a group next to itself, moving `tab` into the new group.
    pub fn split(
        &mut self,
        group: usize,
        tab: usize,
        direction: SplitDirection,
    ) -> usize {
        let source = self.index_of(group);
        // A tab has exactly one owner, so the split takes it from wherever it
        // currently lives, not just from the source group.
        self.remove_tab(tab);

        let id = self.next_id;
        self.next_id += 1;
        let insert_at = source.map_or(self.groups.len(), |index| index + 1);
        self.groups.insert(
            insert_at,
            Group {
                id,
                tabs: vec![tab],
                active: 0,
            },
        );
        self.directions.push((id, direction));
        self.active_group = id;
        id
    }

    /// Active tab of the group that most recently received focus.
    pub fn active_tab(&self) -> Option<usize> {
        let group = self
            .groups
            .iter()
            .find(|group| group.id == self.active_group)
            .or_else(|| self.groups.first())?;
        group.tabs.get(group.active).copied()
    }

    /// Group that owns a tab, if any.
    pub fn group_of(&self, tab: usize) -> Option<usize> {
        self.groups
            .iter()
            .find(|group| group.tabs.contains(&tab))
            .map(|group| group.id)
    }

    /// Focus a tab in a group. An out-of-range index is clamped instead of
    /// leaving the group in an invalid state.
    pub fn set_active(&mut self, group: usize, index: usize) {
        let Some(group_index) = self.index_of(group) else {
            return;
        };
        let target = &mut self.groups[group_index];
        if target.tabs.is_empty() {
            target.active = 0;
        } else {
            target.active = index.min(target.tabs.len() - 1);
        }
        self.active_group = group;
    }

    /// Split direction that created a group, if it came from a split.
    pub fn direction(&self, id: usize) -> Option<SplitDirection> {
        self.directions
            .iter()
            .find(|(group, _)| *group == id)
            .map(|(_, direction)| *direction)
    }

    /// Keep a tab open when other tabs are closed.
    ///
    /// Only an open tab can be pinned, and pinning twice changes nothing, so
    /// the return value says whether this call added the pin.
    pub fn pin(&mut self, tab: usize) -> bool {
        if self.group_of(tab).is_none() || self.is_pinned(tab) {
            return false;
        }
        self.pinned.push(tab);
        true
    }

    /// Drop a pin. Returns whether the tab was pinned before.
    pub fn unpin(&mut self, tab: usize) -> bool {
        let before = self.pinned.len();
        self.pinned.retain(|candidate| *candidate != tab);
        self.pinned.len() != before
    }

    pub fn is_pinned(&self, tab: usize) -> bool {
        self.pinned.contains(&tab)
    }

    /// Pinned tab ids in pin order.
    pub fn pinned_tabs(&self) -> &[usize] {
        &self.pinned
    }

    /// Close every tab except `keep` and the pinned ones.
    ///
    /// Returns how many tabs were closed. `keep` stays even when it is not
    /// pinned, so this never closes the editor the user is working in.
    pub fn close_others(&mut self, keep: usize) -> usize {
        let closing: Vec<usize> = self
            .groups
            .iter()
            .flat_map(|group| group.tabs.iter().copied())
            .filter(|tab| *tab != keep && !self.is_pinned(*tab))
            .collect();
        for tab in &closing {
            self.close_tab(*tab);
        }
        closing.len()
    }

    fn index_of(&self, id: usize) -> Option<usize> {
        self.groups.iter().position(|group| group.id == id)
    }

    /// Drop pins whose tab is no longer open anywhere.
    fn prune_pins(&mut self) {
        let open: Vec<usize> = self
            .groups
            .iter()
            .flat_map(|group| group.tabs.iter().copied())
            .collect();
        self.pinned.retain(|tab| open.contains(tab));
    }

    fn remove_tab(&mut self, tab: usize) -> bool {
        for group in &mut self.groups {
            if let Some(index) = group
                .tabs
                .iter()
                .position(|candidate| *candidate == tab)
            {
                remove_tab_at(group, index);
                return true;
            }
        }
        false
    }
}

impl Default for TabGroups {
    fn default() -> Self {
        Self::new()
    }
}

/// Remove a tab by index and repair `active`.
fn remove_tab_at(group: &mut Group, index: usize) {
    if index >= group.tabs.len() {
        return;
    }
    group.tabs.remove(index);
    if group.tabs.is_empty() {
        group.active = 0;
    } else if index < group.active {
        // A tab before the active one disappeared, so the active tab shifted
        // left by one.
        group.active -= 1;
    } else if index == group.active {
        // Closing the active tab selects the next tab, or the previous one
        // when the closed tab was last.
        group.active = group.active.min(group.tabs.len() - 1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn open_tabs_and_track_active() {
        let mut groups = TabGroups::new();
        assert_eq!(groups.groups().len(), 1);
        assert_eq!(groups.groups()[0].id, 0);
        assert_eq!(groups.active_tab(), None);

        groups.open(0, 10);
        groups.open(0, 20);

        assert_eq!(groups.groups()[0].tabs, vec![10, 20]);
        assert_eq!(groups.groups()[0].active, 1);
        assert_eq!(groups.active_tab(), Some(20));

        // Opening an existing tab only focuses it.
        groups.open(0, 10);
        assert_eq!(groups.groups()[0].tabs, vec![10, 20]);
        assert_eq!(groups.groups()[0].active, 0);
    }

    #[test]
    fn opening_a_tab_moves_it_between_groups() {
        let mut groups = TabGroups::new();
        let second = groups.add_group();
        groups.open(0, 7);
        groups.open(second, 8);
        groups.open(second, 7);

        assert_eq!(groups.group_of(7), Some(second));
        assert_eq!(groups.groups()[0].tabs, Vec::<usize>::new());
        assert_eq!(groups.groups()[0].active, 0);
        assert_eq!(groups.groups()[1].tabs, vec![8, 7]);
        assert_eq!(groups.groups()[1].active, 1);
    }

    #[test]
    fn move_tab_between_groups_keeps_one_owner() {
        let mut groups = TabGroups::new();
        groups.open(0, 1);
        groups.open(0, 2);
        let second = groups.add_group();
        groups.open(second, 3);

        assert!(groups.move_tab(0, 2, second));
        assert_eq!(groups.group_of(2), Some(second));
        assert_eq!(groups.groups()[0].tabs, vec![1]);
        assert_eq!(groups.groups()[1].tabs, vec![3, 2]);
        assert_eq!(groups.groups()[1].active, 1);
        assert_eq!(groups.active_tab(), Some(2));

        assert!(!groups.move_tab(0, 2, second));
        assert!(!groups.move_tab(0, 1, 99));
        assert!(!groups.move_tab(99, 1, second));
        assert!(!groups.move_tab(0, 1, 0));
    }

    #[test]
    fn split_creates_a_group_with_the_tab_and_direction() {
        let mut groups = TabGroups::new();
        groups.open(0, 1);
        groups.open(0, 2);

        let split = groups.split(0, 2, SplitDirection::Vertical);

        assert_eq!(split, 1);
        assert_eq!(groups.groups().len(), 2);
        assert_eq!(groups.groups()[0].id, 0);
        assert_eq!(groups.groups()[1].id, split);
        assert_eq!(groups.groups()[0].tabs, vec![1]);
        assert_eq!(groups.groups()[1].tabs, vec![2]);
        assert_eq!(groups.groups()[1].active, 0);
        assert_eq!(groups.group_of(2), Some(split));
        assert_eq!(groups.direction(split), Some(SplitDirection::Vertical));
        assert_eq!(groups.direction(0), None);
        assert_eq!(groups.active_tab(), Some(2));
    }

    #[test]
    fn split_takes_the_tab_from_its_previous_owner() {
        let mut groups = TabGroups::new();
        let second = groups.add_group();
        groups.open(second, 9);

        let split = groups.split(0, 9, SplitDirection::Horizontal);

        assert_eq!(groups.group_of(9), Some(split));
        assert_eq!(groups.groups()[1].tabs, vec![9]);
        let old_owner = groups
            .groups()
            .iter()
            .find(|group| group.id == second)
            .expect("old owner still exists");
        assert_eq!(old_owner.tabs, Vec::<usize>::new());
        assert_eq!(groups.direction(split), Some(SplitDirection::Horizontal));
    }

    #[test]
    fn close_group_returns_it_and_never_reuses_the_id() {
        let mut groups = TabGroups::new();
        let second = groups.add_group();
        groups.open(second, 5);

        let closed = groups.close_group(second).expect("group should close");
        assert_eq!(closed.id, second);
        assert_eq!(closed.tabs, vec![5]);
        assert_eq!(groups.direction(second), None);
        assert_eq!(groups.close_group(second), None);

        let third = groups.add_group();
        assert_eq!(third, second + 1);
        assert_eq!(groups.groups().len(), 2);
    }

    #[test]
    fn last_group_is_never_closed() {
        let mut groups = TabGroups::single();
        assert!(groups.close_group(0).is_none());
        assert_eq!(groups.groups().len(), 1);
    }

    #[test]
    fn close_tab_repairs_active_index() {
        let mut groups = TabGroups::new();
        groups.open(0, 1);
        groups.open(0, 2);
        groups.open(0, 3);
        assert_eq!(groups.groups()[0].active, 2);

        // Closing before the active tab shifts it left.
        groups.close_tab(2);
        assert_eq!(groups.groups()[0].tabs, vec![1, 3]);
        assert_eq!(groups.groups()[0].active, 1);

        // Closing the active last tab selects the previous one.
        groups.close_tab(3);
        assert_eq!(groups.groups()[0].tabs, vec![1]);
        assert_eq!(groups.groups()[0].active, 0);

        groups.close_tab(1);
        assert_eq!(groups.groups()[0].tabs, Vec::<usize>::new());
        assert_eq!(groups.groups()[0].active, 0);
        assert_eq!(groups.active_tab(), None);

        // Unknown tabs are ignored.
        groups.close_tab(99);
    }

    #[test]
    fn group_of_reports_the_owner() {
        let mut groups = TabGroups::new();
        let second = groups.add_group();
        groups.open(second, 42);

        assert_eq!(groups.group_of(42), Some(second));
        assert_eq!(groups.group_of(7), None);
    }

    #[test]
    fn set_active_clamps_and_ignores_unknown_groups() {
        let mut groups = TabGroups::new();
        groups.open(0, 1);
        groups.open(0, 2);

        groups.set_active(0, 99);
        assert_eq!(groups.groups()[0].active, 1);
        assert_eq!(groups.active_tab(), Some(2));

        groups.set_active(0, 0);
        assert_eq!(groups.groups()[0].active, 0);
        assert_eq!(groups.active_tab(), Some(1));

        groups.set_active(99, 0);
        assert_eq!(groups.groups()[0].active, 0);

        let empty = groups.add_group();
        groups.set_active(empty, 10);
        assert_eq!(groups.groups()[1].active, 0);
    }

    #[test]
    fn split_groups_keep_independent_active_tabs() {
        let mut groups = TabGroups::new();
        groups.open(0, 1);
        let source = groups.split(0, 1, SplitDirection::Horizontal);
        groups.open(0, 2);
        groups.open(source, 3);

        // Each group remembers its own active tab: focusing one does not
        // change the other, which is what side-by-side editing needs.
        groups.set_active(0, 0);
        assert_eq!(groups.groups()[0].active, 0);
        assert_eq!(groups.groups()[1].active, 1);
        assert_eq!(groups.active_tab(), Some(2));

        groups.set_active(source, 0);
        assert_eq!(groups.groups()[0].active, 0);
        assert_eq!(groups.active_tab(), Some(1));
    }

    #[test]
    fn move_tab_into_a_split_places_source_next_to_test() {
        let mut groups = TabGroups::new();
        groups.open(0, 10);
        let test_group = groups.split(0, 10, SplitDirection::Vertical);
        groups.open(0, 11);

        assert!(groups.move_tab(0, 11, test_group));
        assert_eq!(groups.group_of(10), Some(test_group));
        assert_eq!(groups.group_of(11), Some(test_group));
    }

    #[test]
    fn pinned_tab_survives_close_others() {
        let mut groups = TabGroups::new();
        groups.open(0, 1);
        groups.open(0, 2);
        groups.open(0, 3);
        assert!(groups.pin(2));
        assert!(groups.is_pinned(2));
        assert_eq!(groups.pinned_tabs(), &[2]);

        let closed = groups.close_others(3);

        assert_eq!(closed, 1);
        assert_eq!(groups.groups()[0].tabs, vec![2, 3]);
        assert_eq!(groups.groups()[0].active, 1);
        assert!(groups.is_pinned(2));
    }

    #[test]
    fn pin_follows_a_tab_to_another_group() {
        let mut groups = TabGroups::new();
        let second = groups.add_group();
        groups.open(0, 7);
        assert!(groups.pin(7));

        assert!(groups.move_tab(0, 7, second));
        assert_eq!(groups.group_of(7), Some(second));
        assert!(groups.is_pinned(7));
    }

    #[test]
    fn closing_a_pinned_tab_drops_the_pin() {
        let mut groups = TabGroups::new();
        groups.open(0, 5);
        assert!(groups.pin(5));

        groups.close_tab(5);

        assert!(!groups.is_pinned(5));
        assert!(groups.pinned_tabs().is_empty());
    }

    #[test]
    fn closing_a_group_prunes_its_pins() {
        let mut groups = TabGroups::new();
        let second = groups.add_group();
        groups.open(second, 8);
        assert!(groups.pin(8));

        groups.close_group(second);

        assert!(!groups.is_pinned(8));
    }

    #[test]
    fn pin_requires_an_open_tab_and_unpin_reports_changes() {
        let mut groups = TabGroups::new();
        groups.open(0, 1);

        assert!(!groups.pin(99));
        assert!(groups.pin(1));
        assert!(!groups.pin(1));
        assert!(groups.unpin(1));
        assert!(!groups.unpin(1));
    }
}
