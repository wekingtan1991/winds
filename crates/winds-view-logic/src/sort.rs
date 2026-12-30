//! Column-header sort intent state machine and request cursor planning.
//!
//! The view layer only declares `SortIntent` values and column indicator states;
//! row ordering and sort-key snapshots stay in `winds-core`.

use winds_core::contract::{SnapshotId, SortDirection, SortField, SortIntent};

/// Columns exposed by the skeleton list header, in display order.
pub const SORTABLE_COLUMNS: [SortField; 4] = [
    SortField::Name,
    SortField::Modified,
    SortField::Kind,
    SortField::Size,
];

/// Active sort indicator state of one column.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ColumnSortState {
    /// This column is not driving an explicit sort intent.
    Inactive,
    /// This column is sorted ascending by an explicit user intent.
    Ascending,
    /// This column is sorted descending by an explicit user intent.
    Descending,
}

/// Target coordinates of the next page request after a sort change.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SortPageTarget {
    /// Snapshot cursor to reuse (`None` forces a fresh snapshot in core).
    pub snapshot: Option<SnapshotId>,
    /// Snapshot start index (`0` after a sort change).
    pub start: u64,
    /// Explicit sort intent to declare (`None` uses core's `DEFAULT_SORT`).
    pub sort: Option<SortIntent>,
}

/// Column-header sort state machine. Holds intent metadata only, never rows.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SortController {
    active: Option<SortIntent>,
}

impl SortController {
    /// Creates a controller with no explicit sort intent.
    pub const fn new() -> Self {
        Self { active: None }
    }

    /// Returns the explicit sort intent to send in `PageRequest.sort`.
    pub const fn intent(&self) -> Option<SortIntent> {
        self.active
    }

    /// Applies one click on `field` under the tri-state cycle:
    /// new field -> ascending, active ascending -> descending, active descending -> cleared.
    pub fn click(&mut self, field: SortField) -> Option<SortIntent> {
        self.active = match self.active {
            Some(SortIntent {
                field: active_field,
                direction: SortDirection::Ascending,
            }) if active_field == field => Some(SortIntent {
                field,
                direction: SortDirection::Descending,
            }),
            Some(SortIntent {
                field: active_field,
                direction: SortDirection::Descending,
            }) if active_field == field => None,
            _ => Some(SortIntent {
                field,
                direction: SortDirection::Ascending,
            }),
        };
        self.active
    }

    /// Returns the indicator state of `field` (`Inactive` when no explicit sort applies to it).
    pub fn column_state(&self, field: SortField) -> ColumnSortState {
        match self.active {
            Some(SortIntent {
                field: active_field,
                direction,
            }) if active_field == field => match direction {
                SortDirection::Ascending => ColumnSortState::Ascending,
                SortDirection::Descending => ColumnSortState::Descending,
            },
            _ => ColumnSortState::Inactive,
        }
    }

    /// Plans the next page request coordinates for the current intent given
    /// the window's current snapshot cursor.
    ///
    /// Explicit intents reuse a valid cursor so `winds-core` re-sorts the
    /// snapshot without rescanning. A cleared intent (`None`) drops the cursor
    /// because `snapshot: Some` with `sort: None` keeps the snapshot's previous
    /// sort; dropping the cursor makes core build a `DEFAULT_SORT` snapshot.
    pub const fn page_target(&self, current_snapshot: Option<SnapshotId>) -> SortPageTarget {
        SortPageTarget {
            snapshot: match self.active {
                Some(_) => current_snapshot,
                None => None,
            },
            start: 0,
            sort: self.active,
        }
    }
}

/// Stable lowercase token for `SortField` used in probe state snapshots.
pub const fn sort_field_key(field: SortField) -> &'static str {
    match field {
        SortField::Name => "name",
        SortField::Kind => "kind",
        SortField::Size => "size",
        SortField::Modified => "modified",
        SortField::Attributes => "attributes",
    }
}

/// Stable lowercase token for `SortDirection` used in probe state snapshots.
pub const fn sort_direction_key(direction: SortDirection) -> &'static str {
    match direction {
        SortDirection::Ascending => "ascending",
        SortDirection::Descending => "descending",
    }
}

/// Stable lowercase token for `ColumnSortState` used in probe state snapshots.
pub const fn column_sort_state_key(state: ColumnSortState) -> &'static str {
    match state {
        ColumnSortState::Inactive => "inactive",
        ColumnSortState::Ascending => "ascending",
        ColumnSortState::Descending => "descending",
    }
}

#[cfg(test)]
mod tests {
    use super::{
        ColumnSortState, SORTABLE_COLUMNS, SortController, SortPageTarget, column_sort_state_key,
        sort_direction_key, sort_field_key,
    };
    use winds_core::contract::{SnapshotId, SortDirection, SortField, SortIntent};

    fn intent(field: SortField, direction: SortDirection) -> Option<SortIntent> {
        Some(SortIntent { field, direction })
    }

    #[test]
    fn clicking_a_new_column_starts_ascending_and_switches_fields_to_ascending() {
        let mut controller = SortController::new();
        assert_eq!(controller.intent(), None);
        for field in SORTABLE_COLUMNS {
            assert_eq!(controller.column_state(field), ColumnSortState::Inactive);
        }

        assert_eq!(
            controller.click(SortField::Size),
            intent(SortField::Size, SortDirection::Ascending)
        );
        assert_eq!(
            controller.column_state(SortField::Size),
            ColumnSortState::Ascending
        );
        assert_eq!(
            controller.column_state(SortField::Name),
            ColumnSortState::Inactive
        );

        assert_eq!(
            controller.click(SortField::Modified),
            intent(SortField::Modified, SortDirection::Ascending)
        );
        assert_eq!(
            controller.column_state(SortField::Size),
            ColumnSortState::Inactive
        );
        assert_eq!(
            controller.column_state(SortField::Modified),
            ColumnSortState::Ascending
        );
    }

    #[test]
    fn clicking_the_same_column_cycles_ascending_descending_then_cleared() {
        let mut controller = SortController::new();
        assert_eq!(
            controller.click(SortField::Kind),
            intent(SortField::Kind, SortDirection::Ascending)
        );
        assert_eq!(
            controller.click(SortField::Kind),
            intent(SortField::Kind, SortDirection::Descending)
        );
        assert_eq!(
            controller.column_state(SortField::Kind),
            ColumnSortState::Descending
        );

        assert_eq!(controller.click(SortField::Kind), None);
        assert_eq!(controller.intent(), None);
        for field in SORTABLE_COLUMNS {
            assert_eq!(controller.column_state(field), ColumnSortState::Inactive);
        }

        assert_eq!(
            controller.click(SortField::Kind),
            intent(SortField::Kind, SortDirection::Ascending),
            "a fresh click after clearing starts ascending again"
        );
    }

    #[test]
    fn sortable_columns_and_state_keys_match_the_skeleton_contract() {
        assert_eq!(
            SORTABLE_COLUMNS,
            [
                SortField::Name,
                SortField::Modified,
                SortField::Kind,
                SortField::Size,
            ]
        );
        assert_eq!(sort_field_key(SortField::Name), "name");
        assert_eq!(sort_field_key(SortField::Modified), "modified");
        assert_eq!(sort_field_key(SortField::Kind), "kind");
        assert_eq!(sort_field_key(SortField::Size), "size");
        assert_eq!(sort_field_key(SortField::Attributes), "attributes");
        assert_eq!(sort_direction_key(SortDirection::Ascending), "ascending");
        assert_eq!(sort_direction_key(SortDirection::Descending), "descending");
        assert_eq!(column_sort_state_key(ColumnSortState::Inactive), "inactive");
        assert_eq!(
            column_sort_state_key(ColumnSortState::Ascending),
            "ascending"
        );
        assert_eq!(
            column_sort_state_key(ColumnSortState::Descending),
            "descending"
        );
    }

    #[test]
    fn page_target_reuses_snapshot_for_explicit_sort_and_drops_it_when_cleared() {
        let mut controller = SortController::new();
        assert_eq!(
            controller.page_target(Some(SnapshotId(9))),
            SortPageTarget {
                snapshot: None,
                start: 0,
                sort: None,
            },
            "cleared initial intent always starts from a fresh default snapshot"
        );

        controller.click(SortField::Size);
        assert_eq!(
            controller.page_target(Some(SnapshotId(9))),
            SortPageTarget {
                snapshot: Some(SnapshotId(9)),
                start: 0,
                sort: intent(SortField::Size, SortDirection::Ascending),
            }
        );

        controller.click(SortField::Size);
        assert_eq!(
            controller.page_target(Some(SnapshotId(9))),
            SortPageTarget {
                snapshot: Some(SnapshotId(9)),
                start: 0,
                sort: intent(SortField::Size, SortDirection::Descending),
            }
        );

        controller.click(SortField::Size);
        assert_eq!(
            controller.page_target(Some(SnapshotId(10))),
            SortPageTarget {
                snapshot: None,
                start: 0,
                sort: None,
            },
            "clearing explicit sort must not pass the old descending snapshot cursor"
        );
        assert_eq!(
            controller.page_target(None),
            SortPageTarget {
                snapshot: None,
                start: 0,
                sort: None,
            }
        );
    }
}
