//! The visible window of rows held by the view layer and the selection model.

use winds_core::contract::EntryId;

/// Half-open range `[start, end)` of rows currently materialized.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VisibleRange {
    /// First row of the window, inclusive.
    pub start: usize,
    /// One past the last row of the window.
    pub end: usize,
}

impl VisibleRange {
    /// Clamp a requested range to `[0, total]`, preserving row order.
    pub fn clamp(start: usize, end: usize, total: usize) -> Self {
        let start = start.min(total);
        let end = end.clamp(start, total);
        Self { start, end }
    }
}

/// Selection state expressed only with logical entry identifiers.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SelectionModel {
    selected: Vec<EntryId>,
    select_all: bool,
    excluded: Vec<EntryId>,
    anchor: Option<EntryId>,
    focus: Option<EntryId>,
}

impl SelectionModel {
    /// Create an empty selection.
    pub fn new() -> Self {
        Self::default()
    }

    /// Report whether the logical entry is selected.
    pub fn is_selected(&self, id: &EntryId) -> bool {
        if self.select_all {
            !contains_id(&self.excluded, id)
        } else {
            contains_id(&self.selected, id)
        }
    }

    /// Report whether the select-all marker is active.
    pub fn is_select_all(&self) -> bool {
        self.select_all
    }

    /// Return the anchor used by shift range selection.
    pub fn anchor(&self) -> Option<&EntryId> {
        self.anchor.as_ref()
    }

    /// Return the currently focused entry.
    pub fn focus(&self) -> Option<&EntryId> {
        self.focus.as_ref()
    }

    /// Replace the selection with a single entry and reset the anchor.
    pub fn select_one(&mut self, id: EntryId) {
        self.select_all = false;
        self.selected.clear();
        self.excluded.clear();
        self.selected.push(id.clone());
        self.anchor = Some(id.clone());
        self.focus = Some(id);
    }

    /// Extend selection from the anchor to `id` within the visible window.
    pub fn extend_range(&mut self, visible_ids: &[EntryId], id: EntryId) {
        let Some(anchor) = self.anchor.clone() else {
            self.select_one(id);
            return;
        };
        let Some(anchor_pos) = visible_ids
            .iter()
            .position(|candidate| candidate == &anchor)
        else {
            self.select_one(id);
            return;
        };
        let Some(target_pos) = visible_ids.iter().position(|candidate| candidate == &id) else {
            return;
        };
        let (start, end) = if anchor_pos <= target_pos {
            (anchor_pos, target_pos)
        } else {
            (target_pos, anchor_pos)
        };
        self.select_all = false;
        self.excluded.clear();
        self.selected = visible_ids[start..=end].to_vec();
        self.focus = Some(id);
    }

    /// Toggle one entry, honoring select-all through the exclusion set.
    pub fn toggle_one(&mut self, id: EntryId) {
        self.set_selected(&id, !self.is_selected(&id));
        self.anchor = Some(id.clone());
        self.focus = Some(id);
    }

    /// Turn on the select-all marker without collecting every entry id.
    pub fn select_all(&mut self) {
        self.select_all = true;
        self.selected.clear();
        self.excluded.clear();
    }

    /// Invert selection across the supplied visible window only.
    pub fn invert(&mut self, visible_ids: &[EntryId]) {
        for id in visible_ids {
            self.set_selected(id, !self.is_selected(id));
        }
    }

    /// Add visible entries to the selection without clearing existing entries.
    pub fn add_visible(&mut self, ids: &[EntryId]) {
        for id in ids {
            self.set_selected(id, true);
        }
    }

    /// Replace the selection with the given visible entries.
    pub fn replace_with(&mut self, ids: &[EntryId]) {
        self.select_all = false;
        self.excluded.clear();
        self.selected = ids.to_vec();
        self.anchor = ids.first().cloned();
        self.focus = ids.last().cloned();
    }

    /// Set the focused entry without changing the selection.
    pub fn set_focus(&mut self, id: EntryId) {
        self.focus = Some(id);
    }

    /// Return selected entries from the visible window in visible order.
    pub fn visible_selected(&self, visible_ids: &[EntryId]) -> Vec<EntryId> {
        visible_ids
            .iter()
            .filter(|id| self.is_selected(id))
            .cloned()
            .collect()
    }

    /// Clear the selection, anchor, and focus.
    pub fn clear(&mut self) {
        self.select_all = false;
        self.selected.clear();
        self.excluded.clear();
        self.anchor = None;
        self.focus = None;
    }

    fn set_selected(&mut self, id: &EntryId, selected: bool) {
        if self.select_all {
            if selected {
                remove_id(&mut self.excluded, id);
            } else {
                insert_id(&mut self.excluded, id.clone());
            }
        } else if selected {
            insert_id(&mut self.selected, id.clone());
        } else {
            remove_id(&mut self.selected, id);
        }
    }
}

fn contains_id(ids: &[EntryId], id: &EntryId) -> bool {
    ids.iter().any(|candidate| candidate == id)
}

fn insert_id(ids: &mut Vec<EntryId>, id: EntryId) {
    if !contains_id(ids, &id) {
        ids.push(id);
    }
}

fn remove_id(ids: &mut Vec<EntryId>, id: &EntryId) {
    if let Some(position) = ids.iter().position(|candidate| candidate == id) {
        ids.remove(position);
    }
}

#[cfg(test)]
mod tests {
    use super::{SelectionModel, VisibleRange};
    use winds_core::contract::{EntryId, EntryIdIssuer, RootId};

    fn fixture_id(name: &str) -> EntryId {
        let hash = name.bytes().fold(0xcbf29ce484222325u64, |acc, byte| {
            (acc ^ u64::from(byte)).wrapping_mul(0x100000001b3)
        });
        EntryIdIssuer::new().issue_degraded(&RootId("fixture".to_owned()), 0, hash)
    }

    fn ids(names: &[&str]) -> Vec<EntryId> {
        names.iter().map(|name| fixture_id(name)).collect()
    }

    #[test]
    fn clamp_keeps_the_visible_window_inside_total() {
        assert_eq!(
            VisibleRange::clamp(3, 9, 5),
            VisibleRange { start: 3, end: 5 }
        );
        assert_eq!(
            VisibleRange::clamp(7, 9, 5),
            VisibleRange { start: 5, end: 5 }
        );
        assert_eq!(
            VisibleRange::clamp(2, 1, 5),
            VisibleRange { start: 2, end: 2 }
        );
    }

    #[test]
    fn selection_stores_only_logical_entry_ids() {
        fn assert_logical_set(ids: &[EntryId]) {
            for id in ids {
                let _: &EntryId = id;
            }
        }
        fn assert_logical_slot(slot: &Option<EntryId>) {
            let _: Option<&EntryId> = slot.as_ref();
        }

        let mut model = SelectionModel::new();
        let first = fixture_id("entry-1");
        model.select_one(first.clone());
        assert_logical_set(&model.selected);
        assert_logical_set(&model.excluded);
        assert_logical_slot(&model.anchor);
        assert_logical_slot(&model.focus);
        assert!(model.selected.contains(&first));
    }

    #[test]
    fn single_click_replaces_selection_and_sets_anchor() {
        let mut model = SelectionModel::new();
        let visible = ids(&["a", "b", "c"]);
        model.select_one(visible[0].clone());
        model.extend_range(&visible, visible[2].clone());
        model.select_one(visible[1].clone());

        assert_eq!(model.visible_selected(&visible), vec![visible[1].clone()]);
        assert_eq!(model.anchor(), Some(&visible[1]));
        assert_eq!(model.focus(), Some(&visible[1]));
    }

    #[test]
    fn scenario_case_keyboard_shift_range_extends_from_anchor() {
        let mut model = SelectionModel::new();
        let visible = ids(&["a", "b", "c", "d", "e"]);
        model.select_one(visible[1].clone());
        model.extend_range(&visible, visible[3].clone());

        assert_eq!(
            model.visible_selected(&visible),
            vec![visible[1].clone(), visible[2].clone(), visible[3].clone()]
        );
        assert_eq!(model.anchor(), Some(&visible[1]));
        assert_eq!(model.focus(), Some(&visible[3]));

        model.extend_range(&visible, visible[0].clone());
        assert_eq!(
            model.visible_selected(&visible),
            vec![visible[0].clone(), visible[1].clone()]
        );
    }

    #[test]
    fn shift_range_with_anchor_outside_visible_window_selects_target_only() {
        let mut model = SelectionModel::new();
        let first_page = ids(&["a", "b"]);
        let next_page = ids(&["c", "d"]);
        model.select_one(first_page[0].clone());
        model.extend_range(&next_page, next_page[1].clone());

        assert_eq!(
            model.visible_selected(&next_page),
            vec![next_page[1].clone()]
        );
        assert_eq!(model.anchor(), Some(&next_page[1]));
    }

    #[test]
    fn ctrl_click_toggles_single_entry() {
        let mut model = SelectionModel::new();
        let visible = ids(&["a", "b", "c"]);
        model.select_one(visible[0].clone());
        model.toggle_one(visible[1].clone());
        assert_eq!(
            model.visible_selected(&visible),
            vec![visible[0].clone(), visible[1].clone()]
        );

        model.toggle_one(visible[0].clone());
        assert_eq!(model.visible_selected(&visible), vec![visible[1].clone()]);
        assert_eq!(model.anchor(), Some(&visible[0]));
        assert_eq!(model.focus(), Some(&visible[0]));
    }

    #[test]
    fn select_all_then_paginate_new_entries_are_selected() {
        let mut model = SelectionModel::new();
        let first_page = ids(&["a", "b"]);
        let next_page = ids(&["c", "d"]);
        model.select_all();

        assert!(model.is_select_all());
        assert_eq!(model.visible_selected(&first_page), first_page);
        assert_eq!(model.visible_selected(&next_page), next_page);

        model.toggle_one(next_page[0].clone());
        assert!(model.is_select_all());
        assert_eq!(
            model.visible_selected(&next_page),
            vec![next_page[1].clone()]
        );
        assert_eq!(model.visible_selected(&first_page), first_page);
    }

    #[test]
    fn invert_selection_toggles_visible_entries() {
        let mut model = SelectionModel::new();
        let visible = ids(&["a", "b", "c"]);
        model.select_one(visible[0].clone());
        model.invert(&visible);
        assert_eq!(
            model.visible_selected(&visible),
            vec![visible[1].clone(), visible[2].clone()]
        );

        model.select_all();
        model.invert(&visible[..1]);
        assert!(model.is_select_all());
        assert_eq!(model.visible_selected(&visible[..1]), Vec::<EntryId>::new());
        assert_eq!(
            model.visible_selected(&visible[1..]),
            vec![visible[1].clone(), visible[2].clone()]
        );
    }

    #[test]
    fn visible_selected_follows_visible_window_order() {
        let mut model = SelectionModel::new();
        let visible = ids(&["a", "b", "c"]);
        model.select_one(visible[2].clone());
        model.toggle_one(visible[0].clone());
        assert_eq!(
            model.visible_selected(&visible),
            vec![visible[0].clone(), visible[2].clone()]
        );
    }

    #[test]
    fn clear_selection_drops_anchor_and_focus() {
        let mut model = SelectionModel::new();
        let visible = ids(&["a", "b"]);
        model.select_all();
        model.toggle_one(visible[0].clone());
        model.clear();

        assert!(!model.is_select_all());
        assert_eq!(model.visible_selected(&visible), Vec::<EntryId>::new());
        assert_eq!(model.anchor(), None);
        assert_eq!(model.focus(), None);
    }
}
