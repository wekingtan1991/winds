//! Unit tests for the context-menu target classifier (WND-137).
//!
//! The classifier consumes absolute snapshot row numbers, so the tests feed
//! it synthetic page windows: a scrolled window (`start() > 0`) whose rows
//! the page-slice indexing of the original implementation would have read at
//! the wrong offset, with a directory in the loaded range to make the
//! misclassification observable.

use winds_core::contract::{
    EntryAttributes, EntryIdIssuer, EntryIdStability, EntryKind, EntryName, EntryRow, FileEntry,
    PageCursor, PageResponse, PlaceholderState, RootId, SnapshotId,
};
use winds_view_logic::window::PageWindow;

use super::super::menus::{MenuTargetKind, OPEN_SELECTION_LIMIT};
use super::menu_target_kind_for;

fn data_row(index: usize, kind: EntryKind, name: &str) -> EntryRow {
    let id = EntryIdIssuer::new().issue_degraded(&RootId("test".to_owned()), 0, index as u64);
    EntryRow::Data(FileEntry {
        id,
        name: EntryName::new(name).expect("valid test name"),
        kind,
        size: Some(index as u64),
        modified: None,
        attributes: EntryAttributes::default(),
        placeholder: PlaceholderState::Local,
    })
}

/// A scrolled window that starts at absolute row 200 and holds 22 rows: the
/// row at absolute 206 is a directory, every other row is a file.
fn scrolled_window_with_one_directory() -> PageWindow {
    let rows: Vec<EntryRow> = (200..222)
        .map(|index| {
            if index == 206 {
                data_row(index, EntryKind::Directory, "folder")
            } else {
                data_row(index, EntryKind::File, &format!("row-{index}"))
            }
        })
        .collect();
    let mut window = PageWindow::empty();
    assert!(
        window.apply(
            &PageResponse::new(
                rows,
                PageCursor::new(SnapshotId(1), 200, 222, 500, true),
                EntryIdStability::Stable,
            )
            .expect("bounded test page")
        )
    );
    window
}

#[test]
fn a_scrolled_page_classifies_the_directory_at_its_absolute_row() {
    let window = scrolled_window_with_one_directory();
    assert_eq!(window.start(), 200, "the fixture precondition is a scroll");
    // The absolute row number must reach the directory: indexing the page
    // slice instead reads past the loaded rows and reports a file.
    assert_eq!(
        menu_target_kind_for(&window, &[206]),
        MenuTargetKind::SingleFolder,
        "the selected directory sits at absolute row 206"
    );
    assert_eq!(
        menu_target_kind_for(&window, &[207]),
        MenuTargetKind::SingleFile,
        "a selected file stays the file model"
    );
}

#[test]
fn the_count_branches_do_not_read_rows() {
    let window = scrolled_window_with_one_directory();
    assert_eq!(
        menu_target_kind_for(&window, &[]),
        MenuTargetKind::Background,
        "no selection acts on the background"
    );
    let within: Vec<usize> = (0..OPEN_SELECTION_LIMIT).collect();
    assert_eq!(
        menu_target_kind_for(&window, &within),
        MenuTargetKind::MultiWithinOpenLimit
    );
    let mut over = within.clone();
    over.push(OPEN_SELECTION_LIMIT);
    assert_eq!(
        menu_target_kind_for(&window, &over),
        MenuTargetKind::MultiOverOpenLimit
    );
}
