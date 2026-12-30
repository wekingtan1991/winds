//! Headless interaction tests for column-header sort intents and snapshot sync.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;

use gpui_kit::base::Root;
use gpui_kit::test::TestWindowExt;
use gpui_kit::{AppContext, Context, TestAppContext, Window, px, size};
use winds_app::cancellation::CancelToken;
use winds_app::ports::directory::{DirectoryError, DirectoryPort};
use winds_app::usecases::directory_navigation::DirectoryNavigation;
use winds_core::contract::{
    EntryAttributes, EntryIdIssuer, EntryIdStability, EntryKind, EntryName, EntryRow, FileEntry,
    PageCursor, PageRequest, PageResponse, PlaceholderState, RootId, SnapshotId, SortDirection,
    SortField, SortIntent,
};
use winds_core::diagnostics::DiagnosticContext;
use winds_core::listing::ListingEngine;
use winds_core::paths::{AddressLocation, PathsError};

use crate::directory_port::EngineDirectoryPort;

use super::i18n::{Catalogs, SOURCE_LOCALE};
use super::pages::ProductPage;
use super::theme::{Fonts, load_palette};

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

struct SortFakePort {
    requests: Rc<RefCell<Vec<PageRequest>>>,
    next_snapshot: Cell<u64>,
    invalid_once: Rc<Cell<bool>>,
}

impl DirectoryPort for SortFakePort {
    fn resolve_address(&self, _input: &str) -> Result<AddressLocation, DirectoryError> {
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
        let snapshot = match request.snapshot {
            Some(snapshot) => snapshot,
            None => {
                let next = self.next_snapshot.get() + 1;
                self.next_snapshot.set(next);
                SnapshotId(next)
            }
        };
        if self.invalid_once.replace(false) {
            return PageResponse::new(
                Vec::new(),
                PageCursor::new(SnapshotId(999), 0, 0, 0, false),
                EntryIdStability::Stable,
            )
            .map_err(DirectoryError::Listing);
        }
        let start = usize::try_from(request.start).unwrap_or(usize::MAX);
        let count = 3usize.saturating_sub(start).min(request.page_size);
        let rows = (start..start + count).map(synthetic_row).collect();
        PageResponse::new(
            rows,
            PageCursor::new(snapshot, start as u64, (start + count) as u64, 3, true),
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
    let port = EngineDirectoryPort::new(
        Arc::new(engine),
        root.clone(),
        cx.background_executor.clone(),
    );
    let navigation = Rc::new(DirectoryNavigation::new(port));
    navigation.navigate(target.clone());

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
    let mut initial_snapshot = None;
    let mut resorted_snapshot = None;
    cx.run_until_parked();
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        let state = view.read(cx).probe_state();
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
            view.read(cx).loaded_names_for_test(),
            ["folder", "a.txt", "b.txt", "c.log"],
            "default sort is name ascending with directories first"
        );
        for index in 0..4usize {
            assert!(window.try_find(("sort-indicator", index)).is_none());
        }
        initial_snapshot = view.read(cx).loaded_window_for_test().0;
        assert!(initial_snapshot.is_some());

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
        assert!(window.find(("sort-indicator", 3usize)).visible());
        for index in 0..3usize {
            assert!(window.try_find(("sort-indicator", index)).is_none());
        }
        assert_eq!(
            window.find(("list-column", 3usize)).label(),
            Some("大小，已按升序排列")
        );
        resorted_snapshot = page.loaded_window_for_test().0;
        assert!(resorted_snapshot.is_some());
        assert_ne!(
            resorted_snapshot, initial_snapshot,
            "an explicit sort change creates a new snapshot id in core"
        );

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
        assert!(window.find(("sort-indicator", 3usize)).visible());
        let descending_snapshot = page.loaded_window_for_test().0;
        assert_ne!(descending_snapshot, initial_snapshot);
        assert_ne!(descending_snapshot, resorted_snapshot);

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
        for index in 0..4usize {
            assert!(window.try_find(("sort-indicator", index)).is_none());
        }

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
        assert!(window.find(("sort-indicator", 1usize)).visible());
        assert!(window.try_find(("sort-indicator", 3usize)).is_none());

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
                field: SortField::Modified,
                direction: SortDirection::Ascending,
            }),
            "sort intent survives directory navigation"
        );
        assert_eq!(page.loaded_names_for_test(), ["inside.txt"]);
        assert_eq!(
            state["sort"]["columnStates"],
            serde_json::json!(["inactive", "ascending", "inactive", "inactive"])
        );
        assert!(window.find(("sort-indicator", 1usize)).visible());
    })
    .unwrap();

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
    let navigation = Rc::new(DirectoryNavigation::new(SortFakePort {
        requests: Rc::clone(&requests),
        next_snapshot: Cell::new(0),
        invalid_once: Rc::clone(&invalid_once),
    }));
    navigation.navigate(location.target().clone());

    let mut page = None;
    let build = |window: &mut Window, cx: &mut Context<Root>| {
        let view = cx.new(|cx| {
            ProductPage::new(
                palette.clone(),
                fonts.clone(),
                &catalogs,
                Rc::clone(&navigation),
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

        window.click(("list-column", 3usize), cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(requests.borrow().len(), 3);
        let third = &requests.borrow()[2];
        assert_eq!(third.snapshot, Some(SnapshotId(1)));
        assert_eq!(
            third.sort,
            Some(SortIntent {
                field: SortField::Size,
                direction: SortDirection::Descending,
            })
        );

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
        assert_eq!(view.read(cx).loaded_window_for_test().0, Some(2));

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
        assert_eq!(sorted.snapshot, Some(SnapshotId(2)));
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
        assert_eq!(view.read(cx).loaded_window_for_test().0, Some(3));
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

    let mut page = None;
    let build = |window: &mut Window, cx: &mut Context<Root>| {
        let view = cx.new(|cx| {
            ProductPage::new(
                palette.clone(),
                fonts.clone(),
                &catalogs,
                Rc::clone(&navigation),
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
        assert!(!view.read(cx).page_request_idle(), "a pending request is not idle");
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
