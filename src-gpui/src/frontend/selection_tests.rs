//! Headless interaction tests for file-list selection and keyboard navigation.

use std::rc::Rc;
use std::sync::Arc;

use gpui_kit::base::Root;
use gpui_kit::test::TestWindowExt;
use gpui_kit::{
    AppContext, Context, Entity, Modifiers as GpuiModifiers, TestAppContext, Window, WindowHandle,
    px, size,
};
use winds_app::usecases::directory_navigation::DirectoryNavigation;
use winds_app::usecases::entry_ops::EntryOperations;
use winds_core::listing::ListingEngine;

use crate::directory_port::EngineDirectoryPort;
use crate::operations_port::EngineOperationsPort;

use super::i18n::{Catalogs, SOURCE_LOCALE};
use super::pages::ProductPage;
use super::test_control::execute_action;
use super::test_control::input::{TestAction, TestButton};
use super::theme::{Fonts, load_palette};

struct Fixture {
    root: std::path::PathBuf,
    window: WindowHandle<Root>,
    view: Entity<ProductPage<EngineDirectoryPort>>,
}

impl Fixture {
    fn selection(&self, cx: &mut TestAppContext) -> serde_json::Value {
        let mut result = None;
        cx.update_window(self.window.into(), |_, _, cx| {
            result = Some(self.view.read(cx).probe_state()["selection"].clone());
        })
        .unwrap();
        result.expect("selection snapshot was captured")
    }

    fn state(&self, cx: &mut TestAppContext) -> serde_json::Value {
        let mut result = None;
        cx.update_window(self.window.into(), |_, _, cx| {
            result = Some(self.view.read(cx).probe_state());
        })
        .unwrap();
        result.expect("page snapshot was captured")
    }

    fn render(&self, cx: &mut TestAppContext) {
        cx.update_window(self.window.into(), |_, window, cx| {
            window.render_frame(cx);
        })
        .unwrap();
    }

    fn click_row(&self, cx: &mut TestAppContext, row: usize, modifiers: GpuiModifiers) {
        cx.update_window(self.window.into(), |_, window, cx| {
            window.render_frame(cx);
            let center = window.find(("file-row", row)).bounds().center();
            let action = TestAction::Click {
                x: f32::from(center.x),
                y: f32::from(center.y),
                button: TestButton::Left,
                count: 1,
                modifiers,
            };
            execute_action(window, cx, &action).expect("click dispatches");
            window.render_frame(cx);
        })
        .unwrap();
    }

    fn press(&self, cx: &mut TestAppContext, chord: &str) {
        cx.update_window(self.window.into(), |_, window, cx| {
            window.press(chord, cx);
            window.render_frame(cx);
        })
        .unwrap();
    }
}

fn setup(cx: &mut TestAppContext, files: usize, with_subdir: bool) -> Fixture {
    cx.update(gpui_kit::init);
    let root = std::env::temp_dir().join(format!(
        "winds-wnd108-selection-{}-{:?}",
        std::process::id(),
        std::thread::current().id()
    ));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).expect("create temp fixture root");
    for index in 0..files {
        std::fs::write(root.join(format!("file-{index:04}.txt")), b"")
            .expect("write temp fixture file");
    }
    if with_subdir {
        std::fs::create_dir_all(root.join("sub")).expect("create temp sub directory");
        std::fs::write(root.join("sub").join("nested.txt"), b"").expect("write nested file");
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
    navigation.navigate(target);

    let operations_port = EngineOperationsPort::new(
        Arc::clone(&engine),
        cx.background_executor.clone(),
    );
    let palette = load_palette().expect("theme.json should be readable");
    let catalogs = Catalogs::load(SOURCE_LOCALE).expect("locale catalogs should load");
    let fonts = Fonts::resolve(&[], &palette);
    let mut view = None;
    let build = |window: &mut Window, cx: &mut Context<Root>| {
        let page = cx.new(|cx| {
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
        view = Some(page.clone());
        Root::new(page, window, cx)
    };
    let window = cx.open_window(size(px(1440.0), px(900.0)), build);
    let fixture = Fixture {
        root,
        window,
        view: view.expect("the window builder ran"),
    };
    fixture.render(cx);
    cx.run_until_parked();
    fixture.render(cx);
    cx.run_until_parked();
    fixture.render(cx);
    fixture
}

fn ctrl() -> GpuiModifiers {
    GpuiModifiers {
        control: true,
        ..GpuiModifiers::default()
    }
}

fn shift() -> GpuiModifiers {
    GpuiModifiers {
        shift: true,
        ..GpuiModifiers::default()
    }
}

#[gpui_kit::test]
fn row_clicks_and_modifiers_follow_the_selection_model(cx: &mut TestAppContext) {
    let fixture = setup(cx, 6, false);
    assert_eq!(
        fixture.selection(cx),
        serde_json::json!({"rows": [], "focusedRow": null, "selectAll": false})
    );

    fixture.click_row(cx, 1, GpuiModifiers::default());
    assert_eq!(
        fixture.selection(cx),
        serde_json::json!({"rows": [1], "focusedRow": 1, "selectAll": false})
    );

    fixture.click_row(cx, 3, ctrl());
    assert_eq!(
        fixture.selection(cx),
        serde_json::json!({"rows": [1, 3], "focusedRow": 3, "selectAll": false})
    );

    fixture.click_row(cx, 5, shift());
    assert_eq!(
        fixture.selection(cx),
        serde_json::json!({"rows": [3, 4, 5], "focusedRow": 5, "selectAll": false})
    );

    fixture.press(cx, "ctrl-a");
    assert_eq!(
        fixture.selection(cx),
        serde_json::json!({"rows": [0, 1, 2, 3, 4, 5], "focusedRow": 5, "selectAll": true})
    );

    fixture.press(cx, "escape");
    assert_eq!(
        fixture.selection(cx),
        serde_json::json!({"rows": [], "focusedRow": null, "selectAll": false})
    );

    let _ = std::fs::remove_dir_all(&fixture.root);
}

#[gpui_kit::test]
fn keyboard_navigation_and_address_editing_isolation_work(cx: &mut TestAppContext) {
    let fixture = setup(cx, 5, true);
    let sub_index = fixture.state(cx)["listWindow"]["names"]
        .as_array()
        .expect("names sample")
        .iter()
        .position(|name| name == "sub")
        .expect("sub directory is listed");

    fixture.press(cx, "down");
    assert_eq!(
        fixture.selection(cx),
        serde_json::json!({"rows": [0], "focusedRow": 0, "selectAll": false})
    );
    fixture.press(cx, "down");
    fixture.press(cx, "shift-down");
    assert_eq!(
        fixture.selection(cx),
        serde_json::json!({"rows": [1, 2], "focusedRow": 2, "selectAll": false})
    );
    fixture.press(cx, "home");
    assert_eq!(
        fixture.selection(cx),
        serde_json::json!({"rows": [0], "focusedRow": 0, "selectAll": false})
    );
    fixture.press(cx, "end");
    assert_eq!(
        fixture.selection(cx),
        serde_json::json!({"rows": [5], "focusedRow": 5, "selectAll": false})
    );
    fixture.press(cx, "ctrl-a");
    assert_eq!(fixture.selection(cx)["selectAll"], true);

    // Address editing takes over the keyboard without changing list selection.
    fixture.press(cx, "escape");
    fixture.press(cx, "ctrl-l");
    assert_eq!(fixture.state(cx)["editing"], true);
    fixture.press(cx, "down");
    fixture.press(cx, "ctrl-a");
    assert_eq!(
        fixture.selection(cx),
        serde_json::json!({"rows": [], "focusedRow": null, "selectAll": false})
    );
    fixture.press(cx, "escape");

    // Enter on a focused directory enters it and resets the list and selection.
    fixture.click_row(cx, sub_index, GpuiModifiers::default());
    fixture.press(cx, "enter");
    cx.run_until_parked();
    fixture.render(cx);
    cx.run_until_parked();
    fixture.render(cx);
    let state = fixture.state(cx);
    assert_eq!(state["status"], "项目总数：1");
    assert_eq!(
        state["breadcrumbs"].as_array().unwrap().last().unwrap(),
        "sub"
    );
    assert_eq!(
        state["selection"],
        serde_json::json!({"rows": [], "focusedRow": null, "selectAll": false})
    );

    let _ = std::fs::remove_dir_all(&fixture.root);
}

#[gpui_kit::test]
fn selection_follows_pagination_and_clears_on_directory_switch(cx: &mut TestAppContext) {
    let fixture = setup(cx, 245, true);
    assert_eq!(fixture.state(cx)["status"], "项目总数：246");

    // Repeated Down keys must follow the real viewport, not the loaded 200-row page.
    fixture.click_row(cx, 0, GpuiModifiers::default());
    for _ in 0..25 {
        fixture.press(cx, "down");
    }
    assert_eq!(
        fixture.selection(cx),
        serde_json::json!({"rows": [25], "focusedRow": 25, "selectAll": false})
    );
    cx.update_window(fixture.window.into(), |_, window, cx| {
        window.render_frame(cx);
        let row = window
            .try_find(("file-row", 25usize))
            .expect("the focused row is rendered inside the viewport");
        let origin_y = f32::from(row.bounds().origin.y);
        assert!(
            (84.0..872.0).contains(&origin_y),
            "row 25 must be inside the list viewport, got {origin_y}px"
        );
    })
    .unwrap();
    fixture.press(cx, "home");
    assert_eq!(
        fixture.selection(cx),
        serde_json::json!({"rows": [0], "focusedRow": 0, "selectAll": false})
    );

    fixture.click_row(cx, 5, GpuiModifiers::default());
    assert_eq!(fixture.selection(cx)["rows"], serde_json::json!([5]));

    // Scrolling to an unloaded page keeps logical selection without holding rows.
    cx.update_window(fixture.window.into(), |_, _, cx| {
        fixture.view.read(cx).scroll_to(200.0 * 36.0 + 18.0);
    })
    .unwrap();
    fixture.render(cx);
    cx.run_until_parked();
    fixture.render(cx);
    assert_eq!(fixture.state(cx)["listWindow"]["start"], 200);
    assert_eq!(
        fixture.selection(cx),
        serde_json::json!({"rows": [], "focusedRow": 5, "selectAll": false})
    );

    // Ctrl+A is a select-all marker: newly paged rows are selected too.
    fixture.press(cx, "ctrl-a");
    assert_eq!(fixture.selection(cx)["selectAll"], true);
    assert_eq!(
        fixture.selection(cx)["rows"],
        serde_json::json!((200..246).collect::<Vec<_>>())
    );

    // Keyboard navigation moves focus on the loaded tail page and then
    // scrolls back to an unloaded page, syncing focus once it arrives.
    fixture.press(cx, "escape");
    fixture.press(cx, "end");
    assert_eq!(
        fixture.selection(cx),
        serde_json::json!({"rows": [245], "focusedRow": 245, "selectAll": false})
    );
    fixture.press(cx, "home");
    cx.run_until_parked();
    fixture.render(cx);
    cx.run_until_parked();
    fixture.render(cx);
    assert_eq!(fixture.state(cx)["listWindow"]["start"], 0);
    assert_eq!(
        fixture.selection(cx),
        serde_json::json!({"rows": [0], "focusedRow": 0, "selectAll": false})
    );

    let sub_text = fixture.root.join("sub").to_string_lossy().into_owned();
    fixture.press(cx, "ctrl-l");
    cx.update_window(fixture.window.into(), |_, window, cx| {
        window.input(&sub_text, cx);
        window.render_frame(cx);
        window.press("enter", cx);
    })
    .unwrap();
    cx.run_until_parked();
    fixture.render(cx);
    cx.run_until_parked();
    fixture.render(cx);
    let state = fixture.state(cx);
    assert_eq!(state["status"], "项目总数：1");
    assert_eq!(
        state["selection"],
        serde_json::json!({"rows": [], "focusedRow": null, "selectAll": false})
    );

    let _ = std::fs::remove_dir_all(&fixture.root);
}
