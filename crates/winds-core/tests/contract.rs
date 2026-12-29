//! Contract assertions for paginated enumeration and `EntryId` issuance.
//!
//! These tests pin the interface shape: no whole-directory API, bounded pages,
//! opaque core-issued identifiers, and no path strings crossing the view boundary.

use std::time::{Duration, UNIX_EPOCH};

use winds_core::contract::{
    DirTarget, DirectoryEnumerator, EntryAttributes, EntryIdIssuer, EntryIdKind, EntryIdStability,
    EntryKind, EntryName, EntryRow, FileEntry, FileIdentity, FilterIntent, GroupHeader, PageCursor,
    PageRequest, PageResponse, PlaceholderState, RootId, RowKind, SnapshotId, SortDirection,
    SortField, SortIntent, VirtualRoot,
};
use winds_core::diagnostics::{DiagnosedError, MessageKey, UserFacingError};
use winds_core::listing::ListingError;

fn sample_file_entry(issuer: &EntryIdIssuer, root: &RootId, ordinal: u64) -> FileEntry {
    FileEntry {
        id: issuer.issue_from_file_identity(
            root,
            FileIdentity {
                volume_serial: 0x1234,
                file_id: u128::from(ordinal),
            },
        ),
        name: EntryName::new("中文 报告.txt").expect("valid file name"),
        kind: EntryKind::File,
        size: Some(42),
        modified: Some(UNIX_EPOCH + Duration::from_secs(1_700_000_000)),
        attributes: EntryAttributes {
            archive: true,
            ..EntryAttributes::default()
        },
        placeholder: PlaceholderState::Local,
    }
}

#[test]
fn enumeration_entry_point_returns_only_bounded_pages() {
    fn assert_page_signature<T: DirectoryEnumerator + ?Sized>(
        enumerate: fn(&T, &PageRequest) -> Result<PageResponse, ListingError>,
    ) {
        let _ = enumerate;
    }
    assert_page_signature::<dyn DirectoryEnumerator>(DirectoryEnumerator::list_page);

    let src_dir = concat!(env!("CARGO_MANIFEST_DIR"), "/src");
    let mut checked = 0;
    for item in std::fs::read_dir(src_dir).expect("core source directory exists") {
        let path = item.expect("readable directory entry").path();
        if path.extension().and_then(|ext| ext.to_str()) != Some("rs") {
            continue;
        }
        let source = std::fs::read_to_string(&path).expect("readable Rust source");
        checked += 1;
        for forbidden in ["-> Vec<FileEntry>", "-> Vec<EntryRow>"] {
            assert!(
                !source.contains(forbidden),
                "unbounded directory enumeration API in {}",
                path.display()
            );
        }
    }
    assert!(checked >= 5, "expected the winds-core source modules");
}

#[test]
fn page_intents_and_cursor_are_copy_and_cannot_carry_path_strings() {
    fn assert_copy<T: Copy>() {}

    // String and PathBuf are not Copy, so adding a path string to any of these
    // request or cursor types breaks this contract at compile time.
    assert_copy::<SnapshotId>();
    assert_copy::<PageCursor>();
    assert_copy::<SortIntent>();
    assert_copy::<SortField>();
    assert_copy::<SortDirection>();
    assert_copy::<FilterIntent>();
    assert_copy::<RowKind>();
    assert_copy::<EntryIdKind>();
    assert_copy::<EntryIdStability>();
    assert_copy::<EntryKind>();
    assert_copy::<EntryAttributes>();
    assert_copy::<PlaceholderState>();
}

#[test]
fn page_response_rejects_more_than_max_page_size_rows() {
    let issuer = EntryIdIssuer::new();
    let root = RootId("root-1".to_owned());
    let rows: Vec<EntryRow> = (0..=winds_core::MAX_PAGE_SIZE)
        .map(|ordinal| EntryRow::Data(sample_file_entry(&issuer, &root, ordinal as u64)))
        .collect();
    let count = rows.len() as u64;
    let cursor = PageCursor::new(SnapshotId(1), 0, count, count, true);

    let err = PageResponse::new(rows, cursor, EntryIdStability::Stable).unwrap_err();
    assert!(matches!(err, ListingError::PageTooLarge { .. }));
    assert_eq!(err.message_key(), MessageKey::LISTING_PAGE_TOO_LARGE);
    assert!(err.diagnostic_context().path.is_none());

    let bounded: Vec<EntryRow> = (0..winds_core::MAX_PAGE_SIZE)
        .map(|ordinal| EntryRow::Data(sample_file_entry(&issuer, &root, ordinal as u64)))
        .collect();
    let response = PageResponse::new(
        bounded,
        PageCursor::new(
            SnapshotId(1),
            0,
            winds_core::MAX_PAGE_SIZE as u64,
            winds_core::MAX_PAGE_SIZE as u64,
            true,
        ),
        EntryIdStability::Stable,
    )
    .expect("one page at the limit is valid");
    assert_eq!(response.rows().len(), winds_core::MAX_PAGE_SIZE);
}

#[test]
fn file_entry_carries_issued_id_and_metadata_without_path() {
    let issuer = EntryIdIssuer::new();
    let root = RootId("root-1".to_owned());
    let entry = sample_file_entry(&issuer, &root, 7);

    assert_eq!(entry.id.kind(), EntryIdKind::IssuedFile);
    assert_eq!(entry.name.as_str(), "中文 报告.txt");
    assert_eq!(entry.kind, EntryKind::File);
    assert_eq!(entry.size, Some(42));
    assert!(entry.modified.is_some());
    assert!(entry.attributes.archive);
    assert_eq!(entry.placeholder, PlaceholderState::Local);
    assert!(!format!("{:?}", entry.id).contains("报告"));
}

#[test]
fn ntfs_file_id_ids_are_stable_across_refreshes_and_distinct_per_file() {
    let issuer = EntryIdIssuer::new();
    let root = RootId("root-1".to_owned());
    let identity = FileIdentity {
        volume_serial: 0x1234,
        file_id: 0xABCD,
    };

    let first = issuer.issue_from_file_identity(&root, identity);
    let after_refresh = issuer.issue_from_file_identity(&root, identity);
    assert_eq!(first, after_refresh);
    assert_eq!(first.kind(), EntryIdKind::IssuedFile);

    let other_file = issuer.issue_from_file_identity(
        &root,
        FileIdentity {
            volume_serial: 0x1234,
            file_id: 0xABCE,
        },
    );
    assert_ne!(first, other_file);

    let other_volume = issuer.issue_from_file_identity(
        &root,
        FileIdentity {
            volume_serial: 0x1235,
            file_id: 0xABCD,
        },
    );
    assert_ne!(first, other_volume);
}

#[test]
fn degraded_filesystem_ids_declare_reissue_on_refresh() {
    let issuer = EntryIdIssuer::new();
    let root = RootId("root-1".to_owned());

    let first = issuer.issue_degraded(&root, 1, 0);
    let after_refresh = issuer.issue_degraded(&root, 2, 0);
    assert_ne!(first, after_refresh);
    assert_eq!(first.kind(), EntryIdKind::Degraded);

    let response = PageResponse::new(
        vec![],
        PageCursor::new(SnapshotId(1), 0, 0, 0, true),
        EntryIdStability::ReissuedOnRefresh,
    )
    .expect("empty page is valid");
    assert_eq!(response.id_stability(), EntryIdStability::ReissuedOnRefresh);
}

#[test]
fn virtual_root_ids_are_deterministic_issued_by_core_and_distinct() {
    let roots = [
        (VirtualRoot::ThisPc, VirtualRoot::ThisPc.entry_id()),
        (VirtualRoot::RecycleBin, VirtualRoot::RecycleBin.entry_id()),
        (VirtualRoot::Network, VirtualRoot::Network.entry_id()),
    ];
    for (root, id) in &roots {
        assert_eq!(id, &root.entry_id(), "virtual root id is deterministic");
        assert_eq!(id.kind(), EntryIdKind::VirtualRoot);
    }
    assert_ne!(roots[0].1, roots[1].1);
    assert_ne!(roots[0].1, roots[2].1);
    assert_ne!(roots[1].1, roots[2].1);

    let issued = EntryIdIssuer::new().issue_from_file_identity(
        &RootId("root-1".to_owned()),
        FileIdentity {
            volume_serial: 0,
            file_id: 1,
        },
    );
    assert_ne!(issued, roots[0].1);
}

#[test]
fn page_request_reserves_sort_filter_snapshot_and_rejects_oversize() {
    let request = PageRequest {
        target: DirTarget::new(VirtualRoot::ThisPc.entry_id()),
        start: 100,
        page_size: 50,
        snapshot: Some(SnapshotId(9)),
        sort: Some(SortIntent {
            field: SortField::Modified,
            direction: SortDirection::Descending,
        }),
        filter: FilterIntent::None,
    };
    assert!(request.validate().is_ok());

    let oversize = PageRequest {
        page_size: winds_core::MAX_PAGE_SIZE + 1,
        ..request
    };
    assert!(matches!(
        oversize.validate(),
        Err(ListingError::PageTooLarge { .. })
    ));
}

#[test]
fn group_header_row_kind_is_reserved_without_changing_page_shape() {
    let issuer = EntryIdIssuer::new();
    let root = RootId("root-1".to_owned());
    let header = EntryRow::GroupHeader(GroupHeader {
        label: "A".to_owned(),
    });
    let data = EntryRow::Data(sample_file_entry(&issuer, &root, 1));

    assert_eq!(header.row_kind(), RowKind::GroupHeader);
    assert_eq!(data.row_kind(), RowKind::Data);

    let response = PageResponse::new(
        vec![header, data],
        PageCursor::new(SnapshotId(1), 0, 2, 10, true),
        EntryIdStability::Stable,
    )
    .expect("group header fits in a page");
    assert_eq!(response.cursor().start, 0);
    assert_eq!(response.cursor().end, 2);
    assert_eq!(response.cursor().total, 10);
    assert!(response.cursor().snapshot_valid);
}

#[test]
fn entry_name_rejects_path_separators_and_traversal_segments() {
    assert_eq!(
        EntryName::new("中文 报告.txt")
            .expect("valid file name")
            .as_str(),
        "中文 报告.txt"
    );
    assert!(EntryName::new(r"子目录\文件.txt").is_none());
    assert!(EntryName::new("dir/file.txt").is_none());
    assert!(EntryName::new("..").is_none());
    assert!(EntryName::new("").is_none());
}

#[test]
fn dir_target_carries_only_issued_logical_id() {
    let id = VirtualRoot::ThisPc.entry_id();
    let target = DirTarget::new(id.clone());
    assert_eq!(target.entry_id(), &id);
}
