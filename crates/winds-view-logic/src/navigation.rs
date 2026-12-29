//! Keyboard navigation intent and scroll-follow computation.

use crate::keybinding::{CommandIntent, Modifiers};
use crate::selection::VisibleRange;
use winds_core::contract::EntryId;

/// Direction the host should scroll to bring the target row into view.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ScrollFollow {
    /// Target is already inside the visible window.
    None,
    /// Target is above the visible window.
    ScrollUp {
        /// Row index the host should bring into view.
        target_row: usize,
    },
    /// Target is below the visible window.
    ScrollDown {
        /// Row index the host should bring into view.
        target_row: usize,
    },
}

/// Result of a keyboard navigation step; carries no UI handles or paths.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NavigationIntent {
    /// Target row index in the sorted snapshot.
    pub target_row: usize,
    /// Logical id of the target when it lies inside the visible window.
    pub target_id: Option<EntryId>,
    /// Scroll direction needed to follow the target.
    pub scroll_follow: ScrollFollow,
    /// Whether Shift was held so the selection should extend from the anchor.
    pub extend_selection: bool,
}

/// Compute the target row for a navigation command without touching the UI.
pub fn navigation_target(
    intent: CommandIntent,
    focused_row: Option<usize>,
    total_rows: usize,
    page_size: usize,
) -> Option<usize> {
    if total_rows == 0 {
        return None;
    }
    let page = page_size.max(1);
    let last = total_rows - 1;
    let focused_row = focused_row.map(|row| row.min(last));
    match intent {
        CommandIntent::MoveUp => Some(focused_row.map(|row| row.saturating_sub(1)).unwrap_or(last)),
        CommandIntent::MoveDown => Some(
            focused_row
                .map(|row| row.saturating_add(1).min(last))
                .unwrap_or(0),
        ),
        CommandIntent::MoveToFirst => Some(0),
        CommandIntent::MoveToLast => Some(last),
        CommandIntent::PageUp => Some(
            focused_row
                .map(|row| row.saturating_sub(page))
                .unwrap_or_else(|| last.saturating_sub(page)),
        ),
        CommandIntent::PageDown => Some(
            focused_row
                .map(|row| row.saturating_add(page).min(last))
                .unwrap_or_else(|| page.min(last)),
        ),
        _ => None,
    }
}

/// Compute the scroll direction needed to make `target_row` visible.
pub fn scroll_follow(target_row: usize, visible_range: VisibleRange) -> ScrollFollow {
    if target_row < visible_range.start {
        ScrollFollow::ScrollUp { target_row }
    } else if target_row >= visible_range.end {
        ScrollFollow::ScrollDown { target_row }
    } else {
        ScrollFollow::None
    }
}

/// Resolve a keyboard navigation step into a target and a scroll-follow intent.
pub fn resolve_navigation(
    intent: CommandIntent,
    modifiers: Modifiers,
    focused_row: Option<usize>,
    visible_range: VisibleRange,
    visible_ids: &[EntryId],
    total_rows: usize,
    page_size: usize,
) -> Option<NavigationIntent> {
    let target_row = navigation_target(intent, focused_row, total_rows, page_size)?;
    let target_id = target_row
        .checked_sub(visible_range.start)
        .and_then(|offset| visible_ids.get(offset))
        .cloned();
    Some(NavigationIntent {
        target_row,
        target_id,
        scroll_follow: scroll_follow(target_row, visible_range),
        extend_selection: modifiers.shift,
    })
}

#[cfg(test)]
mod tests {
    use super::{ScrollFollow, navigation_target, resolve_navigation, scroll_follow};
    use crate::keybinding::{CommandIntent, Modifiers};
    use crate::selection::{SelectionModel, VisibleRange};
    use winds_core::contract::{EntryId, EntryIdIssuer, RootId};

    fn ids(names: &[&str]) -> Vec<EntryId> {
        let issuer = EntryIdIssuer::new();
        let root = RootId("fixture".to_owned());
        names
            .iter()
            .map(|name| {
                let hash = name.bytes().fold(0xcbf29ce484222325u64, |acc, byte| {
                    (acc ^ u64::from(byte)).wrapping_mul(0x100000001b3)
                });
                issuer.issue_degraded(&root, 0, hash)
            })
            .collect()
    }

    fn mods(shift: bool) -> Modifiers {
        Modifiers::new(false, false, shift, false)
    }

    #[test]
    fn navigation_target_clamps_to_bounds_and_handles_empty_view() {
        assert_eq!(navigation_target(CommandIntent::MoveUp, None, 0, 10), None);
        assert_eq!(
            navigation_target(CommandIntent::MoveUp, Some(0), 5, 10),
            Some(0)
        );
        assert_eq!(
            navigation_target(CommandIntent::MoveDown, Some(4), 5, 10),
            Some(4)
        );
        assert_eq!(
            navigation_target(CommandIntent::MoveToFirst, Some(3), 5, 10),
            Some(0)
        );
        assert_eq!(
            navigation_target(CommandIntent::MoveToLast, Some(1), 5, 10),
            Some(4)
        );
        assert_eq!(
            navigation_target(CommandIntent::MoveUp, Some(10), 5, 10),
            Some(3)
        );
        assert_eq!(
            navigation_target(CommandIntent::PageUp, Some(10), 5, 10),
            Some(0)
        );
        assert_eq!(
            navigation_target(CommandIntent::Rename, Some(1), 5, 10),
            None
        );
    }

    #[test]
    fn page_navigation_uses_page_size() {
        assert_eq!(
            navigation_target(CommandIntent::PageUp, Some(6), 10, 3),
            Some(3)
        );
        assert_eq!(
            navigation_target(CommandIntent::PageDown, Some(6), 10, 3),
            Some(9)
        );
        assert_eq!(
            navigation_target(CommandIntent::PageDown, None, 10, 3),
            Some(3)
        );
        assert_eq!(
            navigation_target(CommandIntent::PageUp, None, 10, 3),
            Some(6)
        );
        assert_eq!(
            navigation_target(CommandIntent::PageDown, Some(0), 10, 0),
            Some(1)
        );
    }

    #[test]
    fn scroll_follow_reports_direction_for_out_of_view_target() {
        let window = VisibleRange { start: 10, end: 20 };
        assert_eq!(scroll_follow(15, window), ScrollFollow::None);
        assert_eq!(
            scroll_follow(9, window),
            ScrollFollow::ScrollUp { target_row: 9 }
        );
        assert_eq!(
            scroll_follow(20, window),
            ScrollFollow::ScrollDown { target_row: 20 }
        );
    }

    #[test]
    fn keyboard_navigation_produces_scroll_follow_intent() {
        let visible = ids(&["a", "b", "c", "d"]);
        let window = VisibleRange { start: 10, end: 14 };
        let intent = resolve_navigation(
            CommandIntent::MoveDown,
            mods(false),
            Some(11),
            window,
            &visible,
            20,
            4,
        )
        .unwrap();

        assert_eq!(intent.target_row, 12);
        assert_eq!(intent.target_id, Some(visible[2].clone()));
        assert_eq!(intent.scroll_follow, ScrollFollow::None);
        assert!(!intent.extend_selection);

        let out_of_view = resolve_navigation(
            CommandIntent::MoveDown,
            mods(false),
            Some(13),
            window,
            &visible,
            20,
            4,
        )
        .unwrap();
        assert_eq!(out_of_view.target_row, 14);
        assert_eq!(out_of_view.target_id, None);
        assert_eq!(
            out_of_view.scroll_follow,
            ScrollFollow::ScrollDown { target_row: 14 }
        );

        let stale_focus = resolve_navigation(
            CommandIntent::MoveUp,
            mods(false),
            Some(30),
            VisibleRange { start: 15, end: 20 },
            &visible,
            20,
            4,
        )
        .unwrap();
        assert_eq!(stale_focus.target_row, 18);
        assert_eq!(stale_focus.scroll_follow, ScrollFollow::None);
    }

    #[test]
    fn keyboard_navigation_extends_selection_when_shift_held() {
        let visible = ids(&["a", "b", "c", "d"]);
        let window = VisibleRange { start: 0, end: 4 };
        let intent = resolve_navigation(
            CommandIntent::MoveDown,
            mods(true),
            Some(1),
            window,
            &visible,
            4,
            4,
        )
        .unwrap();
        assert!(intent.extend_selection);

        let mut selection = SelectionModel::new();
        selection.select_one(visible[1].clone());
        if intent.extend_selection
            && let Some(id) = intent.target_id
        {
            selection.extend_range(&visible, id);
        }
        assert_eq!(
            selection.visible_selected(&visible),
            vec![visible[1].clone(), visible[2].clone()]
        );
    }
}
