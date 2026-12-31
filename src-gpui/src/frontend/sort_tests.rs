//! Headless interaction tests for column-header sort intents and snapshot sync.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use gpui_kit::base::Root;
use gpui_kit::test::TestWindowExt;
use gpui_kit::{AppContext, Context, TestAppContext, Window, px, size};
use winds_app::cancellation::CancelToken;
use winds_app::ports::directory::{DirectoryError, DirectoryPort};
use winds_app::usecases::directory_navigation::DirectoryNavigation;
use winds_app::usecases::entry_ops::EntryOperations;
use winds_core::contract::{
    DirTarget, EntryAttributes, EntryIdIssuer, EntryIdStability, EntryKind, EntryName, EntryRow,
    FileEntry, PageCursor, PageRequest, PageResponse, PlaceholderState, RootId, SnapshotId,
    SortDirection, SortField, SortIntent,
};
use winds_core::diagnostics::DiagnosticContext;
use winds_core::listing::ListingEngine;
use winds_core::paths::{AddressLocation, PathsError};

use crate::directory_port::EngineDirectoryPort;
use crate::operations_port::EngineOperationsPort;

use super::i18n::{Catalogs, SOURCE_LOCALE};
use super::pages::ProductPage;
use super::theme::{Fonts, load_palette};

/// Wraps the real engine port to record every page request the view issues.
struct RecordingPort {
    inner: EngineDirectoryPort,
    requests: Rc<RefCell<Vec<PageRequest>>>,
}

impl DirectoryPort for RecordingPort {
    fn resolve_address(&self, input: &str) -> Result<AddressLocation, DirectoryError> {
        self.inner.resolve_address(input)
    }

    fn resolve_child_directory(
        &self,
        parent: &DirTarget,
        name: &str,
    ) -> Result<AddressLocation, DirectoryError> {
        self.inner.resolve_child_directory(parent, name)
    }

    async fn list_page(
        &self,
        request: PageRequest,
        cancel: CancelToken,
    ) -> Result<PageResponse, DirectoryError> {
        self.requests.borrow_mut().push(request.clone());
        self.inner.list_page(request, cancel).await
    }
}

fn synthetic_row(index: usize) -> EntryRow {
    let id = EntryIdIssuer::new().issue_degraded(&RootId("sort-fake".to_owned()), 0, index as u64);
    EntryRow::Data(FileEntry {
        id,
        name: EntryName::new(format!("file-{index:04}.txt")).expect("valid synthetic name"),
        kind: EntryKind::File,
        size: Some(index as u64),
        modified: None,
        attributes: EntryAttributes::default(),
        placeholder: PlaceholderState::Local,
    })
}

fn synthetic_location() -> AddressLocation {
    let mut engine = ListingEngine::new();
    let root = engine
        .register_root(r"C:\winds-sort-fixture")
        .expect("fixture root registers");
    let target = engine
        .directory_target(&root, "")
        .expect("fixture target is created");
    engine
        .describe_location(&target)
        .expect("fixture location is described")
}

/// Fake port mirroring the core snapshot lifecycle: a fresh request allocates
/// a new snapshot id, an explicit sort change re-sorts and allocates a new id
/// while invalidating the old cursor, and a cleared sort (`None` over a valid
/// cursor) keeps that snapshot's own sort, as core does.
struct SortFakePort {
    requests: Rc<RefCell<Vec<PageRequest>>>,
    next_snapshot: Cell<u64>,
    invalid_once: Rc<Cell<bool>>,
    state: RefCell<FakeSnapshot>,
}

#[derive(Default)]
struct FakeSnapshot {
    id: Option<u64>,
    sort: Option<SortIntent>,
    total: usize,
    valid: bool,
}

impl SortFakePort {
    fn new(requests: Rc<RefCell<Vec<PageRequest>>>, invalid_once: Rc<Cell<bool>>) -> Self {
        Self {
            requests,
            next_snapshot: Cell::new(0),
            invalid_once,
            state: RefCell::new(FakeSnapshot {
                total: 3,
                ..FakeSnapshot::default()
            }),
        }
    }

    fn allocate(&self) -> SnapshotId {
        let next = self.next_snapshot.get() + 1;
        self.next_snapshot.set(next);
        SnapshotId(next)
    }
}

impl DirectoryPort for SortFakePort {
    fn resolve_address(&self, _input: &str) -> Result<AddressLocation, DirectoryError> {
        Err(DirectoryError::Paths(PathsError::InvalidAddress {
            context: DiagnosticContext::new("sort-fake-port"),
        }))
    }

    fn resolve_child_directory(
        &self,
        _parent: &DirTarget,
        _name: &str,
    ) -> Result<AddressLocation, DirectoryError> {
        Err(DirectoryError::Paths(PathsError::InvalidAddress {
            context: DiagnosticContext::new("sort-fake-port"),
        }))
    }

    async fn list_page(
        &self,
        request: PageRequest,
        _cancel: CancelToken,
    ) -> Result<PageResponse, DirectoryError> {
        self.requests.borrow_mut().push(request.clone());
        if self.invalid_once.replace(false) {
            return PageResponse::new(
                Vec::new(),
                PageCursor::new(SnapshotId(999), 0, 0, 0, false),
                EntryIdStability::Stable,
            )
            .map_err(DirectoryError::Listing);
        }
        let mut snapshot = self.state.borrow_mut();
        match (request.snapshot, request.sort) {
            (Some(cursor), _) if Some(cursor.0) != snapshot.id || !snapshot.valid => {
                return PageResponse::new(
                    Vec::new(),
                    PageCursor::new(cursor, 0, 0, 0, false),
                    EntryIdStability::Stable,
                )
                .map_err(DirectoryError::Listing);
            }
            (Some(_), Some(sort)) => {
                if snapshot.sort != Some(sort) {
                    let new_id = self.allocate();
                    snapshot.id = Some(new_id.0);
                    snapshot.sort = Some(sort);
                }
            }
            (Some(_), None) => {}
            (None, some_sort) => {
                let new_id = self.allocate();
                snapshot.id = Some(new_id.0);
                snapshot.valid = true;
                snapshot.sort = some_sort;
            }
        };
        let snapshot_id = SnapshotId(snapshot.id.unwrap_or(1));
        let total = snapshot.total;
        let start = usize::try_from(request.start).unwrap_or(usize::MAX);
        let count = total.saturating_sub(start).min(request.page_size);
        let rows = (start..start + count).map(synthetic_row).collect();
        PageResponse::new(
            rows,
            PageCursor::new(
                snapshot_id,
                start as u64,
                (start + count) as u64,
                total as u64,
                true,
            ),
            EntryIdStability::Stable,
        )
        .map_err(DirectoryError::Listing)
    }
}

#[gpui_kit::test]
fn product_page_sort_column_clicks_cycle_three_states_on_real_entries(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let root = std::env::temp_dir().join(format!("winds-wnd95-sort-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(root.join("folder")).expect("create sub directory");
    std::fs::write(root.join("folder").join("inside.txt"), b"x").expect("write nested file");
    std::fs::write(root.join("a.txt"), b"1").expect("write a");
    std::fs::write(root.join("c.log"), b"1234567890").expect("write c");
    std::fs::write(root.join("b.txt"), b"12345678901234567890").expect("write b");
    // Pin file modification times so modified sort differs from name order.
    let base = SystemTime::UNIX_EPOCH + Duration::from_secs(1_700_000_000);
    for (name, offset_secs) in [("c.log", 10u64), ("b.txt", 20), ("a.txt", 30)] {
        let file = std::fs::OpenOptions::new()
            .write(true)
            .open(root.join(name))
            .expect("open temp file to set mtime");
        let times = std::fs::FileTimes::new().set_modified(base + Duration::from_secs(offset_secs));
        file.set_times(times).expect("set file mtime");
    }

    let mut engine = ListingEngine::new();
    let root_id = engine
        .register_root(&root)
        .expect("register the temp directory");
    let target = engine
        .directory_target(&root_id, "")
        .expect("target the temp directory root");
    let location = engine
        .describe_location(&target)
        .expect("describe the temp directory root");
    let sub_path = root.join("folder");
    let sub_text = sub_path.to_string_lossy().into_owned();
    let engine = Arc::new(engine);
    let port = EngineDirectoryPort::new(
        Arc::clone(&engine),
        root.clone(),
        cx.background_executor.clone(),
    );
    let navigation = Rc::new(DirectoryNavigation::new(port));
    navigation.navigate(target.clone());

    let operations_port = EngineOperationsPort::new(
        Arc::clone(&engine),
        cx.background_executor.clone(),
    );
    let palette = load_palette().expect("theme.json should be readable from the repo");
    let catalogs = Catalogs::load(SOURCE_LOCALE).expect("locale catalogs should load");
    let fonts = Fonts::resolve(&[], &palette);
    let mut page = None;
    let build = |window: &mut Window, cx: &mut Context<Root>| {
        let view = cx.new(|cx| {
            ProductPage::new(
                palette.clone(),
                fonts.clone(),
                &catalogs,
                Rc::clone(&navigation),
                Rc::new(EntryOperations::new(operations_port)),
                location.clone(),
                window,
                cx,
            )
        });
        page = Some(view.clone());
        Root::new(view, window, cx)
    };
    let window = cx.open_window(size(px(1440.0), px(900.0)), build);
    let view = page.expect("the window builder ran");

    cx.run_until_parked();
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        let page = view.read(cx);
        let state = page.probe_state();
        assert_eq!(state["sort"]["field"], serde_json::Value::Null);
        assert_eq!(state["sort"]["direction"], serde_json::Value::Null);
        assert_eq!(
            state["sort"]["columnStates"],
            serde_json::json!(["inactive", "inactive", "inactive", "inactive"])
        );
        assert_eq!(
            state["sort"]["aria"],
            serde_json::json!(["名称", "修改日期", "类型", "大小"])
        );
        assert_eq!(
            page.loaded_names_for_test(),
            ["folder", "a.txt", "b.txt", "c.log"],
            "default sort is name ascending with directories first"
        );
        for index in 0..4usize {
            assert!(window.try_find(("sort-indicator", index)).is_none());
        }
        assert!(state["listWindow"]["files"].is_array());
        assert_eq!(state["listWindow"]["files"][0], "a.txt");
    })
    .unwrap();

    let mut snapshots = Vec::new();
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        snapshots.push(view.read(cx).loaded_window_for_test().0);
        window.click(("list-column", 3usize), cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        let page = view.read(cx);
        let state = page.probe_state();
        assert_eq!(
            page.sort_intent_for_test(),
            Some(SortIntent {
                field: SortField::Size,
                direction: SortDirection::Ascending,
            })
        );
        assert_eq!(
            page.loaded_names_for_test(),
            ["folder", "a.txt", "c.log", "b.txt"]
        );
        assert_eq!(state["sort"]["field"], "size");
        assert_eq!(state["sort"]["direction"], "ascending");
        assert_eq!(state["sort"]["aria"][3], "大小，已按升序排列");
        assert_eq!(
            state["sort"]["columnStates"],
            serde_json::json!(["inactive", "inactive", "inactive", "ascending"])
        );
        assert_eq!(
            state["listWindow"]["files"],
            serde_json::json!(["a.txt", "c.log", "b.txt"])
        );
        assert!(window.find(("sort-indicator", 3usize)).visible());
        for index in 0..3usize {
            assert!(window.try_find(("sort-indicator", index)).is_none());
        }
        assert_eq!(
            window.find(("list-column", 3usize)).label(),
            Some("大小，已按升序排列")
        );
        snapshots.push(page.loaded_window_for_test().0);

        window.click(("list-column", 3usize), cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        let page = view.read(cx);
        let state = page.probe_state();
        assert_eq!(
            page.sort_intent_for_test(),
            Some(SortIntent {
                field: SortField::Size,
                direction: SortDirection::Descending,
            })
        );
        assert_eq!(
            page.loaded_names_for_test(),
            ["folder", "b.txt", "c.log", "a.txt"]
        );
        assert_eq!(state["sort"]["direction"], "descending");
        assert_eq!(state["sort"]["aria"][3], "大小，已按降序排列");
        assert_eq!(
            state["sort"]["columnStates"],
            serde_json::json!(["inactive", "inactive", "inactive", "descending"])
        );
        assert_eq!(
            state["listWindow"]["files"],
            serde_json::json!(["b.txt", "c.log", "a.txt"])
        );
        assert!(window.find(("sort-indicator", 3usize)).visible());
        snapshots.push(page.loaded_window_for_test().0);

        window.click(("list-column", 3usize), cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        let page = view.read(cx);
        let state = page.probe_state();
        assert_eq!(page.sort_intent_for_test(), None);
        assert_eq!(
            page.loaded_names_for_test(),
            ["folder", "a.txt", "b.txt", "c.log"]
        );
        assert_eq!(state["sort"]["field"], serde_json::Value::Null);
        assert_eq!(state["sort"]["direction"], serde_json::Value::Null);
        assert_eq!(
            state["sort"]["columnStates"],
            serde_json::json!(["inactive", "inactive", "inactive", "inactive"])
        );
        assert_eq!(state["sort"]["aria"][3], "大小");
        assert_eq!(
            state["listWindow"]["files"],
            serde_json::json!(["a.txt", "b.txt", "c.log"])
        );
        for index in 0..4usize {
            assert!(window.try_find(("sort-indicator", index)).is_none());
        }
        snapshots.push(page.loaded_window_for_test().0);

        window.click(("list-column", 1usize), cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        let page = view.read(cx);
        let state = page.probe_state();
        assert_eq!(
            page.sort_intent_for_test(),
            Some(SortIntent {
                field: SortField::Modified,
                direction: SortDirection::Ascending,
            })
        );
        assert_eq!(state["sort"]["field"], "modified");
        assert_eq!(
            state["sort"]["columnStates"],
            serde_json::json!(["inactive", "ascending", "inactive", "inactive"])
        );
        assert_eq!(
            page.loaded_names_for_test(),
            ["folder", "c.log", "b.txt", "a.txt"],
            "modified ascending orders files by their pinned mtimes"
        );
        assert_eq!(
            state["listWindow"]["files"],
            serde_json::json!(["c.log", "b.txt", "a.txt"])
        );
        assert_eq!(state["sort"]["aria"][1], "修改日期，已按升序排列");
        assert!(window.find(("sort-indicator", 1usize)).visible());
        assert!(window.try_find(("sort-indicator", 3usize)).is_none());

        window.click(("list-column", 1usize), cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        let page = view.read(cx);
        let state = page.probe_state();
        assert_eq!(
            page.sort_intent_for_test(),
            Some(SortIntent {
                field: SortField::Modified,
                direction: SortDirection::Descending,
            })
        );
        assert_eq!(
            page.loaded_names_for_test(),
            ["folder", "a.txt", "b.txt", "c.log"]
        );
        assert_eq!(state["sort"]["direction"], "descending");
        assert_eq!(state["sort"]["aria"][1], "修改日期，已按降序排列");
        assert_eq!(
            state["sort"]["columnStates"],
            serde_json::json!(["inactive", "descending", "inactive", "inactive"])
        );
        assert_eq!(
            state["listWindow"]["files"],
            serde_json::json!(["a.txt", "b.txt", "c.log"])
        );
        assert!(window.find(("sort-indicator", 1usize)).visible());

        window.click(("list-column", 2usize), cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        let page = view.read(cx);
        let state = page.probe_state();
        assert_eq!(
            page.sort_intent_for_test(),
            Some(SortIntent {
                field: SortField::Kind,
                direction: SortDirection::Ascending,
            })
        );
        assert_eq!(state["sort"]["field"], "kind");
        assert_eq!(
            page.loaded_names_for_test(),
            ["folder", "c.log", "a.txt", "b.txt"],
            "kind ascending orders .log before .txt, keeping directories first"
        );
        assert_eq!(state["sort"]["aria"][2], "类型，已按升序排列");
        assert_eq!(
            state["sort"]["columnStates"],
            serde_json::json!(["inactive", "inactive", "ascending", "inactive"])
        );
        assert_eq!(
            state["listWindow"]["files"],
            serde_json::json!(["c.log", "a.txt", "b.txt"])
        );
        assert!(window.find(("sort-indicator", 2usize)).visible());
        assert!(window.try_find(("sort-indicator", 1usize)).is_none());

        window.click(("list-column", 2usize), cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        let page = view.read(cx);
        let state = page.probe_state();
        assert_eq!(
            page.sort_intent_for_test(),
            Some(SortIntent {
                field: SortField::Kind,
                direction: SortDirection::Descending,
            })
        );
        assert_eq!(
            page.loaded_names_for_test(),
            ["folder", "a.txt", "b.txt", "c.log"],
            "kind descending orders .txt before .log, keeping directories first"
        );
        assert_eq!(state["sort"]["direction"], "descending");
        assert_eq!(state["sort"]["aria"][2], "类型，已按降序排列");
        assert_eq!(
            state["listWindow"]["files"],
            serde_json::json!(["a.txt", "b.txt", "c.log"])
        );
        assert!(window.find(("sort-indicator", 2usize)).visible());

        window.click(("list-column", 2usize), cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        let page = view.read(cx);
        assert_eq!(page.sort_intent_for_test(), None);

        window.click(("list-column", 0usize), cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        let page = view.read(cx);
        let state = page.probe_state();
        assert_eq!(
            page.sort_intent_for_test(),
            Some(SortIntent {
                field: SortField::Name,
                direction: SortDirection::Ascending,
            })
        );
        assert_eq!(
            state["sort"]["columnStates"],
            serde_json::json!(["ascending", "inactive", "inactive", "inactive"])
        );
        assert_eq!(state["sort"]["aria"][0], "名称，已按升序排列");
        assert!(window.find(("sort-indicator", 0usize)).visible());
        snapshots.push(page.loaded_window_for_test().0);

        window.press("ctrl-l", cx);
        window.render_frame(cx);
        window.input(&sub_text, cx);
        window.render_frame(cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        window.press("enter", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        let page = view.read(cx);
        let state = page.probe_state();
        assert_eq!(
            page.sort_intent_for_test(),
            Some(SortIntent {
                field: SortField::Name,
                direction: SortDirection::Ascending,
            }),
            "sort intent survives directory navigation"
        );
        assert_eq!(page.loaded_names_for_test(), ["inside.txt"]);
        assert_eq!(
            state["sort"]["columnStates"],
            serde_json::json!(["ascending", "inactive", "inactive", "inactive"])
        );
        assert!(window.find(("sort-indicator", 0usize)).visible());
    })
    .unwrap();

    assert_eq!(snapshots.len(), 5);
    assert!(snapshots.iter().all(|snapshot| snapshot.is_some()));
    assert_ne!(
        snapshots[0], snapshots[1],
        "an explicit sort change creates a new snapshot id in core"
    );
    assert_ne!(snapshots[1], snapshots[2]);
    assert_ne!(
        snapshots[2], snapshots[3],
        "clearing explicit sort builds a fresh default snapshot"
    );

    let _ = std::fs::remove_dir_all(&root);
}

#[gpui_kit::test]
fn product_page_sort_requests_reuse_snapshots_and_retry_invalid_cursors(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let palette = load_palette().expect("theme.json should be readable from the repo");
    let catalogs = Catalogs::load(SOURCE_LOCALE).expect("locale catalogs should load");
    let fonts = Fonts::resolve(&[], &palette);
    let requests = Rc::new(RefCell::new(Vec::new()));
    let invalid_once = Rc::new(Cell::new(false));
    let location = synthetic_location();
    let navigation = Rc::new(DirectoryNavigation::new(SortFakePort::new(
        Rc::clone(&requests),
        Rc::clone(&invalid_once),
    )));
    navigation.navigate(location.target().clone());
    // The synthetic navigation never triggers mutations; the ops port is a
    // throwaway instance satisfying the page's concrete field.
    let ops = Rc::new(EntryOperations::new(EngineOperationsPort::new(
        Arc::new(ListingEngine::new()),
        cx.background_executor.clone(),
    )));

    let mut page = None;
    let build = |window: &mut Window, cx: &mut Context<Root>| {
        let view = cx.new(|cx| {
            ProductPage::new(
                palette.clone(),
                fonts.clone(),
                &catalogs,
                Rc::clone(&navigation),
                Rc::clone(&ops),
                location.clone(),
                window,
                cx,
            )
        });
        page = Some(view.clone());
        Root::new(view, window, cx)
    };
    let window = cx.open_window(size(px(1440.0), px(900.0)), build);
    let view = page.expect("the window builder ran");

    cx.run_until_parked();
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(requests.borrow().len(), 1);
        let first = &requests.borrow()[0];
        assert_eq!((first.start, first.snapshot, first.sort), (0, None, None));
        assert_eq!(view.read(cx).loaded_window_for_test().0, Some(1));

        window.click(("list-column", 3usize), cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(requests.borrow().len(), 2);
        let second = &requests.borrow()[1];
        assert_eq!(
            second.snapshot,
            Some(SnapshotId(1)),
            "an explicit sort change reuses the valid snapshot cursor"
        );
        assert_eq!(
            second.sort,
            Some(SortIntent {
                field: SortField::Size,
                direction: SortDirection::Ascending,
            })
        );
        assert_eq!(second.start, 0);
        assert_eq!(
            view.read(cx).loaded_window_for_test().0,
            Some(2),
            "the resort allocates a new snapshot id in core"
        );

        window.click(("list-column", 3usize), cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(requests.borrow().len(), 3);
        let third = &requests.borrow()[2];
        assert_eq!(
            third.snapshot,
            Some(SnapshotId(2)),
            "consecutive sorts reuse the latest valid snapshot cursor"
        );
        assert_eq!(
            third.sort,
            Some(SortIntent {
                field: SortField::Size,
                direction: SortDirection::Descending,
            })
        );
        assert_eq!(view.read(cx).loaded_window_for_test().0, Some(3));

        window.click(("list-column", 3usize), cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(requests.borrow().len(), 4);
        let cleared = &requests.borrow()[3];
        assert_eq!(
            (cleared.start, cleared.snapshot, cleared.sort),
            (0, None, None),
            "clearing explicit sort must drop the cursor so core builds a DEFAULT_SORT snapshot"
        );
        assert_eq!(view.read(cx).loaded_window_for_test().0, Some(4));

        invalid_once.set(true);
        window.click(("list-column", 0usize), cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        let recorded = requests.borrow();
        assert_eq!(recorded.len(), 6);
        let sorted = &recorded[4];
        assert_eq!(sorted.snapshot, Some(SnapshotId(4)));
        assert_eq!(
            sorted.sort,
            Some(SortIntent {
                field: SortField::Name,
                direction: SortDirection::Ascending,
            })
        );
        let retry = &recorded[5];
        assert_eq!(
            (retry.start, retry.snapshot, retry.sort),
            (
                0,
                None,
                Some(SortIntent {
                    field: SortField::Name,
                    direction: SortDirection::Ascending,
                })
            ),
            "an invalidated cursor retries fresh with the current sort intent"
        );
        assert_eq!(view.read(cx).sort_intent_for_test(), sorted.sort);
        assert_eq!(view.read(cx).loaded_window_for_test().0, Some(5));
    })
    .unwrap();
}

struct PendingSlot {
    request: PageRequest,
    reply: Option<PageResponse>,
    waker: Option<std::task::Waker>,
}

#[derive(Clone, Default)]
struct DeferredPort {
    slots: Rc<RefCell<Vec<Rc<RefCell<PendingSlot>>>>>,
}

impl DirectoryPort for DeferredPort {
    fn resolve_address(&self, _input: &str) -> Result<AddressLocation, DirectoryError> {
        Err(DirectoryError::Paths(PathsError::InvalidAddress {
            context: DiagnosticContext::new("deferred-port"),
        }))
    }

    fn resolve_child_directory(
        &self,
        _parent: &DirTarget,
        _name: &str,
    ) -> Result<AddressLocation, DirectoryError> {
        Err(DirectoryError::Paths(PathsError::InvalidAddress {
            context: DiagnosticContext::new("deferred-port"),
        }))
    }

    async fn list_page(
        &self,
        request: PageRequest,
        _cancel: CancelToken,
    ) -> Result<PageResponse, DirectoryError> {
        let slot = Rc::new(RefCell::new(PendingSlot {
            request,
            reply: None,
            waker: None,
        }));
        self.slots.borrow_mut().push(Rc::clone(&slot));
        std::future::poll_fn(move |cx| {
            let mut entry = slot.borrow_mut();
            if let Some(reply) = entry.reply.take() {
                return std::task::Poll::Ready(Ok(reply));
            }
            entry.waker = Some(cx.waker().clone());
            std::task::Poll::Pending
        })
        .await
    }
}

fn respond(slot: &Rc<RefCell<PendingSlot>>, snapshot: u64, name: &str) {
    let entry = FileEntry {
        id: EntryIdIssuer::new().issue_degraded(&RootId("deferred".to_owned()), 0, snapshot),
        name: EntryName::new(name).expect("valid test entry name"),
        kind: EntryKind::File,
        size: Some(1),
        modified: None,
        attributes: EntryAttributes::default(),
        placeholder: PlaceholderState::Local,
    };
    let cursor = PageCursor::new(SnapshotId(snapshot), 0, 1, 1, true);
    let page = PageResponse::new(
        vec![EntryRow::Data(entry)],
        cursor,
        EntryIdStability::Stable,
    )
    .expect("one row page");
    let waker = {
        let mut inner = slot.borrow_mut();
        inner.reply = Some(page);
        inner.waker.take()
    };
    if let Some(waker) = waker {
        waker.wake();
    }
}

#[gpui_kit::test]
fn rapid_sort_clicks_discard_superseded_page_requests(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let palette = load_palette().expect("theme.json should be readable from the repo");
    let catalogs = Catalogs::load(SOURCE_LOCALE).expect("locale catalogs should load");
    let fonts = Fonts::resolve(&[], &palette);
    let port = DeferredPort::default();
    let slots = Rc::clone(&port.slots);
    let location = synthetic_location();
    let navigation = Rc::new(DirectoryNavigation::new(port));
    navigation.navigate(location.target().clone());
    // The synthetic navigation never triggers mutations; the ops port is a
    // throwaway instance satisfying the page's concrete field.
    let ops = Rc::new(EntryOperations::new(EngineOperationsPort::new(
        Arc::new(ListingEngine::new()),
        cx.background_executor.clone(),
    )));

    let mut page = None;
    let build = |window: &mut Window, cx: &mut Context<Root>| {
        let view = cx.new(|cx| {
            ProductPage::new(
                palette.clone(),
                fonts.clone(),
                &catalogs,
                Rc::clone(&navigation),
                Rc::clone(&ops),
                location.clone(),
                window,
                cx,
            )
        });
        page = Some(view.clone());
        Root::new(view, window, cx)
    };
    let window = cx.open_window(size(px(1440.0), px(900.0)), build);
    let view = page.expect("the window builder ran");

    cx.run_until_parked();
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(slots.borrow().len(), 1, "initial load request is in flight");
        assert!(
            !view.read(cx).page_request_idle(),
            "a pending request is not idle"
        );
        // Two rapid clicks before the initial page resolves: size ascending,
        // then size descending. Neither request reuses a snapshot yet.
        window.click(("list-column", 3usize), cx);
        window.click(("list-column", 3usize), cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(slots.borrow().len(), 3);
        assert_eq!(
            slots.borrow()[1].borrow().request.sort,
            Some(SortIntent {
                field: SortField::Size,
                direction: SortDirection::Ascending,
            })
        );
        assert_eq!(
            slots.borrow()[2].borrow().request.sort,
            Some(SortIntent {
                field: SortField::Size,
                direction: SortDirection::Descending,
            })
        );

        // Deliver the newest request first, then deliver superseded ones late.
        let latest = slots.borrow()[2].clone();
        respond(&latest, 10, "latest-descending.txt");
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        let stale_initial = slots.borrow()[0].clone();
        let stale_ascending = slots.borrow()[1].clone();
        respond(&stale_initial, 7, "stale-initial.txt");
        respond(&stale_ascending, 8, "stale-ascending.txt");
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        let page = view.read(cx);
        assert_eq!(
            page.loaded_names_for_test(),
            ["latest-descending.txt"],
            "late responses from superseded sort requests must not overwrite the latest page"
        );
        assert_eq!(page.loaded_window_for_test().0, Some(10));
        assert_eq!(
            page.sort_intent_for_test(),
            Some(SortIntent {
                field: SortField::Size,
                direction: SortDirection::Descending,
            })
        );
        assert_eq!(page.probe_state()["sort"]["columnStates"][3], "descending");
        assert!(window.find(("sort-indicator", 3usize)).visible());
        assert!(
            page.page_request_idle(),
            "wait-loaded can observe an idle page once the newest sort response applied"
        );
    })
    .unwrap();
}

#[gpui_kit::test]
fn sort_clears_then_paginates_with_the_new_default_snapshot_cursor(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let root = std::env::temp_dir().join(format!("winds-wnd95-pages-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).expect("create temp directory");
    for index in 0..205 {
        std::fs::write(root.join(format!("note-{index:04}.txt")), b"x").expect("write temp file");
    }
    std::fs::write(root.join("zz.txt"), b"1234567890").expect("write distinct final file");

    let mut engine = ListingEngine::new();
    let root_id = engine
        .register_root(&root)
        .expect("register the temp directory");
    let target = engine
        .directory_target(&root_id, "")
        .expect("target the temp directory root");
    let location = engine
        .describe_location(&target)
        .expect("describe the temp directory root");
    let engine = Arc::new(engine);
    let port = EngineDirectoryPort::new(
        Arc::clone(&engine),
        root.clone(),
        cx.background_executor.clone(),
    );
    let requests = Rc::new(RefCell::new(Vec::new()));
    let port = RecordingPort {
        inner: port,
        requests: Rc::clone(&requests),
    };
    let navigation = Rc::new(DirectoryNavigation::new(port));
    navigation.navigate(target.clone());

    let operations_port = EngineOperationsPort::new(
        Arc::clone(&engine),
        cx.background_executor.clone(),
    );
    let palette = load_palette().expect("theme.json should be readable from the repo");
    let catalogs = Catalogs::load(SOURCE_LOCALE).expect("locale catalogs should load");
    let fonts = Fonts::resolve(&[], &palette);
    let mut page = None;
    let build = |window: &mut Window, cx: &mut Context<Root>| {
        let view = cx.new(|cx| {
            ProductPage::new(
                palette.clone(),
                fonts.clone(),
                &catalogs,
                Rc::clone(&navigation),
                Rc::new(EntryOperations::new(operations_port)),
                location.clone(),
                window,
                cx,
            )
        });
        page = Some(view.clone());
        Root::new(view, window, cx)
    };
    let window = cx.open_window(size(px(1440.0), px(900.0)), build);
    let view = page.expect("the window builder ran");
    let mut cleared_snapshot: Option<usize> = None;

    cx.run_until_parked();
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(view.read(cx).probe_state()["status"], "项目总数：206");
        assert_eq!(view.read(cx).loaded_window_for_test(), (Some(1), 0, 200));

        // Click size twice to reach descending, then a third time to clear.
        window.click(("list-column", 3usize), cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        window.click(("list-column", 3usize), cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        let descending_snapshot = view.read(cx).loaded_window_for_test().0;
        assert!(descending_snapshot.is_some());
        assert_ne!(descending_snapshot, Some(1));
        assert_eq!(
            view.read(cx).loaded_names_for_test()[0],
            "zz.txt",
            "size descending puts the largest file before the equal-size notes"
        );

        window.click(("list-column", 3usize), cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        let page = view.read(cx);
        assert_eq!(page.sort_intent_for_test(), None);
        let snapshot = page.loaded_window_for_test().0;
        assert!(snapshot.is_some());
        assert_ne!(snapshot, Some(1));
        cleared_snapshot = snapshot;
        let descending = requests
            .borrow()
            .iter()
            .rev()
            .find(|request| request.sort.is_some())
            .map(|request| request.start)
            .expect("size sort request recorded");
        assert_eq!(descending, 0);
        assert_eq!(page.loaded_window_for_test(), (snapshot, 0, 200));
        assert_eq!(
            page.loaded_names_for_test()[0],
            "note-0000.txt",
            "clearing explicit sort falls back to default name ascending"
        );

        // Scroll past the loaded first page so the page window requests more rows.
        let total_rows = 206.0_f32;
        let row_height = 36.0_f32;
        let list_height = 900.0_f32 - 112.0;
        page.scroll_to(total_rows * row_height - list_height);
        window.render_frame(cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        let page = view.read(cx);
        let cleared_snapshot = cleared_snapshot.expect("cleared default snapshot id");
        let (snapshot, start, end) = page.loaded_window_for_test();
        assert_eq!(
            snapshot,
            Some(cleared_snapshot),
            "continuation reuses the cleared snapshot"
        );
        assert_eq!((start, end), (184, 206));
        {
            let recorded = requests.borrow();
            let continuation = recorded.last().expect("continuation request recorded");
            assert_eq!(
                (continuation.start, continuation.snapshot, continuation.sort),
                (184, Some(SnapshotId(cleared_snapshot as u64)), None),
                "continuation after clearing requests the new default snapshot with sort=None"
            );
        }
        assert_eq!(
            page.loaded_names_for_test(),
            [
                "note-0184.txt",
                "note-0185.txt",
                "note-0186.txt",
                "note-0187.txt",
                "note-0188.txt",
                "note-0189.txt",
                "note-0190.txt",
                "note-0191.txt",
                "note-0192.txt",
                "note-0193.txt",
                "note-0194.txt",
                "note-0195.txt",
                "note-0196.txt",
                "note-0197.txt",
                "note-0198.txt",
                "note-0199.txt",
                "note-0200.txt",
                "note-0201.txt",
                "note-0202.txt",
                "note-0203.txt",
                "note-0204.txt",
                "zz.txt",
            ],
            "continuation after clearing shows the remaining DEFAULT_SORT rows"
        );
        assert_eq!(page.sort_intent_for_test(), None);
    })
    .unwrap();

    let _ = std::fs::remove_dir_all(&root);
}
