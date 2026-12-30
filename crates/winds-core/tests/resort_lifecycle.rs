//! Integration tests for the sort-change request sequence driven by the view layer.
//!
//! The view layer only declares `PageRequest.sort`; these tests pin the core
//! response sequence: explicit sorts re-sort the snapshot into a new id and
//! invalidate the old cursor, clearing explicit sort requests
//! `(snapshot: None, sort: None)` which builds a `DEFAULT_SORT` snapshot, and
//! continuation pages reuse that new cursor.

use std::fs;
use std::path::Path;

use tempfile::tempdir;
use winds_core::contract::{
    DirTarget, DirectoryEnumerator, EntryRow, FilterIntent, PageRequest, PageResponse, RootId,
    SnapshotId, SortDirection, SortField, SortIntent,
};
use winds_core::listing::{DEFAULT_SORT, ListingEngine};

fn request(
    target: &DirTarget,
    start: u64,
    page_size: usize,
    snapshot: Option<SnapshotId>,
    sort: Option<SortIntent>,
) -> PageRequest {
    PageRequest {
        target: target.clone(),
        start,
        page_size,
        snapshot,
        sort,
        filter: FilterIntent::None,
    }
}

fn names(page: &PageResponse) -> Vec<String> {
    page.rows()
        .iter()
        .map(|row| match row {
            EntryRow::Data(entry) => entry.name.as_str().to_owned(),
            EntryRow::GroupHeader(_) => panic!("first release emits data rows only"),
        })
        .collect()
}

fn engine_with_root(path: &Path) -> (ListingEngine, RootId) {
    let mut engine = ListingEngine::new();
    let root = engine
        .register_root(path)
        .expect("temporary root registers");
    (engine, root)
}

#[test]
fn view_sort_sequence_resorts_snapshot_and_clears_to_default_sort() {
    let dir = tempdir().expect("temporary directory");
    fs::create_dir(dir.path().join("folder")).expect("create directory");
    fs::write(dir.path().join("a.txt"), "1").expect("write a");
    fs::write(dir.path().join("c.log"), "1234567890").expect("write c");
    fs::write(dir.path().join("b.txt"), "12345678901234567890").expect("write b");

    let (engine, root) = engine_with_root(dir.path());
    let target = engine.directory_target(&root, "").expect("root target");
    let sort = |field, direction| Some(SortIntent { field, direction });

    let initial = engine
        .list_page(&request(&target, 0, 10, None, None))
        .expect("initial default snapshot");
    let initial_snapshot = initial.cursor().snapshot;
    assert_eq!(
        names(&initial),
        ["folder", "a.txt", "b.txt", "c.log"],
        "page without sort uses DEFAULT_SORT name ascending"
    );

    let size_ascending = engine
        .list_page(&request(
            &target,
            0,
            10,
            Some(initial_snapshot),
            sort(SortField::Size, SortDirection::Ascending),
        ))
        .expect("explicit sort reuses the cursor to resort the snapshot");
    let ascending_snapshot = size_ascending.cursor().snapshot;
    assert_eq!(
        names(&size_ascending),
        ["folder", "a.txt", "c.log", "b.txt"]
    );
    assert!(size_ascending.cursor().snapshot_valid);
    assert_ne!(
        ascending_snapshot, initial_snapshot,
        "a sort change creates a new snapshot id in core"
    );

    let stale_initial = engine
        .list_page(&request(&target, 0, 10, Some(initial_snapshot), None))
        .expect("old cursor is reported invalid, not an error");
    assert!(stale_initial.rows().is_empty());
    assert!(!stale_initial.cursor().snapshot_valid);

    let size_descending = engine
        .list_page(&request(
            &target,
            0,
            10,
            Some(ascending_snapshot),
            sort(SortField::Size, SortDirection::Descending),
        ))
        .expect("same snapshot resorts again");
    let descending_snapshot = size_descending.cursor().snapshot;
    assert_eq!(
        names(&size_descending),
        ["folder", "b.txt", "c.log", "a.txt"]
    );
    assert_ne!(descending_snapshot, ascending_snapshot);
    let stale_ascending = engine
        .list_page(&request(&target, 0, 10, Some(ascending_snapshot), None))
        .expect("previous resort cursor is invalid");
    assert!(!stale_ascending.cursor().snapshot_valid);

    let cleared = engine
        .list_page(&request(&target, 0, 10, None, None))
        .expect("clearing explicit sort builds a fresh DEFAULT_SORT snapshot");
    let default_snapshot = cleared.cursor().snapshot;
    assert_eq!(
        names(&cleared),
        ["folder", "a.txt", "b.txt", "c.log"],
        "cleared explicit sort falls back to DEFAULT_SORT name ascending"
    );
    assert!(cleared.cursor().snapshot_valid);
    assert_eq!(DEFAULT_SORT.field, SortField::Name);
    assert!(
        !engine
            .list_page(&request(&target, 0, 10, Some(descending_snapshot), None))
            .expect("resort cursor replaced by the default snapshot")
            .cursor()
            .snapshot_valid
    );

    let continuation = engine
        .list_page(&request(&target, 2, 2, Some(default_snapshot), None))
        .expect("continuation page reuses the cleared default snapshot cursor");
    assert!(continuation.cursor().snapshot_valid);
    assert_eq!(continuation.cursor().snapshot, default_snapshot);
    assert_eq!(names(&continuation), ["b.txt", "c.log"]);

    let reused_default = engine
        .list_page(&request(&target, 0, 10, Some(default_snapshot), None))
        .expect("continuation pages stay on the same default snapshot");
    assert_eq!(reused_default.cursor().snapshot, default_snapshot);
    assert_eq!(
        names(&reused_default),
        ["folder", "a.txt", "b.txt", "c.log"]
    );
}

#[test]
fn sort_and_clear_spelling_follows_core_snapshot_rules() {
    let dir = tempdir().expect("temporary directory");
    fs::write(dir.path().join("a.txt"), "1").expect("write a");
    fs::write(dir.path().join("b.txt"), "12").expect("write b");

    let (engine, root) = engine_with_root(dir.path());
    let target = engine.directory_target(&root, "").expect("root target");

    let initial = engine
        .list_page(&request(&target, 0, 10, None, None))
        .expect("initial snapshot");
    let initial_snapshot = initial.cursor().snapshot;
    let sorted = engine
        .list_page(&request(
            &target,
            0,
            10,
            Some(initial_snapshot),
            Some(SortIntent {
                field: SortField::Size,
                direction: SortDirection::Descending,
            }),
        ))
        .expect("explicit sort");
    let sorted_snapshot = sorted.cursor().snapshot;

    // Keeping a valid cursor while omitting sort retains that snapshot's sort;
    // this is why the view layer drops the cursor when clearing explicit sort.
    let implicit = engine
        .list_page(&request(&target, 0, 10, Some(sorted_snapshot), None))
        .expect("snapshot cursor without sort keeps the snapshot sort");
    assert!(implicit.cursor().snapshot_valid);
    assert_eq!(implicit.cursor().snapshot, sorted_snapshot);
    assert_eq!(names(&implicit), ["b.txt", "a.txt"]);

    // Dropping the cursor with sort=None builds a DEFAULT_SORT snapshot.
    let reset = engine
        .list_page(&request(&target, 0, 10, None, None))
        .expect("custom-sort snapshot matched by clearing request");
    assert_eq!(names(&reset), ["a.txt", "b.txt"]);
    assert_ne!(reset.cursor().snapshot, sorted_snapshot);
    assert!(reset.cursor().snapshot_valid);
}
