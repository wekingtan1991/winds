//! Headless inline-editor tests (WND-88): rename commit and rejection
//! paths, create with the fallback suffix, and editor keyboard rules.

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
use super::super::menus;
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
    fn inline_edit_state(&self, cx: &mut TestAppContext) -> serde_json::Value {
        let mut result = None;
        cx.update_window(self.window.into(), |_, _, cx| {
            result = Some(self.view.read(cx).probe_state()["inlineEdit"].clone());
        })
        .unwrap();
        result.expect("inline edit snapshot was captured")
    }

    fn list_names(&self, cx: &mut TestAppContext) -> Vec<String> {
        let mut result = None;
        cx.update_window(self.window.into(), |_, _, cx| {
            let window = &self.view.read(cx).probe_state()["listWindow"]["names"];
            result = Some(
                window
                    .as_array()
                    .expect("names sample is an array")
                    .iter()
                    .map(|name| name.as_str().expect("a name is a string").to_owned())
                    .collect::<Vec<_>>(),
            );
        })
        .unwrap();
        result.expect("names were captured")
    }

    fn render(&self, cx: &mut TestAppContext) {
        cx.update_window(self.window.into(), |_, window, cx| {
            window.render_frame(cx);
        })
        .unwrap();
    }

    fn settle(&self, cx: &mut TestAppContext) {
        for _ in 0..4 {
            self.render(cx);
            cx.run_until_parked();
            self.render(cx);
        }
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

    fn type_text(&self, cx: &mut TestAppContext, text: &str) {
        cx.update_window(self.window.into(), |_, window, cx| {
            window.input(text, cx);
            window.render_frame(cx);
        })
        .unwrap();
    }

    fn dispatch_new_folder(&self, cx: &mut TestAppContext) {
        cx.update_window(self.window.into(), |_, window, cx| {
            window.dispatch_action(Box::new(menus::MenuNewFolder), cx);
            window.render_frame(cx);
        })
        .unwrap();
    }
}

fn setup(cx: &mut TestAppContext, occupants: &[&str]) -> Fixture {
    cx.update(gpui_kit::init);
    let root = std::env::temp_dir().join(format!(
        "winds-wnd88-inline-edit-{}-{:?}",
        std::process::id(),
        std::thread::current().id()
    ));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).expect("create temp fixture root");
    for name in occupants {
        let path = root.join(name);
        if name.ends_with('/') {
            std::fs::create_dir_all(path).expect("create temp fixture directory");
        } else {
            std::fs::write(path, b"").expect("write temp fixture file");
        }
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
    fixture.settle(cx);
    fixture
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

#[gpui_kit::test]
fn f2_opens_the_editor_and_commit_renames_on_disk(cx: &mut TestAppContext) {
    let fixture = setup(cx, &["alpha.txt", "beta.txt", "gamma.txt"]);
    assert_eq!(
        fixture.inline_edit_state(cx),
        serde_json::json!({"active": false, "error": null, "lastCommit": null})
    );

    fixture.click_row(cx, 0);
    fixture.press(cx, "f2");
    assert_eq!(
        fixture.inline_edit_state(cx),
        serde_json::json!({"active": true, "error": null, "lastCommit": null})
    );

    fixture.type_text(cx, "final.txt");
    fixture.press(cx, "enter");
    fixture.settle(cx);
    assert_eq!(
        fixture.inline_edit_state(cx),
        serde_json::json!({"active": false, "error": null, "lastCommit": "rename"})
    );
    assert!(
        !fixture.root.join("alpha.txt").exists(),
        "the old name is gone"
    );
    assert!(fixture.root.join("final.txt").is_file());
    assert!(
        fixture.list_names(cx).contains(&"final.txt".to_owned()),
        "the reloaded page shows the new name"
    );
}

#[gpui_kit::test]
fn invalid_name_reports_and_keeps_the_editor_open(cx: &mut TestAppContext) {
    let fixture = setup(cx, &["alpha.txt", "beta.txt"]);

    fixture.click_row(cx, 0);
    fixture.press(cx, "f2");
    fixture.type_text(cx, "con");
    fixture.press(cx, "enter");
    fixture.settle(cx);
    let state = fixture.inline_edit_state(cx);
    assert_eq!(state["active"], serde_json::json!(true));
    assert!(
        state["error"].is_string(),
        "the rejection carries a visible message"
    );
    assert!(
        fixture.root.join("alpha.txt").is_file(),
        "nothing was renamed"
    );

    fixture.press(cx, "escape");
    fixture.settle(cx);
    assert_eq!(
        fixture.inline_edit_state(cx)["active"],
        serde_json::json!(false)
    );
}

#[gpui_kit::test]
fn renaming_onto_an_occupied_name_reports_conflict(cx: &mut TestAppContext) {
    let fixture = setup(cx, &["alpha.txt", "beta.txt"]);

    fixture.click_row(cx, 0);
    fixture.press(cx, "f2");
    fixture.type_text(cx, "beta.txt");
    fixture.press(cx, "enter");
    fixture.settle(cx);
    let state = fixture.inline_edit_state(cx);
    assert_eq!(state["active"], serde_json::json!(true));
    assert!(state["error"].is_string(), "the conflict is visible");
    assert!(fixture.root.join("alpha.txt").is_file());
    assert!(fixture.root.join("beta.txt").is_file());

    fixture.press(cx, "escape");
}

#[gpui_kit::test]
fn escape_cancels_rename_without_changes(cx: &mut TestAppContext) {
    let fixture = setup(cx, &["alpha.txt", "beta.txt"]);

    fixture.click_row(cx, 0);
    fixture.press(cx, "f2");
    fixture.type_text(cx, "other.txt");
    fixture.press(cx, "escape");
    fixture.settle(cx);
    assert_eq!(
        fixture.inline_edit_state(cx),
        serde_json::json!({"active": false, "error": null, "lastCommit": null})
    );
    assert!(fixture.root.join("alpha.txt").is_file());
    assert!(!fixture.root.join("other.txt").exists());
}

#[gpui_kit::test]
fn new_folder_creates_with_fallback_name_and_opens_the_editor(cx: &mut TestAppContext) {
    // The source locale's default folder name is "新建文件夹"; occupying it
    // forces the create onto the free fallback suffix.
    let fixture = setup(cx, &["alpha.txt", "新建文件夹"]);

    fixture.dispatch_new_folder(cx);
    fixture.settle(cx);
    let state = fixture.inline_edit_state(cx);
    assert_eq!(state["active"], serde_json::json!(true));
    assert!(
        fixture.root.join("新建文件夹 (2)").is_dir(),
        "the occupied default name picked the free suffix"
    );

    fixture.type_text(cx, "renamed folder");
    fixture.press(cx, "enter");
    fixture.settle(cx);
    assert_eq!(
        fixture.inline_edit_state(cx)["lastCommit"],
        serde_json::json!("createFolder")
    );
    assert!(fixture.root.join("renamed folder").is_dir());
    assert!(!fixture.root.join("新建文件夹 (2)").exists());
    assert!(
        fixture
            .list_names(cx)
            .contains(&"renamed folder".to_owned()),
        "the reloaded page shows the renamed folder"
    );
}

#[gpui_kit::test]
fn escape_after_create_keeps_the_default_named_entry(cx: &mut TestAppContext) {
    let fixture = setup(cx, &["alpha.txt"]);

    fixture.dispatch_new_folder(cx);
    fixture.settle(cx);
    assert_eq!(
        fixture.inline_edit_state(cx)["active"],
        serde_json::json!(true)
    );
    fixture.press(cx, "escape");
    fixture.settle(cx);
    assert_eq!(
        fixture.inline_edit_state(cx),
        serde_json::json!({"active": false, "error": null, "lastCommit": "createFolder"})
    );
    assert!(
        fixture.root.join("新建文件夹").is_dir(),
        "cancelling the naming keeps the created entry, as Explorer does"
    );
}

#[gpui_kit::test]
fn editing_keys_do_not_reach_the_list_selection(cx: &mut TestAppContext) {
    let fixture = setup(cx, &["alpha.txt", "beta.txt", "gamma.txt"]);

    fixture.click_row(cx, 0);
    fixture.press(cx, "f2");
    fixture.press(cx, "ctrl+a");
    fixture.press(cx, "down");
    fixture.settle(cx);
    let mut state = None;
    cx.update_window(fixture.window.into(), |_, _, cx| {
        state = Some(fixture.view.read(cx).probe_state());
    })
    .unwrap();
    let state = state.expect("state snapshot was captured");
    assert_eq!(state["inlineEdit"]["active"], serde_json::json!(true));
    assert_eq!(
        state["selection"]["rows"],
        serde_json::json!([0]),
        "select-all and arrows stay inside the editor while it is open"
    );
    assert_eq!(state["editing"], serde_json::json!(false));
    fixture.press(cx, "escape");
    fixture.settle(cx);
}

#[gpui_kit::test]
fn create_outside_the_loaded_window_does_not_lock_later_edits(cx: &mut TestAppContext) {
    let names: Vec<String> = (0..200).map(|index| format!("d{index:03}/")).collect();
    let occupants: Vec<&str> = names.iter().map(String::as_str).collect();
    let fixture = setup(cx, &occupants);

    fixture.dispatch_new_folder(cx);
    for _ in 0..4 {
        fixture.settle(cx);
    }
    assert!(
        fixture.root.join("新建文件夹").is_dir(),
        "the folder was created on disk"
    );
    assert_eq!(
        fixture.inline_edit_state(cx)["active"],
        serde_json::json!(false),
        "the editor does not open when the created row sits outside the loaded page"
    );

    fixture.click_row(cx, 0);
    fixture.press(cx, "f2");
    assert_eq!(
        fixture.inline_edit_state(cx)["active"],
        serde_json::json!(true),
        "the abandoned wait does not block a later rename"
    );
    fixture.press(cx, "escape");
    fixture.settle(cx);
}
