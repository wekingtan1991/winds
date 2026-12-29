//! Pure geometry conversion from marquee rectangles to visible row ranges.

use std::ops::Range;

use crate::keybinding::Modifiers;
use crate::selection::SelectionModel;
use winds_core::contract::EntryId;

/// Axis-aligned rectangle in viewport coordinates; negative extents allowed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rect {
    /// Left edge coordinate.
    pub x: i32,
    /// Top edge coordinate.
    pub y: i32,
    /// Horizontal extent; negative values indicate a backwards drag.
    pub width: i32,
    /// Vertical extent; negative values indicate a backwards drag.
    pub height: i32,
}

impl Rect {
    /// Normalize negative extents into a top-left origin with positive size.
    pub fn normalized(self) -> Self {
        let x = if self.width < 0 {
            self.x.saturating_add(self.width)
        } else {
            self.x
        };
        let y = if self.height < 0 {
            self.y.saturating_add(self.height)
        } else {
            self.y
        };
        Self {
            x,
            y,
            width: self.width.saturating_abs(),
            height: self.height.saturating_abs(),
        }
    }
}

/// Vertical geometry of a single row in viewport coordinates.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RowGeometry {
    /// Top edge of the row.
    pub top: i32,
    /// Height of the row; non-positive rows are not selectable.
    pub height: i32,
}

/// Return the half-open row range `[start, end)` intersecting `rect`.
pub fn rows_intersecting_rect(rows: &[RowGeometry], rect: Rect) -> Option<Range<usize>> {
    let rect = rect.normalized();
    let rect_bottom = rect.y.saturating_add(rect.height);
    let mut first = None;
    let mut last = None;
    for (index, row) in rows.iter().enumerate() {
        if row.height <= 0 {
            continue;
        }
        let row_bottom = row.top.saturating_add(row.height);
        if row.top < rect_bottom && rect.y < row_bottom {
            first.get_or_insert(index);
            last = Some(index);
        }
    }
    Some(first?..last?.saturating_add(1))
}

/// Apply a marquee rectangle to the selection within the visible window.
pub fn select_rows_in_rect(
    selection: &mut SelectionModel,
    visible_ids: &[EntryId],
    rows: &[RowGeometry],
    rect: Rect,
    modifiers: Modifiers,
) -> Option<Range<usize>> {
    let bound = rows.len().min(visible_ids.len());
    let Some(range) = rows_intersecting_rect(&rows[..bound], rect) else {
        if !modifiers.ctrl && !modifiers.shift {
            selection.clear();
        }
        return None;
    };
    let ids = &visible_ids[range.clone()];
    if modifiers.shift {
        let target = if rect.height < 0 {
            ids.first()
        } else {
            ids.last()
        };
        if let Some(target) = target {
            selection.extend_range(visible_ids, target.clone());
        }
    } else if modifiers.ctrl {
        selection.add_visible(ids);
    } else {
        selection.replace_with(ids);
    }
    Some(range)
}

#[cfg(test)]
mod tests {
    use super::{Rect, RowGeometry, rows_intersecting_rect, select_rows_in_rect};
    use crate::keybinding::Modifiers;
    use crate::selection::SelectionModel;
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

    fn rows() -> Vec<RowGeometry> {
        (0..5)
            .map(|index| RowGeometry {
                top: index * 20,
                height: 20,
            })
            .collect()
    }

    fn mods(ctrl: bool, shift: bool) -> Modifiers {
        Modifiers::new(ctrl, false, shift, false)
    }

    #[test]
    fn scenario_case_marquee_selects_rows_intersecting_rect() {
        let mut selection = SelectionModel::new();
        let visible = ids(&["a", "b", "c", "d", "e"]);
        let rect = Rect {
            x: 0,
            y: 25,
            width: 100,
            height: 35,
        };
        let range =
            select_rows_in_rect(&mut selection, &visible, &rows(), rect, mods(false, false))
                .unwrap();

        assert_eq!(range, 1..3);
        assert_eq!(
            selection.visible_selected(&visible),
            vec![visible[1].clone(), visible[2].clone()]
        );
    }

    #[test]
    fn marquee_handles_rectangular_drag_in_any_direction() {
        let rect = Rect {
            x: 80,
            y: 70,
            width: -60,
            height: -50,
        };
        assert_eq!(rows_intersecting_rect(&rows(), rect), Some(1..4));
    }

    #[test]
    fn rows_intersecting_rect_ignores_zero_height_and_touching_edges() {
        let mut geometry = rows();
        geometry[2].height = 0;
        assert_eq!(
            rows_intersecting_rect(
                &geometry,
                Rect {
                    x: 0,
                    y: 40,
                    width: 50,
                    height: 0,
                }
            ),
            None
        );
        assert_eq!(
            rows_intersecting_rect(
                &geometry,
                Rect {
                    x: 0,
                    y: 20,
                    width: 50,
                    height: 20,
                }
            ),
            Some(1..2)
        );
    }

    #[test]
    fn marquee_ctrl_union_preserves_previous_selection() {
        let mut selection = SelectionModel::new();
        let visible = ids(&["a", "b", "c", "d", "e"]);
        selection.select_one(visible[4].clone());
        select_rows_in_rect(
            &mut selection,
            &visible,
            &rows(),
            Rect {
                x: 0,
                y: 5,
                width: 50,
                height: 10,
            },
            mods(true, false),
        );

        assert_eq!(
            selection.visible_selected(&visible),
            vec![visible[0].clone(), visible[4].clone()]
        );
    }

    #[test]
    fn marquee_shift_extends_from_anchor() {
        let mut selection = SelectionModel::new();
        let visible = ids(&["a", "b", "c", "d", "e"]);
        selection.select_one(visible[1].clone());
        select_rows_in_rect(
            &mut selection,
            &visible,
            &rows(),
            Rect {
                x: 0,
                y: 65,
                width: 50,
                height: 10,
            },
            mods(false, true),
        );

        assert_eq!(
            selection.visible_selected(&visible),
            vec![visible[1].clone(), visible[2].clone(), visible[3].clone()]
        );
    }

    #[test]
    fn marquee_shift_drag_up_extends_to_drag_end_row() {
        let mut selection = SelectionModel::new();
        let visible = ids(&["a", "b", "c", "d", "e"]);
        selection.select_one(visible[3].clone());
        select_rows_in_rect(
            &mut selection,
            &visible,
            &rows(),
            Rect {
                x: 0,
                y: 70,
                width: 50,
                height: -50,
            },
            mods(false, true),
        );

        assert_eq!(
            selection.visible_selected(&visible),
            vec![visible[1].clone(), visible[2].clone(), visible[3].clone()]
        );
    }

    #[test]
    fn marquee_without_intersection_clears_plain_selection() {
        let mut selection = SelectionModel::new();
        let visible = ids(&["a", "b", "c"]);
        selection.select_one(visible[0].clone());
        let range = select_rows_in_rect(
            &mut selection,
            &visible,
            &rows(),
            Rect {
                x: 0,
                y: 500,
                width: 10,
                height: 10,
            },
            mods(false, false),
        );
        assert_eq!(range, None);
        assert_eq!(selection.visible_selected(&visible), Vec::<EntryId>::new());
    }
}
