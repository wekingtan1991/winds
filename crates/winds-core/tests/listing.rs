//! Integration tests for real paginated directory enumeration and snapshots.

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

use tempfile::tempdir;
use winds_core::contract::{
    DirTarget, DirectoryEnumerator, EntryIdIssuer, EntryIdStability, EntryKind, EntryRow,
    FileEntry, FilterIntent, PageRequest, PageResponse, RootId, SnapshotId, SortDirection,
    SortField, SortIntent,
};
use winds_core::diagnostics::{DiagnosedError, MessageKey, UserFacingError};
use winds_core::listing::{DEFAULT_SORT, ListingEngine, ListingError};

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

fn data_rows(page: &PageResponse) -> Vec<FileEntry> {
    page.rows()
        .iter()
        .map(|row| match row {
            EntryRow::Data(entry) => entry.clone(),
            EntryRow::GroupHeader(_) => panic!("first release emits data rows only"),
        })
        .collect()
}

fn names(page: &PageResponse) -> Vec<String> {
    data_rows(page)
        .into_iter()
        .map(|entry| entry.name.as_str().to_owned())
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
fn real_directory_pages_cover_sorted_snapshot_without_whole_directory_returns() {
    let dir = tempdir().expect("temporary directory");
    fs::create_dir(dir.path().join("资料")).expect("create Chinese directory");
    fs::create_dir(dir.path().join("archive")).expect("create directory");
    for name in ["file10.txt", "file2.txt", "A.txt", "b.txt", "中文 报告.txt"] {
        fs::write(dir.path().join(name), "x").expect("create file");
    }

    let (engine, root) = engine_with_root(dir.path());
    let target = engine.directory_target(&root, "").expect("root target");

    let first = engine
        .list_page(&request(&target, 0, 3, None, None))
        .expect("first page");
    assert_eq!(first.cursor().total, 7);
    assert_eq!(first.cursor().start, 0);
    assert_eq!(first.cursor().end, 3);
    assert!(first.cursor().snapshot_valid);
    let snapshot = first.cursor().snapshot;

    let second = engine
        .list_page(&request(&target, 3, 3, Some(snapshot), None))
        .expect("second page");
    let third = engine
        .list_page(&request(&target, 6, 3, Some(snapshot), None))
        .expect("last page");

    let mut collected = names(&first);
    collected.extend(names(&second));
    collected.extend(names(&third));
    assert_eq!(
        collected,
        [
            "archive",
            "资料",
            "A.txt",
            "b.txt",
            "file2.txt",
            "file10.txt",
            "中文 报告.txt",
        ]
    );
    assert_eq!(second.cursor().snapshot, snapshot);
    assert_eq!(third.cursor().end, 7);

    let mut ids = data_rows(&first);
    ids.extend(data_rows(&second));
    ids.extend(data_rows(&third));
    let unique: std::collections::HashSet<_> = ids.iter().map(|entry| entry.id.clone()).collect();
    assert_eq!(unique.len(), 7);

    let empty_end = engine
        .list_page(&request(&target, 7, 3, Some(snapshot), None))
        .expect("start at total yields empty page");
    assert!(empty_end.rows().is_empty());
    assert!(empty_end.cursor().snapshot_valid);
    assert_eq!(empty_end.cursor().start, 7);
    assert_eq!(empty_end.cursor().end, 7);

    let out_of_range = engine
        .list_page(&request(&target, 8, 3, Some(snapshot), None))
        .expect_err("start beyond total is rejected");
    assert!(matches!(out_of_range, ListingError::PageOutOfRange { .. }));

    let oversize = engine
        .list_page(&request(
            &target,
            0,
            winds_core::MAX_PAGE_SIZE + 1,
            None,
            None,
        ))
        .expect_err("oversized page is rejected");
    assert!(matches!(oversize, ListingError::PageTooLarge { .. }));
}

#[cfg(windows)]
#[test]
fn real_ntfs_directory_declares_stable_ids_and_complete_metadata() {
    let dir = tempdir().expect("temporary directory");
    let subdir = dir.path().join("子目录");
    fs::create_dir(&subdir).expect("create directory");
    fs::write(dir.path().join("报告.txt"), "内容").expect("write file");

    let (engine, root) = engine_with_root(dir.path());
    let target = engine.directory_target(&root, "").expect("root target");
    let page = engine
        .list_page(&request(&target, 0, 10, None, None))
        .expect("directory page");

    assert_eq!(page.id_stability(), EntryIdStability::Stable);
    let rows = data_rows(&page);
    let directory = rows
        .iter()
        .find(|row| row.name.as_str() == "子目录")
        .expect("directory row");
    assert_eq!(directory.kind, EntryKind::Directory);
    assert_eq!(directory.size, None);
    let file = rows
        .iter()
        .find(|row| row.name.as_str() == "报告.txt")
        .expect("file row");
    assert_eq!(file.kind, EntryKind::File);
    assert_eq!(file.size, Some("内容".len() as u64));
    assert!(file.modified.is_some());
}

#[test]
fn sort_intents_apply_documented_criteria_with_directories_first() {
    let dir = tempdir().expect("temporary directory");
    fs::create_dir(dir.path().join("folder")).expect("create directory");
    fs::write(dir.path().join("alpha.txt"), "12345").expect("write alpha");
    std::thread::sleep(Duration::from_millis(20));
    fs::write(dir.path().join("beta.log"), "123456789012").expect("write beta");
    std::thread::sleep(Duration::from_millis(20));
    fs::write(dir.path().join("gamma.txt"), "1").expect("write gamma");
    std::thread::sleep(Duration::from_millis(20));
    fs::write(dir.path().join("noext"), "1234567").expect("write noext");

    let (engine, root) = engine_with_root(dir.path());
    let target = engine.directory_target(&root, "").expect("root target");

    let sort = |field, direction| Some(SortIntent { field, direction });
    let names_for = |sort_intent| {
        names(
            &engine
                .list_page(&request(&target, 0, 10, None, sort_intent))
                .expect("sorted page"),
        )
    };

    assert_eq!(
        names_for(None),
        ["folder", "alpha.txt", "beta.log", "gamma.txt", "noext"],
        "default name ascending keeps directories first"
    );
    assert_eq!(
        names_for(sort(SortField::Name, SortDirection::Descending)),
        ["folder", "noext", "gamma.txt", "beta.log", "alpha.txt"],
        "descending reverses files while directories stay first"
    );
    assert_eq!(
        names_for(sort(SortField::Kind, SortDirection::Ascending)),
        ["folder", "noext", "beta.log", "alpha.txt", "gamma.txt"],
        "kind sort groups files by lower-case extension with empty extension first"
    );
    assert_eq!(
        names_for(sort(SortField::Kind, SortDirection::Descending)),
        ["folder", "alpha.txt", "gamma.txt", "beta.log", "noext"],
        "kind descending reverses extension groups, keeping natural-name ties ascending"
    );
    assert_eq!(
        names_for(sort(SortField::Size, SortDirection::Ascending)),
        ["folder", "gamma.txt", "alpha.txt", "noext", "beta.log"],
        "size ascending compares file sizes"
    );
    assert_eq!(
        names_for(sort(SortField::Size, SortDirection::Descending)),
        ["folder", "beta.log", "noext", "alpha.txt", "gamma.txt"],
        "size descending keeps directories first and missing sizes last"
    );
    assert_eq!(
        names_for(sort(SortField::Modified, SortDirection::Ascending)),
        ["folder", "alpha.txt", "beta.log", "gamma.txt", "noext"],
        "modified ascending follows creation order"
    );
    assert_eq!(
        names_for(sort(SortField::Modified, SortDirection::Descending)),
        ["folder", "noext", "gamma.txt", "beta.log", "alpha.txt"],
        "modified descending keeps directories first"
    );
}

#[test]
fn snapshot_reuse_resort_and_invalidation_follow_lifecycle() {
    let dir = tempdir().expect("temporary directory");
    fs::write(dir.path().join("b.txt"), "bb").expect("write b");
    fs::write(dir.path().join("a.txt"), "a").expect("write a");

    let (engine, root) = engine_with_root(dir.path());
    let target = engine.directory_target(&root, "").expect("root target");
    let first = engine
        .list_page(&request(&target, 0, 10, None, None))
        .expect("initial snapshot");
    let snapshot = first.cursor().snapshot;
    assert_eq!(names(&first), ["a.txt", "b.txt"]);
    assert_eq!(DEFAULT_SORT.field, SortField::Name);

    fs::write(dir.path().join("c.txt"), "ccc").expect("add file after snapshot");
    let reused = engine
        .list_page(&request(&target, 0, 10, Some(snapshot), None))
        .expect("reuse snapshot without rescanning");
    assert_eq!(reused.cursor().snapshot, snapshot);
    assert_eq!(reused.cursor().total, 2);
    assert_eq!(names(&reused), ["a.txt", "b.txt"]);

    let sorted_by_size = SortIntent {
        field: SortField::Size,
        direction: SortDirection::Descending,
    };
    let resorted = engine
        .list_page(&request(
            &target,
            0,
            10,
            Some(snapshot),
            Some(sorted_by_size),
        ))
        .expect("sort change recomputes from snapshot");
    assert_ne!(resorted.cursor().snapshot, snapshot);
    assert!(resorted.cursor().snapshot_valid);
    assert_eq!(resorted.cursor().total, 2);
    assert_eq!(names(&resorted), ["b.txt", "a.txt"]);
    let new_snapshot = resorted.cursor().snapshot;

    let stale = engine
        .list_page(&request(&target, 0, 10, Some(snapshot), None))
        .expect("stale snapshot is reported, not treated as an error");
    assert!(stale.rows().is_empty());
    assert!(!stale.cursor().snapshot_valid);
    assert_eq!(stale.cursor().snapshot, snapshot);
    assert_eq!(stale.cursor().total, 0);

    let fresh = engine
        .list_page(&request(&target, 0, 10, None, None))
        .expect("new snapshot rescans directory");
    assert_ne!(fresh.cursor().snapshot, new_snapshot);
    assert_eq!(fresh.cursor().total, 3);
    assert_eq!(names(&fresh), ["a.txt", "b.txt", "c.txt"]);

    let other_snapshot = engine
        .list_page(&request(
            &target,
            0,
            10,
            Some(fresh.cursor().snapshot),
            None,
        ))
        .expect("new snapshot stays reusable");
    assert!(other_snapshot.cursor().snapshot_valid);
    let stale_after_new = engine
        .list_page(&request(&target, 0, 10, Some(new_snapshot), None))
        .expect("replaced snapshot is invalid");
    assert!(!stale_after_new.cursor().snapshot_valid);
}

#[test]
fn nested_directory_targets_resolve_from_enumerated_ids() {
    let dir = tempdir().expect("temporary directory");
    let child = dir.path().join("子目录");
    fs::create_dir(&child).expect("create child directory");
    fs::write(child.join("说明.txt"), "正文").expect("write child file");

    let (engine, root) = engine_with_root(dir.path());
    let root_target = engine.directory_target(&root, "").expect("root target");
    let page = engine
        .list_page(&request(&root_target, 0, 10, None, None))
        .expect("root page");
    let child_entry = data_rows(&page)
        .into_iter()
        .find(|entry| entry.name.as_str() == "子目录")
        .expect("child directory row");

    let child_target = DirTarget::new(child_entry.id.clone());
    let child_page = engine
        .list_page(&request(&child_target, 0, 10, None, None))
        .expect("child page resolves through enumerated id");
    assert_eq!(names(&child_page), ["说明.txt"]);

    fs::write(dir.path().join("新文件.txt"), "x").expect("add root file");
    engine.refresh(&root_target).expect("refresh root snapshot");
    let after_refresh = engine
        .list_page(&request(&child_target, 0, 10, None, None))
        .expect("child target still resolves after parent refresh");
    assert_eq!(names(&after_refresh), ["说明.txt"]);
}

#[test]
fn describe_location_resolves_snapshot_issued_directory_ids() {
    let dir = tempdir().expect("temporary directory");
    let child = dir.path().join("子目录");
    fs::create_dir(&child).expect("create child directory");
    fs::write(child.join("说明.txt"), "正文").expect("write child file");

    let (engine, root) = engine_with_root(dir.path());
    let root_target = engine.directory_target(&root, "").expect("root target");
    let page = engine
        .list_page(&request(&root_target, 0, 10, None, None))
        .expect("root page");
    let child_entry = data_rows(&page)
        .into_iter()
        .find(|entry| entry.name.as_str() == "子目录")
        .expect("child directory row");
    let child_target = DirTarget::new(child_entry.id);

    let location = engine
        .describe_location(&child_target)
        .expect("snapshot-issued directory id is described");
    assert_eq!(location.display(), child.to_string_lossy());
    let labels: Vec<&str> = location
        .segments()
        .iter()
        .map(|segment| segment.label())
        .collect();
    assert_eq!(
        labels,
        vec![
            dir.path()
                .file_name()
                .expect("root directory name")
                .to_str()
                .expect("utf-8"),
            "子目录"
        ]
    );
    assert_eq!(
        engine
            .describe_location(location.target())
            .expect("described target round trips"),
        location
    );
}

#[cfg(windows)]
#[test]
fn directory_enumeration_skips_entries_whose_name_is_not_unicode() {
    use std::ffi::OsString;
    use std::os::windows::ffi::OsStringExt;

    let dir = tempdir().expect("temporary directory");
    fs::write(dir.path().join("正常.txt"), "ok").expect("write valid file");
    let invalid_name = OsString::from_wide(&[0x0062, 0xD800, 0x002E, 0x0074, 0x0078, 0x0074]);
    fs::write(dir.path().join(&invalid_name), "bad").expect("write non-unicode file");

    let (engine, root) = engine_with_root(dir.path());
    let target = engine.directory_target(&root, "").expect("root target");
    let page = engine
        .list_page(&request(&target, 0, 10, None, None))
        .expect("page still enumerates");
    assert_eq!(names(&page), ["正常.txt"]);
    assert_eq!(page.cursor().total, 1);
}

#[cfg(windows)]
#[test]
fn scenario_case_refresh_updates_snapshot_preserving_entry_ids() {
    let dir = tempdir().expect("temporary directory");
    fs::write(dir.path().join("保留.txt"), "keep").expect("write kept file");
    fs::write(dir.path().join("更新.txt"), "old").expect("write updated file");
    fs::write(dir.path().join("移除.txt"), "remove").expect("write removed file");

    let (engine, root) = engine_with_root(dir.path());
    let target = engine.directory_target(&root, "").expect("root target");
    let before = engine
        .list_page(&request(&target, 0, 10, None, None))
        .expect("initial page");
    assert_eq!(before.id_stability(), EntryIdStability::Stable);
    let before_snapshot = before.cursor().snapshot;
    let before_entries: HashMap<String, FileEntry> = data_rows(&before)
        .into_iter()
        .map(|entry| (entry.name.as_str().to_owned(), entry))
        .collect();

    fs::write(dir.path().join("更新.txt"), "updated content").expect("update file");
    fs::remove_file(dir.path().join("移除.txt")).expect("remove file");
    fs::write(dir.path().join("新增.txt"), "new").expect("add file");

    let report = engine.refresh(&target).expect("refresh succeeds");
    assert_ne!(report.snapshot, before_snapshot);
    assert_eq!(report.total, 3);
    assert_eq!(report.added, 1);
    assert_eq!(report.removed, 1);
    assert_eq!(report.updated, 1);
    assert_eq!(report.id_stability, EntryIdStability::Stable);

    let stale = engine
        .list_page(&request(&target, 0, 10, Some(before_snapshot), None))
        .expect("old snapshot reports invalidation");
    assert!(!stale.cursor().snapshot_valid);
    assert!(stale.rows().is_empty());

    let after = engine
        .list_page(&request(&target, 0, 10, Some(report.snapshot), None))
        .expect("replacement snapshot is reused");
    assert!(after.cursor().snapshot_valid);
    assert_eq!(names(&after), ["保留.txt", "新增.txt", "更新.txt"]);

    let after_entries: HashMap<String, FileEntry> = data_rows(&after)
        .into_iter()
        .map(|entry| (entry.name.as_str().to_owned(), entry))
        .collect();
    assert_eq!(
        after_entries["保留.txt"].id, before_entries["保留.txt"].id,
        "unchanged entry keeps its identifier across refresh"
    );
    assert_eq!(
        after_entries["更新.txt"].id, before_entries["更新.txt"].id,
        "modified entry keeps its identifier across refresh"
    );
    assert_eq!(
        after_entries["更新.txt"].size,
        Some("updated content".len() as u64)
    );
    assert!(!after_entries.contains_key("移除.txt"));
    assert_ne!(after_entries["新增.txt"].id, before_entries["保留.txt"].id);

    let second = engine.refresh(&target).expect("second refresh succeeds");
    assert_eq!(second.added, 0);
    assert_eq!(second.removed, 0);
    assert_eq!(second.updated, 0);
    assert_eq!(second.total, 3);
    assert_eq!(second.id_stability, EntryIdStability::Stable);
    let after_second = engine
        .list_page(&request(&target, 0, 10, Some(second.snapshot), None))
        .expect("second replacement snapshot is reusable");
    let kept_again = data_rows(&after_second)
        .into_iter()
        .find(|entry| entry.name.as_str() == "保留.txt")
        .expect("kept file still present");
    assert_eq!(kept_again.id, before_entries["保留.txt"].id);
}

#[test]
fn unresolved_or_missing_targets_use_redacted_listing_errors() {
    let dir = tempdir().expect("temporary directory");
    let (engine, root) = engine_with_root(dir.path());
    let missing = engine
        .directory_target(&root, "不存在目录")
        .expect("path-derived target");
    let error = engine
        .list_page(&request(&missing, 0, 10, None, None))
        .expect_err("missing directory fails enumeration");
    assert!(matches!(error, ListingError::EnumerationFailed { .. }));
    assert_eq!(error.message_key(), MessageKey::LISTING_ENUMERATION_FAILED);
    assert!(!format!("{error}").contains("不存在目录"));
    assert!(!format!("{:?}", error.user_summary()).contains("不存在目录"));
    let diagnostic_path = error
        .diagnostic_context()
        .path
        .clone()
        .expect("diagnostic path");
    assert!(
        diagnostic_path.to_string_lossy().contains("不存在目录"),
        "internal diagnosis keeps the attempted path"
    );

    let unknown_id = EntryIdIssuer::new().issue_degraded(&RootId("root-999".to_owned()), 1, 0);
    let unknown_target = DirTarget::new(unknown_id);
    let unresolved = engine
        .list_page(&request(&unknown_target, 0, 10, None, None))
        .expect_err("unknown target id fails cleanly");
    assert!(matches!(unresolved, ListingError::EnumerationFailed { .. }));
    assert_eq!(
        unresolved.message_key(),
        MessageKey::LISTING_ENUMERATION_FAILED
    );
}

#[cfg(windows)]
fn unc_alias(path: &Path) -> Option<PathBuf> {
    let text = path.to_string_lossy();
    let text = text.strip_prefix(r"\\?\").unwrap_or(&text);
    let mut chars = text.chars();
    let drive = chars.next()?;
    if !drive.is_ascii_alphabetic() || !text[1..].starts_with(":\\") {
        return None;
    }
    let rest = &text[3..];
    Some(PathBuf::from(format!(
        r"\\localhost\{}$\{rest}",
        drive.to_ascii_uppercase()
    )))
}

#[cfg(windows)]
#[test]
fn unc_paths_enumerate_with_degraded_ids_and_reissue_on_refresh() {
    let dir = tempdir().expect("temporary directory");
    let chinese_dir = dir.path().join("共享资料");
    fs::create_dir(&chinese_dir).expect("create Chinese directory");
    fs::write(chinese_dir.join("中文.txt"), "内容").expect("write Chinese file");
    let Some(unc) = unc_alias(&chinese_dir) else {
        return;
    };
    if fs::read_dir(&unc).is_err() {
        eprintln!("administrative drive share unavailable; skipping real UNC enumeration");
        return;
    }

    let (engine, root) = engine_with_root(&unc);
    let target = engine.directory_target(&root, "").expect("UNC root target");
    let page = engine
        .list_page(&request(&target, 0, 10, None, None))
        .expect("UNC page");
    assert_eq!(page.id_stability(), EntryIdStability::ReissuedOnRefresh);
    let first = data_rows(&page).remove(0);
    assert_eq!(first.name.as_str(), "中文.txt");

    let report = engine.refresh(&target).expect("UNC refresh");
    assert_eq!(report.id_stability, EntryIdStability::ReissuedOnRefresh);
    assert_eq!(report.total, 1);
    assert_eq!(report.added, 1);
    assert_eq!(report.removed, 1);
    assert_eq!(report.updated, 0);

    let after = engine
        .list_page(&request(&target, 0, 10, Some(report.snapshot), None))
        .expect("UNC replacement snapshot");
    let second = data_rows(&after).remove(0);
    assert_eq!(second.name.as_str(), "中文.txt");
    assert_ne!(second.id, first.id, "degraded ids are reissued on refresh");
}

#[test]
fn emoji_and_chinese_entry_names_round_trip_through_enumeration() {
    let dir = tempdir().expect("temporary directory");
    fs::create_dir(dir.path().join("资料📝夹")).expect("create emoji directory");
    fs::write(dir.path().join("笔记📝.txt"), "内容").expect("write emoji file");

    let (engine, root) = engine_with_root(dir.path());
    let target = engine.directory_target(&root, "").expect("root target");
    let page = engine
        .list_page(&request(&target, 0, 10, None, None))
        .expect("emoji page");
    let found = names(&page);
    assert!(found.contains(&"资料📝夹".to_owned()), "names: {found:?}");
    assert!(found.contains(&"笔记📝.txt".to_owned()), "names: {found:?}");
}

#[cfg(windows)]
#[test]
fn directories_deeper_than_max_path_enumerate_through_the_engine() {
    let dir = tempdir().expect("temporary directory");
    let mut relative = PathBuf::new();
    for index in 0..30 {
        relative.push(format!("深嵌套层{index:02}目录"));
    }
    let deep = dir.path().join(&relative);
    assert!(
        deep.to_string_lossy().chars().count() > 260,
        "fixture exceeds the classic MAX_PATH budget",
    );

    // The fixture is created through the extended-length form because plain
    // paths beyond 260 characters fail without the OS long-path policy.
    let mut verbatim = format!(r"\\?\{}", dir.path().display());
    for segment in relative.components() {
        verbatim.push('\\');
        verbatim.push_str(&segment.as_os_str().to_string_lossy());
        fs::create_dir(&verbatim).expect("deep component is created");
    }
    verbatim.push_str(r"\结果.txt");
    fs::write(&verbatim, "内容").expect("deep leaf file is written");

    let (engine, root) = engine_with_root(dir.path());
    let target = engine
        .directory_target(&root, &relative)
        .expect("deep target");
    let page = engine
        .list_page(&request(&target, 0, 10, None, None))
        .expect("deep page enumerates despite the classic MAX_PATH budget");
    assert_eq!(page.cursor().total, 1);
    assert_eq!(names(&page), vec!["结果.txt".to_owned()]);
}
