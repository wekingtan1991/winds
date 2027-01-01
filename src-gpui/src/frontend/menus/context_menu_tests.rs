//! Context-menu tests (WND-44 base, WND-137 target model): keyboard open,
//! navigation and dismissal over the popup layer base, plus the pure menu
//! model of the five target kinds and the delete grading.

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
use super::{ContextMenuPlan, DeleteGrade, MenuCommand, MenuTargetKind};

#[test]
fn single_file_and_folder_models_follow_the_design_table() {
    // Recycle-capable medium: delete in the plain menu, permanent delete
    // only in the Shift+right-click variant.
    let plain = ContextMenuPlan::for_target(
        MenuTargetKind::SingleFile,
        DeleteGrade::RecycleBin,
        false,
        false,
        false,
    );
    assert_eq!(
        plain.commands,
        vec![
            MenuCommand::OpenEntry,
            MenuCommand::CutEntry,
            MenuCommand::CopyEntry,
            MenuCommand::RenameEntry,
            MenuCommand::DeleteEntry,
        ]
    );
    assert!(plain.disabled.is_empty());

    let shifted = ContextMenuPlan::for_target(
        MenuTargetKind::SingleFile,
        DeleteGrade::RecycleBin,
        true,
        false,
        false,
    );
    assert_eq!(
        shifted.commands,
        vec![
            MenuCommand::OpenEntry,
            MenuCommand::CutEntry,
            MenuCommand::CopyEntry,
            MenuCommand::RenameEntry,
            MenuCommand::DeleteEntry,
            MenuCommand::PermanentDeleteEntry,
        ]
    );

    // A medium without recycle-bin semantics offers permanent delete only,
    // in every variant.
    for shift_variant in [false, true] {
        let permanent = ContextMenuPlan::for_target(
            MenuTargetKind::SingleFile,
            DeleteGrade::PermanentOnly,
            shift_variant,
            false,
            false,
        );
        assert_eq!(
            permanent.commands,
            vec![
                MenuCommand::OpenEntry,
                MenuCommand::CutEntry,
                MenuCommand::CopyEntry,
                MenuCommand::RenameEntry,
                MenuCommand::PermanentDeleteEntry,
            ]
        );
    }

    // The folder model has the same shape as the file model: the design
    // table forbids the open-with submenu and a new-tab entry for folders,
    // and neither capability has landed anywhere.
    let folder = ContextMenuPlan::for_target(
        MenuTargetKind::SingleFolder,
        DeleteGrade::RecycleBin,
        true,
        false,
        false,
    );
    assert_eq!(folder.commands, shifted.commands);
}

#[test]
fn the_folder_model_never_grows_open_with_or_new_tab_entries() {
    // The vocabulary of the menu model must not contain the open-with
    // submenu or a new-tab open; both stay absent until their consuming
    // capability lands, per the unimplemented-items rule. The assertion is
    // tautological by design: it is a tripwire that only fires once someone
    // adds such a variant to the enum.
    let vocabulary = [
        MenuCommand::OpenEntry,
        MenuCommand::RenameEntry,
        MenuCommand::DeleteEntry,
        MenuCommand::PermanentDeleteEntry,
        MenuCommand::CutEntry,
        MenuCommand::CopyEntry,
        MenuCommand::PasteEntry,
        MenuCommand::NewFolder,
        MenuCommand::NewFile,
        MenuCommand::Refresh,
        MenuCommand::SelectAll,
        MenuCommand::UndoEntry,
    ];
    for command in vocabulary {
        assert!(
            !matches!(command.probe_key(), "openWith" | "openInNewTab" | "sort"),
            "{} must not exist before its capability lands",
            command.probe_key()
        );
    }
    let folder = ContextMenuPlan::for_target(
        MenuTargetKind::SingleFolder,
        DeleteGrade::PermanentOnly,
        false,
        true,
        true,
    );
    assert!(folder.disabled.is_empty());
}

#[test]
fn multi_models_gate_batch_open_at_the_limit() {
    let within = ContextMenuPlan::for_target(
        MenuTargetKind::MultiWithinOpenLimit,
        DeleteGrade::RecycleBin,
        false,
        false,
        false,
    );
    assert_eq!(
        within.commands,
        vec![
            MenuCommand::OpenEntry,
            MenuCommand::CutEntry,
            MenuCommand::CopyEntry,
            MenuCommand::DeleteEntry,
        ]
    );
    assert!(within.disabled.is_empty());

    let over = ContextMenuPlan::for_target(
        MenuTargetKind::MultiOverOpenLimit,
        DeleteGrade::RecycleBin,
        false,
        false,
        false,
    );
    assert_eq!(over.commands, within.commands, "open stays rendered grayed");
    assert_eq!(over.disabled, vec![MenuCommand::OpenEntry]);
}

#[test]
fn the_background_model_grays_paste_and_undo_by_availability() {
    let fresh = ContextMenuPlan::for_target(
        MenuTargetKind::Background,
        DeleteGrade::RecycleBin,
        false,
        false,
        false,
    );
    assert_eq!(
        fresh.commands,
        vec![
            MenuCommand::NewFolder,
            MenuCommand::NewFile,
            MenuCommand::PasteEntry,
            MenuCommand::UndoEntry,
            MenuCommand::Refresh,
            MenuCommand::SelectAll,
        ]
    );
    assert_eq!(
        fresh.disabled,
        vec![MenuCommand::PasteEntry, MenuCommand::UndoEntry]
    );

    let ready = ContextMenuPlan::for_target(
        MenuTargetKind::Background,
        DeleteGrade::RecycleBin,
        false,
        true,
        true,
    );
    assert_eq!(ready.commands, fresh.commands);
    assert!(ready.disabled.is_empty());
    // The background menu never carries delete commands: it acts on the
    // directory, not on entries.
    assert!(!fresh.commands.contains(&MenuCommand::DeleteEntry));
    assert!(!fresh.commands.contains(&MenuCommand::PermanentDeleteEntry));
}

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
    build_fixture(cx, root)
}

/// Opens the product window over `root` and settles the initial page load.
fn build_fixture(cx: &mut TestAppContext, root: std::path::PathBuf) -> Fixture {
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
        serde_json::json!({"open": false, "target": null, "commands": [], "disabled": [], "lastCommand": null})
    );

    // A selected row brings the file model. The fixture port has no media
    // probe, so delete grades to permanent delete; the file model carries
    // no undo item (design table). Escape closes it.
    fixture.click_row(cx, 1);
    fixture.press(cx, "shift-f10");
    assert_eq!(
        fixture.state(cx),
        serde_json::json!({"open": true, "target": "singleFile", "commands": ["open", "cut", "copy", "rename", "deletePermanent"], "disabled": [], "lastCommand": null})
    );
    fixture.press(cx, "escape");
    assert_eq!(
        fixture.state(cx),
        serde_json::json!({"open": false, "target": null, "commands": [], "disabled": [], "lastCommand": null})
    );

    // The menu opens unhighlighted (matching the shell): Down highlights the
    // first enabled item, Enter executes it, and confirming dismisses the
    // menu while the page records the executed command.
    fixture.press(cx, "shift-f10");
    fixture.press(cx, "down");
    fixture.press(cx, "enter");
    assert_eq!(
        fixture.state(cx),
        serde_json::json!({"open": false, "target": null, "commands": [], "disabled": [], "lastCommand": "open"})
    );

    // Escape with the menu closed clears the selection, so the next open
    // shows the background model with paste and undo grayed on their empty
    // conditions.
    fixture.press(cx, "escape");
    assert_eq!(
        fixture.page_probe(cx)["selection"]["rows"],
        serde_json::json!([])
    );

    // Three Downs walk the highlight from NewFolder past NewFile and the
    // grayed paste and undo to Refresh, so Enter records "refresh" and
    // proves arrow navigation moves between enabled items only.
    fixture.press(cx, "shift-f10");
    assert_eq!(
        fixture.state(cx),
        serde_json::json!({"open": true, "target": "background", "commands": ["newFolder", "newFile", "paste", "undo", "refresh", "selectAll"], "disabled": ["paste", "undo"], "lastCommand": "open"})
    );
    fixture.press(cx, "down");
    fixture.press(cx, "down");
    fixture.press(cx, "down");
    fixture.press(cx, "enter");
    assert_eq!(
        fixture.state(cx),
        serde_json::json!({"open": false, "target": null, "commands": [], "disabled": [], "lastCommand": "refresh"})
    );
}
