//! Headless context-menu tests (WND-44): keyboard open, navigation and
//! dismissal over the popup layer base.

use std::rc::Rc;
use std::sync::Arc;

use gpui_kit::base::Root;
use gpui_kit::test::TestWindowExt;
use gpui_kit::{AppContext, Entity, TestAppContext, Window, WindowHandle, px, size};
use winds_app::usecases::directory_navigation::DirectoryNavigation;
use winds_core::listing::ListingEngine;

use crate::directory_port::EngineDirectoryPort;
use crate::operations_port::EngineOperationsPort;

use super::super::i18n::{Catalogs, SOURCE_LOCALE};
use super::super::pages::ProductPage;
use super::super::test_control::execute_action;
use super::super::test_control::input::{TestAction, TestButton};
use super::super::theme::{Fonts, load_palette};

struct Fixture {
    root: std::path::PathBuf,
    window: WindowHandle<Root>,
    view: Entity<ProductPage<EngineDirectoryPort>>,
}

impl Fixture {
    fn state(&self, cx: &mut TestAppContext) -> serde_json::Value {
        let mut result = None;
        cx.update_window(self.window.into(), |_, _, cx| {
            result = Some(self.view.read(cx).probe_state()["menu"].clone());
        })
        .unwrap();
        result.expect("menu snapshot was captured")
    }

    fn render(&self, cx: &mut TestAppContext) {
        cx.update_window(self.window.into(), |_, window, cx| {
            window.render_frame(cx);
        })
        .unwrap();
    }

    fn click_row(&self, cx: &mut TestAppContext, row: usize) {
        cx.update_window(self.window.into(), |_, window, cx| {
            window.render_frame(cx);
            let center = window.find(("file-row", row)).bounds().center();
            let action = TestAction::Click {
                x: f32::from(center.x),
                y: f32::from(center.y),
                button: TestButton::Left,
                count: 1,
                modifiers: Default::default(),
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

    fn page_probe(&self, cx: &mut TestAppContext) -> serde_json::Value {
        let mut result = None;
        cx.update_window(self.window.into(), |_, _, cx| {
            result = Some(self.view.read(cx).probe_state());
        })
        .unwrap();
        result.expect("page snapshot was captured")
    }
}

fn setup(cx: &mut TestAppContext, files: usize) -> Fixture {
    cx.update(gpui_kit::init);
    let root = std::env::temp_dir().join(format!(
        "winds-wnd44-context-menu-{}-{:?}",
        std::process::id(),
        std::thread::current().id()
    ));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).expect("create temp fixture root");
    for index in 0..files {
        std::fs::write(root.join(format!("file-{index:04}.txt")), b"")
            .expect("write temp fixture file");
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

    let operations_port =
        EngineOperationsPort::new(Arc::clone(&engine), cx.background_executor.clone());
    let palette = load_palette().expect("theme.json should be readable");
    let catalogs = Catalogs::load(SOURCE_LOCALE).expect("locale catalogs should load");
    let fonts = Fonts::resolve(&[], &palette);
    let mut view = None;
    let build = |window: &mut Window, cx: &mut gpui_kit::Context<Root>| {
        let page = cx.new(|cx| {
            ProductPage::new(
                palette.clone(),
                fonts.clone(),
                &catalogs,
                Rc::clone(&navigation),
                Rc::new(winds_app::usecases::entry_ops::EntryOperations::new(
                    operations_port,
                )),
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

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

#[gpui_kit::test]
fn scenario_case_context_menu_navigates_by_keyboard(cx: &mut TestAppContext) {
    let fixture = setup(cx, 6);
    assert_eq!(
        fixture.state(cx),
        serde_json::json!({"open": false, "commands": [], "lastCommand": null})
    );

    // A selected row brings the entry family; Escape closes it.
    fixture.click_row(cx, 1);
    fixture.press(cx, "shift-f10");
    assert_eq!(
        fixture.state(cx),
        serde_json::json!({"open": true, "commands": ["open", "copy", "cut", "rename", "delete", "undo"], "lastCommand": null})
    );
    fixture.press(cx, "escape");
    assert_eq!(
        fixture.state(cx),
        serde_json::json!({"open": false, "commands": [], "lastCommand": null})
    );

    // The menu opens unhighlighted (matching the shell): Down highlights the
    // first item, Enter executes it, and confirming dismisses the menu while
    // the page records the executed command.
    fixture.press(cx, "shift-f10");
    fixture.press(cx, "down");
    fixture.press(cx, "enter");
    assert_eq!(
        fixture.state(cx),
        serde_json::json!({"open": false, "commands": [], "lastCommand": "open"})
    );

    // Escape with the menu closed clears the selection, so the next open
    // shows the directory family.
    fixture.press(cx, "escape");
    assert_eq!(
        fixture.page_probe(cx)["selection"]["rows"],
        serde_json::json!([])
    );

    // Three Downs walk the highlight to Refresh, so Enter records "refresh"
    // and proves arrow navigation moves between items.
    fixture.press(cx, "shift-f10");
    assert_eq!(
        fixture.state(cx),
        serde_json::json!({"open": true, "commands": ["newFolder", "newFile", "refresh", "undo"], "lastCommand": "open"})
    );
    fixture.press(cx, "down");
    fixture.press(cx, "down");
    fixture.press(cx, "down");
    fixture.press(cx, "enter");
    assert_eq!(
        fixture.state(cx),
        serde_json::json!({"open": false, "commands": [], "lastCommand": "refresh"})
    );
}
