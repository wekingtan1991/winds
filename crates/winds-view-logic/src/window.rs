//! Visible-window math and paged listing window planning.
//!
//! The view layer holds only one bounded page window of rows plus the total row
//! count. Scrolling to an unloaded range yields a [`PageRange`] describing the
//! next bounded page request; the view never walks the directory itself.

use winds_core::contract::{EntryRow, PageResponse, SnapshotId};

use crate::selection::VisibleRange;

/// Number of rows requested per page by the single-pane list.
pub const LIST_PAGE_SIZE: usize = 200;

/// Bounded page interval requested from the enumeration use case.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PageRange {
    /// Inclusive start row in the current snapshot.
    pub start: usize,
    /// Number of rows to request, at most [`winds_core::MAX_PAGE_SIZE`].
    pub page_size: usize,
}

impl PageRange {
    /// Exclusive end row of this page.
    pub fn end(self) -> usize {
        self.start.saturating_add(self.page_size)
    }
}

/// The bounded slice of snapshot rows currently held by the view.
///
/// Rows outside the loaded page are not retained; the cursor total still gives
/// the virtualized list its full scrollable height.
#[derive(Clone, Debug, Default)]
pub struct PageWindow {
    snapshot: Option<SnapshotId>,
    start: usize,
    rows: Vec<EntryRow>,
    total: usize,
    valid: bool,
}

impl PageWindow {
    /// Creates an empty window that has not loaded any page yet.
    pub fn empty() -> Self {
        Self::default()
    }

    /// Replaces the loaded window with one page response.
    ///
    /// Returns the cursor's snapshot validity. An invalid snapshot clears the
    /// rows so the caller starts a fresh snapshot request with no cursor.
    pub fn apply(&mut self, page: &PageResponse) -> bool {
        let cursor = page.cursor();
        self.start = usize::try_from(cursor.start).unwrap_or(usize::MAX);
        self.total = usize::try_from(cursor.total).unwrap_or(usize::MAX);
        self.valid = cursor.snapshot_valid;
        if self.valid {
            self.snapshot = Some(cursor.snapshot);
            self.rows = page.rows().to_vec();
        } else {
            self.snapshot = None;
            self.rows.clear();
        }
        self.valid
    }

    /// Snapshot identifier reused by continuation pages, if the window is valid.
    pub fn snapshot(&self) -> Option<SnapshotId> {
        self.snapshot
    }

    /// Inclusive index of the first loaded row.
    pub fn start(&self) -> usize {
        self.start
    }

    /// Exclusive index one past the last loaded row.
    pub fn end(&self) -> usize {
        self.start.saturating_add(self.rows.len())
    }

    /// Number of rows in the loaded page.
    pub fn len(&self) -> usize {
        self.rows.len()
    }

    /// Reports whether no rows are loaded.
    pub fn is_empty(&self) -> bool {
        self.rows.is_empty()
    }

    /// Total row count of the snapshot at enumeration time.
    pub fn total(&self) -> usize {
        self.total
    }

    /// Whether the loaded page belongs to a valid snapshot.
    pub fn is_valid(&self) -> bool {
        self.valid
    }

    /// Returns the row at an absolute snapshot index when it is loaded.
    pub fn row(&self, index: usize) -> Option<&EntryRow> {
        if !self.valid || index < self.start {
            return None;
        }
        self.rows.get(index - self.start)
    }

    /// Rows currently held by this window.
    pub fn rows(&self) -> &[EntryRow] {
        &self.rows
    }

    /// Plans the next bounded page request for `visible`, or `None` when the
    /// visible range is already covered by the loaded window.
    pub fn request_for_visible(
        &self,
        visible: VisibleRange,
        page_size: usize,
    ) -> Option<PageRange> {
        if visible.end <= visible.start || page_size == 0 {
            return None;
        }
        let page_size = page_size.clamp(1, winds_core::MAX_PAGE_SIZE);
        if self.valid
            && self.snapshot.is_some()
            && visible.start >= self.start
            && visible.end <= self.end()
        {
            return None;
        }
        let start = visible.start;
        let remaining = self.total.saturating_sub(start);
        if remaining == 0 {
            return None;
        }
        let span = visible.end.saturating_sub(start).max(page_size);
        let count = span.clamp(1, winds_core::MAX_PAGE_SIZE).min(remaining);
        (count > 0).then_some(PageRange {
            start,
            page_size: count,
        })
    }
}

/// Converts a pixel scroll position into the half-open range of visible rows.
///
/// Non-positive, non-finite or overflowing inputs yield an empty window or a
/// range clamped to `[0, total_rows]` instead of panicking or dividing by zero.
pub fn visible_rows(
    scroll_y: f32,
    viewport_height: f32,
    row_height: f32,
    total_rows: usize,
) -> VisibleRange {
    if total_rows == 0
        || !scroll_y.is_finite()
        || !viewport_height.is_finite()
        || !row_height.is_finite()
        || viewport_height <= 0.0
        || row_height <= 0.0
    {
        return VisibleRange { start: 0, end: 0 };
    }
    let scroll_top = scroll_y.max(0.0) as f64;
    let viewport = viewport_height as f64;
    let row = row_height as f64;
    let total = total_rows as f64;
    let first = (scroll_top / row).floor();
    if first >= total {
        return VisibleRange {
            start: total_rows,
            end: total_rows,
        };
    }
    let last = ((scroll_top + viewport) / row).ceil();
    if last <= 0.0 {
        return VisibleRange { start: 0, end: 0 };
    }
    let start = (first as usize).min(total_rows);
    let end = if last >= total {
        total_rows
    } else {
        (last as usize).clamp(start, total_rows)
    };
    VisibleRange { start, end }
}

#[cfg(test)]
mod tests {
    use super::{LIST_PAGE_SIZE, PageRange, PageWindow, visible_rows};
    use crate::selection::VisibleRange;
    use winds_core::contract::{
        EntryAttributes, EntryIdIssuer, EntryIdStability, EntryKind, EntryName, EntryRow,
        FileEntry, PageCursor, PageResponse, PlaceholderState, RootId, SnapshotId,
    };

    fn data_row(index: usize) -> EntryRow {
        let id = EntryIdIssuer::new().issue_degraded(&RootId("test".to_owned()), 0, index as u64);
        EntryRow::Data(FileEntry {
            id,
            name: EntryName::new(format!("row-{index}")).expect("valid test name"),
            kind: EntryKind::File,
            size: Some(index as u64),
            modified: None,
            attributes: EntryAttributes::default(),
            placeholder: PlaceholderState::Local,
        })
    }

    fn page(start: usize, count: usize, total: usize, snapshot: u64) -> PageResponse {
        let rows = (start..start + count).map(data_row).collect();
        PageResponse::new(
            rows,
            PageCursor::new(
                SnapshotId(snapshot),
                start as u64,
                (start + count) as u64,
                total as u64,
                true,
            ),
            EntryIdStability::Stable,
        )
        .expect("bounded test page")
    }

    fn window(start: usize, count: usize, total: usize) -> PageWindow {
        let mut window = PageWindow::empty();
        assert!(window.apply(&page(start, count, total, 1)));
        window
    }

    #[test]
    fn visible_rows_clamps_scroll_and_rejects_invalid_metrics() {
        assert_eq!(
            visible_rows(-50.0, 100.0, 20.0, 10),
            VisibleRange { start: 0, end: 5 }
        );
        assert_eq!(
            visible_rows(45.0, 100.0, 20.0, 100),
            VisibleRange { start: 2, end: 8 }
        );
        assert_eq!(
            visible_rows(100_000.0, 360.0, 36.0, 500),
            VisibleRange {
                start: 500,
                end: 500
            }
        );
        for (scroll, viewport, row, total) in [
            (0.0, 100.0, 0.0, 10),
            (0.0, 100.0, -32.0, 10),
            (0.0, 0.0, 20.0, 10),
            (0.0, -10.0, 20.0, 10),
            (f32::NAN, 100.0, 20.0, 10),
            (f32::INFINITY, 100.0, 20.0, 10),
            (0.0, 100.0, 20.0, 0),
        ] {
            assert_eq!(
                visible_rows(scroll, viewport, row, total),
                VisibleRange { start: 0, end: 0 },
                "invalid metrics {scroll}/{viewport}/{row}/{total} must be empty"
            );
        }
    }

    #[test]
    fn request_for_visible_returns_none_while_the_window_covers_the_range() {
        let loaded = window(0, 20, 100);
        assert_eq!(
            loaded.request_for_visible(VisibleRange { start: 0, end: 10 }, 20),
            None
        );
        assert_eq!(
            loaded.request_for_visible(VisibleRange { start: 5, end: 20 }, 20),
            None
        );
        assert_eq!(
            loaded.request_for_visible(VisibleRange { start: 0, end: 0 }, 20),
            None
        );
        assert_eq!(
            loaded.request_for_visible(VisibleRange { start: 0, end: 10 }, 0),
            None
        );
    }

    #[test]
    fn request_for_visible_handles_backward_scroll_and_tail_pages() {
        let loaded = window(20, 20, 45);
        assert_eq!(
            loaded.request_for_visible(VisibleRange { start: 2, end: 12 }, 20),
            Some(PageRange {
                start: 2,
                page_size: 20
            })
        );
        let tail = window(20, 20, 45);
        assert_eq!(
            tail.request_for_visible(VisibleRange { start: 35, end: 45 }, 20),
            Some(PageRange {
                start: 35,
                page_size: 10
            })
        );
        let last_loaded = window(40, 5, 45);
        assert_eq!(
            last_loaded.request_for_visible(VisibleRange { start: 40, end: 45 }, 20),
            None
        );
    }

    #[test]
    fn invalid_snapshot_clears_rows_and_drops_the_cursor() {
        let mut loaded = window(0, 20, 100);
        let invalid = PageResponse::new(
            Vec::new(),
            PageCursor::new(SnapshotId(7), 0, 0, 0, false),
            EntryIdStability::Stable,
        )
        .expect("empty invalid page");
        assert!(!loaded.apply(&invalid));
        assert!(loaded.is_empty());
        assert_eq!(loaded.snapshot(), None);
        assert_eq!(loaded.total(), 0);
        assert!(loaded.row(0).is_none());
    }

    #[test]
    fn page_window_exposes_only_loaded_rows() {
        let loaded = window(20, 20, 100);
        assert_eq!(loaded.start(), 20);
        assert_eq!(loaded.end(), 40);
        assert_eq!(loaded.total(), 100);
        assert!(loaded.row(19).is_none());
        assert!(loaded.row(20).is_some());
        assert!(loaded.row(39).is_some());
        assert!(loaded.row(40).is_none());
        assert_eq!(loaded.rows().len(), 20);
    }

    #[test]
    fn scenario_case_scroll_requests_next_page_on_unloaded_range() {
        let total = 450;
        let first = window(0, LIST_PAGE_SIZE, total);
        let covered = visible_rows(0.0, 720.0, 36.0, total);
        assert_eq!(
            first.request_for_visible(covered, LIST_PAGE_SIZE),
            None,
            "the first page covers the initial viewport"
        );

        let scroll_y = LIST_PAGE_SIZE as f32 * 36.0 + 18.0;
        let visible = visible_rows(scroll_y, 720.0, 36.0, total);
        assert_eq!(
            visible,
            VisibleRange {
                start: LIST_PAGE_SIZE,
                end: LIST_PAGE_SIZE + 21
            }
        );
        let request = first
            .request_for_visible(visible, LIST_PAGE_SIZE)
            .expect("scrolling to an unloaded range requests the next page");
        assert_eq!(
            request,
            PageRange {
                start: LIST_PAGE_SIZE,
                page_size: LIST_PAGE_SIZE
            }
        );

        let mut next = first.clone();
        assert!(next.apply(&page(request.start, request.page_size, total, 1)));
        assert_eq!(
            next.request_for_visible(visible, LIST_PAGE_SIZE),
            None,
            "the loaded next page covers the visible range"
        );
        assert!(next.row(LIST_PAGE_SIZE).is_some());
    }
}
