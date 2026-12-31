//! Headless interaction test proving the gpui-kit test harness on Windows.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

use gpui_kit::base::Root;
use gpui_kit::component::{
    button::Button,
    input::{Input, InputState},
};
use gpui_kit::test::{TestSupportExt, TestWindowExt};
use gpui_kit::{
    AppContext, Context, Entity, Pixels, Render, TestAppContext, Window, div, prelude::*, px, size,
};
use winds_app::cancellation::CancelToken;
use winds_app::ports::directory::{DirectoryError, DirectoryPort};
use winds_app::usecases::directory_navigation::DirectoryNavigation;
use winds_app::usecases::entry_ops::EntryOperations;
use winds_core::contract::{
    DirTarget, EntryAttributes, EntryIdIssuer, EntryIdStability, EntryKind, EntryName, EntryRow,
    FileEntry, PageCursor, PageRequest, PageResponse, PlaceholderState, RootId, SnapshotId,
};
use winds_core::diagnostics::DiagnosticContext;
use winds_core::listing::ListingEngine;
use winds_core::paths::{AddressLocation, PathsError};

use crate::directory_port::EngineDirectoryPort;
use crate::operations_port::EngineOperationsPort;

use super::i18n::{Catalogs, SOURCE_LOCALE};
use super::pages::ProductPage;
use super::test_control::execute_action;
use super::test_control::input::parse_actions;
use super::theme::{Fonts, load_palette};

struct FakeDirectoryPort {
    total: usize,
    requests: Rc<RefCell<Vec<PageRequest>>>,
}

fn fake_row(index: usize) -> EntryRow {
    let id = EntryIdIssuer::new().issue_degraded(&RootId("fake".to_owned()), 0, index as u64);
    EntryRow::Data(FileEntry {
        id,
        name: EntryName::new(format!("file-{index:04}.txt")).expect("valid fake name"),
        kind: EntryKind::File,
        size: Some(index as u64),
        modified: None,
        attributes: EntryAttributes::default(),
        placeholder: PlaceholderState::Local,
    })
}

impl DirectoryPort for FakeDirectoryPort {
    fn resolve_address(&self, _input: &str) -> Result<AddressLocation, DirectoryError> {
        Err(DirectoryError::Paths(PathsError::InvalidAddress {
            context: DiagnosticContext::new("fake-port"),
        }))
    }

    fn resolve_child_directory(
        &self,
        _parent: &DirTarget,
        _name: &str,
    ) -> Result<AddressLocation, DirectoryError> {
        Err(DirectoryError::Paths(PathsError::InvalidAddress {
            context: DiagnosticContext::new("fake-port"),
        }))
    }

    async fn list_page(
        &self,
        request: PageRequest,
        _cancel: CancelToken,
    ) -> Result<PageResponse, DirectoryError> {
        self.requests.borrow_mut().push(request.clone());
        let snapshot = request.snapshot.unwrap_or(SnapshotId(7));
        let start = usize::try_from(request.start).unwrap_or(usize::MAX);
        let end = start.saturating_add(request.page_size).min(self.total);
        let rows = (start..end).map(fake_row).collect();
        PageResponse::new(
            rows,
            PageCursor::new(snapshot, start as u64, end as u64, self.total as u64, true),
            EntryIdStability::Stable,
        )
        .map_err(DirectoryError::Listing)
    }
}

fn fake_location() -> AddressLocation {
    let mut engine = ListingEngine::new();
    let root = engine
        .register_root(r"C:\winds-fixture")
        .expect("fake fixture root registers");
    let target = engine
        .directory_target(&root, "")
        .expect("fake fixture target is created");
    engine
        .describe_location(&target)
        .expect("fake fixture location is described")
}

fn fake_navigation(
    total: usize,
    requests: Rc<RefCell<Vec<PageRequest>>>,
) -> (Rc<DirectoryNavigation<FakeDirectoryPort>>, AddressLocation) {
    let location = fake_location();
    let navigation = Rc::new(DirectoryNavigation::new(FakeDirectoryPort {
        total,
        requests,
    }));
    navigation.navigate(location.target().clone());
    (navigation, location)
}

struct CommitField {
    draft: Entity<InputState>,
    committed: Option<String>,
    commits: usize,
}

impl CommitField {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        Self {
            draft: cx.new(|cx| InputState::new(window, cx)),
            committed: None,
            commits: 0,
        }
    }
}

impl Render for CommitField {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .size_full()
            .flex()
            .flex_col()
            .gap_2()
            .p_4()
            .child(
                Input::new(&self.draft)
                    .id("rename-input")
                    .aria_label("Rename target"),
            )
            .child(
                Button::new("commit")
                    .label("Commit")
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.committed = Some(this.draft.read(cx).value().to_string());
                        this.commits += 1;
                        cx.notify();
                    })),
            )
            .child(
                div()
                    .id("commit-status")
                    .test_support()
                    .child(self.committed.clone().unwrap_or_default()),
            )
    }
}

#[gpui_kit::test]
fn headless_click_input_and_element_id_assertions_work(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let mut content = None;
    let build = |window: &mut Window, cx: &mut Context<Root>| {
        let view = cx.new(|cx| CommitField::new(window, cx));
        content = Some(view.clone());
        Root::new(view, window, cx)
    };
    let window = cx.open_window(size(px(480.0), px(320.0)), build);
    let view = content.expect("the window builder ran");

    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);

        // ElementId lookup finds the input with real bounds before any interaction.
        let input = window.find("rename-input");
        assert!(input.visible());
        assert!(input.bounds().size.width > px(0.0));
        assert_eq!(input.focused(), Some(false));

        // A real click through hit testing focuses the input.
        window.click("rename-input", cx);
        assert_eq!(window.find("rename-input").focused(), Some(true));

        // Typed text reaches the focused input and is observable through both
        // the accessibility snapshot and the owning entity.
        window.input("季度报表", cx);
        assert_eq!(window.find("rename-input").value(), Some("季度报表"));
        assert_eq!(view.read(cx).draft.read(cx).value(), "季度报表");

        // Clicking the button runs the owner callback with the typed value.
        window.click("commit", cx);
        assert_eq!(view.read(cx).commits, 1);
        assert_eq!(view.read(cx).committed.as_deref(), Some("季度报表"));

        // The updated element is still addressable by ElementId after the rerender.
        let status = window.find("commit-status");
        assert!(status.visible());
        assert!(status.bounds().size.width > px(0.0));
    })
    .unwrap();
}

#[gpui_kit::test]
fn simulated_input_actions_drive_the_window_through_its_own_input_pipeline(
    cx: &mut TestAppContext,
) {
    cx.update(gpui_kit::init);
    let mut content = None;
    let build = |window: &mut Window, cx: &mut Context<Root>| {
        let view = cx.new(|cx| CommitField::new(window, cx));
        content = Some(view.clone());
        Root::new(view, window, cx)
    };
    let window = cx.open_window(size(px(480.0), px(320.0)), build);
    let view = content.expect("the window builder ran");

    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        let input = window.find("rename-input").bounds().center();
        let button = window.find("commit").bounds().center();
        let script = format!(
            r#"{{
                "version": 1,
                "actions": [
                    {{"action": "move", "x": 10, "y": 10}},
                    {{"action": "drag", "from": [10, 10], "to": [40, 40], "steps": 3}},
                    {{"action": "scroll", "x": 10, "y": 10, "dx": 0, "dy": -1, "unit": "line"}},
                    {{"action": "click", "x": {}, "y": {}}},
                    {{"action": "type", "text": "季度报表x"}},
                    {{"action": "key", "key": "backspace"}},
                    {{"action": "click", "x": {}, "y": {}}}
                ]
            }}"#,
            f32::from(input.x),
            f32::from(input.y),
            f32::from(button.x),
            f32::from(button.y)
        );
        let actions = parse_actions(&script).expect("the action script parses");
        for action in &actions {
            execute_action(window, cx, action).expect("the action dispatches");
            window.render_frame(cx);
        }

        assert_eq!(view.read(cx).commits, 1);
        assert_eq!(view.read(cx).committed.as_deref(), Some("季度报表"));
    })
    .unwrap();
}

fn assert_close(actual: Pixels, expected: f32) {
    let value = f32::from(actual);
    assert!(
        (value - expected).abs() <= 1.0,
        "expected {expected}px (+/-1), got {value}px"
    );
}

/// A throwaway entry-ops use case for pages whose navigation is synthetic
/// and never triggers a mutation.
fn throwaway_ops(cx: &TestAppContext) -> Rc<EntryOperations<EngineOperationsPort>> {
    Rc::new(EntryOperations::new(EngineOperationsPort::new(
        Arc::new(ListingEngine::new()),
        cx.background_executor.clone(),
    )))
}

#[gpui_kit::test]
fn product_page_renders_the_three_region_skeleton(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let palette = load_palette().expect("theme.json should be readable from the repo");
    let catalogs = Catalogs::load(SOURCE_LOCALE).expect("locale catalogs should load");
    let fonts = Fonts::resolve(&[], &palette);
    let mut page = None;
    let requests = Rc::new(RefCell::new(Vec::new()));
    let (navigation, location) = fake_navigation(0, Rc::clone(&requests));
    // The synthetic navigation never triggers mutations; the ops port is a
    // throwaway instance satisfying the page's concrete field.
    let ops = Rc::new(EntryOperations::new(EngineOperationsPort::new(
        Arc::new(ListingEngine::new()),
        cx.background_executor.clone(),
    )));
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
    assert!(page.is_some(), "the window builder ran");

    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);

        let address = window.find("address-region");
        assert!(address.visible());
        assert_close(address.bounds().origin.y, 0.0);
        assert_close(address.bounds().size.width, 1440.0);
        assert_close(address.bounds().size.height, 48.0);

        let breadcrumb = window.find("breadcrumb");
        assert!(breadcrumb.visible());
        let bar = window.find("address-bar");
        assert!(bar.visible());
        assert_close(bar.bounds().origin.y, 8.0);
        assert_close(bar.bounds().size.width, 1416.0);
        assert_close(bar.bounds().size.height, 32.0);

        let list = window.find("list-region");
        assert!(list.visible());
        assert_close(list.bounds().origin.y, 48.0);
        assert_close(list.bounds().size.height, 824.0);

        let header = window.find("list-header");
        assert!(header.visible());
        assert_close(header.bounds().origin.y, 48.0);
        assert_close(header.bounds().size.height, 36.0);

        let columns: Vec<_> = (0..4usize)
            .map(|index| window.find(("list-column", index)))
            .collect();
        for column in &columns {
            assert!(column.visible());
        }
        assert_close(columns[1].bounds().size.width, 150.0);
        assert_close(columns[2].bounds().size.width, 120.0);
        assert_close(columns[3].bounds().size.width, 96.0);
        let header_right =
            f32::from(header.bounds().origin.x) + f32::from(header.bounds().size.width);
        let last = columns[3].bounds();
        let last_right = f32::from(last.origin.x) + f32::from(last.size.width);
        assert!(
            last_right <= header_right + 1.0,
            "last column right {last_right}px must fit header right {header_right}px"
        );

        let body = window.find("list-body");
        assert!(body.visible());
        assert_close(body.bounds().origin.y, 84.0);
        assert_close(body.bounds().size.height, 788.0);

        let status = window.find("status-bar");
        assert!(status.visible());
        assert_close(status.bounds().origin.y, 872.0);
        assert_close(status.bounds().size.width, 1440.0);
        assert_close(status.bounds().size.height, 28.0);
    })
    .unwrap();
}

#[gpui_kit::test]
fn product_page_loads_pages_through_the_navigation_use_case(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let palette = load_palette().expect("theme.json should be readable from the repo");
    let catalogs = Catalogs::load(SOURCE_LOCALE).expect("locale catalogs should load");
    let fonts = Fonts::resolve(&[], &palette);
    let requests = Rc::new(RefCell::new(Vec::new()));
    let (navigation, location) = fake_navigation(450, Rc::clone(&requests));
    let ops = throwaway_ops(cx);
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
        assert_eq!(
            (first.start, first.page_size, first.snapshot),
            (0, 200, None)
        );
        assert_eq!(view.read(cx).probe_state()["status"], "项目总数：450");
        assert_eq!(view.read(cx).loaded_window_for_test(), (Some(7), 0, 200));
    })
    .unwrap();

    cx.update_window(window.into(), |_, window, cx| {
        view.read(cx).scroll_to(200.0 * 36.0 + 18.0);
        window.render_frame(cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        assert_eq!(requests.borrow().len(), 2);
        let second = &requests.borrow()[1];
        assert_eq!(second.start, 200);
        assert_eq!(second.page_size, 200);
        assert_eq!(second.snapshot, Some(SnapshotId(7)));
        assert_eq!(view.read(cx).loaded_window_for_test(), (Some(7), 200, 400));
    })
    .unwrap();
}

#[gpui_kit::test]
fn product_page_loads_a_real_directory_in_bounded_pages(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let root = std::env::temp_dir().join(format!("winds-wnd43-pages-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).expect("create temp directory");
    for index in 0..205 {
        std::fs::write(root.join(format!("file-{index:04}.txt")), b"").expect("write temp file");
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
        assert_eq!(view.read(cx).probe_state()["status"], "项目总数：205");
        assert_eq!(view.read(cx).loaded_window_for_test().1, 0);
        assert_eq!(view.read(cx).loaded_window_for_test().2, 200);
    })
    .unwrap();

    const TOTAL_ROWS: f32 = 205.0;
    const ROW_HEIGHT: f32 = 36.0;
    const LIST_HEIGHT: f32 = 900.0 - 112.0;
    let max_scroll = TOTAL_ROWS * ROW_HEIGHT - LIST_HEIGHT;
    cx.update_window(window.into(), |_, window, cx| {
        view.read(cx).scroll_to(max_scroll);
        window.render_frame(cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        let (_, start, end) = view.read(cx).loaded_window_for_test();
        assert!(
            start < 205 && end == 205,
            "scrolling to the end loads the tail page, got {start}..{end}"
        );
        assert_eq!(view.read(cx).probe_state()["status"], "项目总数：205");
    })
    .unwrap();

    let _ = std::fs::remove_dir_all(&root);
}

#[gpui_kit::test]
fn product_page_address_bar_and_history_navigation_work(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let root = std::env::temp_dir().join(format!("winds-wnd45-address-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(root.join("sub")).expect("create temp sub directory");
    std::fs::write(root.join("a.txt"), b"").expect("write temp file");
    std::fs::write(root.join("sub").join("b.txt"), b"").expect("write nested temp file");
    let leaf = root
        .file_name()
        .expect("temp root has a file name")
        .to_string_lossy()
        .into_owned();
    let root_text = root.to_string_lossy().into_owned();
    let sub_path = root.join("sub");
    let sub_text = sub_path.to_string_lossy().into_owned();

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

    // Initial location: This PC > root, with the root directory's entries.
    cx.run_until_parked();
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        let state = view.read(cx).probe_state();
        assert_eq!(
            state["breadcrumbs"],
            serde_json::json!(["此电脑", leaf.as_str()])
        );
        assert_eq!(state["status"], "项目总数：2");
        assert_eq!(state["address"], root_text.as_str());
        assert_eq!(state["editing"], false);
        assert!(state["addressError"].is_null());
        assert!(window.try_find("address-input").is_none());
    })
    .unwrap();

    // Ctrl+L switches the breadcrumb trail into the editable address input.
    cx.update_window(window.into(), |_, window, cx| {
        window.press("ctrl-l", cx);
        window.render_frame(cx);
        let input = window.find("address-input");
        assert!(input.visible());
        assert_eq!(input.focused(), Some(true));
        assert_eq!(input.value(), Some(root_text.as_str()));
        assert_eq!(view.read(cx).probe_state()["editing"], true);
    })
    .unwrap();

    // Typing an absolute path and pressing Enter navigates into it.
    cx.update_window(window.into(), |_, window, cx| {
        window.input(&sub_text, cx);
        window.render_frame(cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        let state = view.read(cx).probe_state();
        assert_eq!(state["editing"], true);
        assert_eq!(state["address"], sub_text.as_str());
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
        let state = view.read(cx).probe_state();
        assert_eq!(state["editing"], false);
        assert!(window.try_find("address-input").is_none());
        assert_eq!(
            state["breadcrumbs"],
            serde_json::json!(["此电脑", leaf.as_str(), "sub"])
        );
        assert_eq!(state["status"], "项目总数：1");
        assert_eq!(state["address"], sub_text.as_str());
    })
    .unwrap();

    // Alt+Left and Alt+Right walk the navigation history.
    cx.update_window(window.into(), |_, window, cx| {
        window.press("alt-left", cx);
        window.render_frame(cx);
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
        let state = view.read(cx).probe_state();
        assert_eq!(
            state["breadcrumbs"],
            serde_json::json!(["此电脑", leaf.as_str()])
        );
        assert_eq!(state["status"], "项目总数：2");
        assert_eq!(state["address"], root_text.as_str());
        window.press("alt-right", cx);
        window.render_frame(cx);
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
        let state = view.read(cx).probe_state();
        assert_eq!(
            state["breadcrumbs"],
            serde_json::json!(["此电脑", leaf.as_str(), "sub"])
        );
        assert_eq!(state["status"], "项目总数：1");

        // Clicking an ancestor breadcrumb navigates there.
        window.click(("crumb", 0usize), cx);
        window.render_frame(cx);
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
        let state = view.read(cx).probe_state();
        assert_eq!(
            state["breadcrumbs"],
            serde_json::json!(["此电脑", leaf.as_str()])
        );
        assert_eq!(state["status"], "项目总数：2");
        assert_eq!(state["address"], root_text.as_str());
    })
    .unwrap();

    // Rejected input keeps editing open with the localized error, without navigating.
    cx.update_window(window.into(), |_, window, cx| {
        window.press("ctrl-l", cx);
        window.render_frame(cx);
        window.input("relative/path", cx);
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
        let state = view.read(cx).probe_state();
        assert_eq!(state["editing"], true);
        assert_eq!(state["address"], "relative/path");
        assert_eq!(state["addressError"], "地址栏路径无效");
        assert_eq!(state["status"], "项目总数：2");
        assert!(window.find("address-error").visible());
        assert_eq!(window.find("address-input").focused(), Some(true));

        // Escape cancels editing and clears the error.
        window.press("escape", cx);
        window.render_frame(cx);
        let state = view.read(cx).probe_state();
        assert_eq!(state["editing"], false);
        assert!(state["addressError"].is_null());
        assert_eq!(
            state["breadcrumbs"],
            serde_json::json!(["此电脑", leaf.as_str()])
        );
        assert_eq!(state["status"], "项目总数：2");
        assert!(window.try_find("address-input").is_none());
        assert!(window.try_find("address-error").is_none());
    })
    .unwrap();

    let _ = std::fs::remove_dir_all(&root);
}
