//! Headless clipboard and paste wiring tests: copy and cut land in the
//! window clipboard with their source attribution, a paste into the browsed
//! directory transfers through the existing port, destination-name
//! conflicts take the keep-both auto-rename policy, and a cut keeps its
//! mark when the source entry vanished before the paste.

use std::path::Path;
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

const SUBDIR: &str = "目标";

struct Fixture {
    root: std::path::PathBuf,
    window: WindowHandle<Root>,
    view: Entity<ProductPage<EngineDirectoryPort>>,
}

impl Fixture {
    fn probe(&self, cx: &mut TestAppContext) -> serde_json::Value {
        let mut result = None;
        cx.update_window(self.window.into(), |_, _, cx| {
            result = Some(self.view.read(cx).probe_state());
        })
        .unwrap();
        result.expect("probe snapshot was captured")
    }

    fn enter_location_probe(&self, cx: &mut TestAppContext) -> Vec<String> {
        self.probe(cx)["listWindow"]["names"]
            .as_array()
            .expect("names sample is an array")
            .iter()
            .map(|name| name.as_str().expect("a name is a string").to_owned())
            .collect()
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

    /// Selects the directory row and enters it, so the paste lands in the
    /// browsed destination rather than the source directory.
    fn enter_subdirectory(&self, cx: &mut TestAppContext) {
        self.click_row(cx, 0);
        self.press(cx, "enter");
        self.settle(cx);
    }
}

fn setup(cx: &mut TestAppContext, files: &[&str]) -> Fixture {
    cx.update(gpui_kit::init);
    let root = std::env::temp_dir().join(format!(
        "winds-clipboard-paste-{}-{:?}",
        std::process::id(),
        std::thread::current().id()
    ));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(root.join(SUBDIR)).expect("create temp fixture directories");
    for name in files {
        std::fs::write(root.join(name), b"").expect("write temp fixture file");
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

fn file_text(path: &Path) -> Vec<u8> {
    std::fs::read(path).expect("read the produced file")
}

/// Copy through the menu, navigate into the subdirectory and paste through
/// the key chord: the product lands in the browsed directory and the source
/// stays in place; a copy paste keeps the clipboard for the next paste.
#[gpui_kit::test]
fn copy_then_navigate_and_paste_lands_in_the_browsed_directory(cx: &mut TestAppContext) {
    let fixture = setup(cx, &["a.txt"]);
    // Directories group first: row 0 is the subdirectory, row 1 the file.
    fixture.click_row(cx, 1);
    let probe = fixture.probe(cx);
    assert_eq!(probe["clipboard"]["count"], 0);

    cx.update_window(fixture.window.into(), |_, window, cx| {
        window.dispatch_action(Box::new(menus::MenuCopyEntry), cx);
        window.render_frame(cx);
    })
    .unwrap();
    let probe = fixture.probe(cx);
    assert_eq!(probe["clipboard"]["count"], 1);
    assert_eq!(probe["clipboard"]["cut"], false);
    assert!(probe["clipboard"]["canPaste"].as_bool().unwrap());

    fixture.enter_subdirectory(cx);
    fixture.press(cx, "ctrl-v");
    fixture.settle(cx);

    assert!(
        fixture.root.join(SUBDIR).join("a.txt").is_file(),
        "the copy landed in the browsed directory"
    );
    assert!(
        fixture.root.join("a.txt").is_file(),
        "the copy keeps the source in place"
    );
    let probe = fixture.probe(cx);
    assert_eq!(probe["paste"]["last"], "done");
    assert!(!probe["paste"]["busy"].as_bool().unwrap());
    assert_eq!(
        probe["undo"]["depth"], 0,
        "a copy product stays outside the undo stack"
    );
    assert_eq!(
        probe["clipboard"]["count"], 1,
        "a copy paste keeps the clipboard"
    );
    assert!(
        fixture
            .enter_location_probe(cx)
            .contains(&"a.txt".to_owned()),
        "the reload shows the pasted entry"
    );
}

/// A cut paste moves the entry, clears the clipboard on success and records
/// one undoable transaction for the whole run (ADR-0004).
#[gpui_kit::test]
fn cut_paste_moves_the_entry_and_clears_the_mark(cx: &mut TestAppContext) {
    let fixture = setup(cx, &["b.txt"]);
    fixture.click_row(cx, 1);
    fixture.press(cx, "ctrl-x");
    assert_eq!(fixture.probe(cx)["clipboard"]["cut"], true);

    fixture.enter_subdirectory(cx);
    fixture.press(cx, "ctrl-v");
    fixture.settle(cx);

    assert!(
        !fixture.root.join("b.txt").exists(),
        "the cut moved the entry out of the source directory"
    );
    assert!(
        fixture.root.join(SUBDIR).join("b.txt").is_file(),
        "the cut landed in the browsed directory"
    );
    let probe = fixture.probe(cx);
    assert_eq!(probe["paste"]["last"], "done");
    assert_eq!(
        probe["clipboard"]["count"], 0,
        "the successful cut clears the mark"
    );
    assert_eq!(probe["clipboard"]["canPaste"], false);
    assert_eq!(
        probe["undo"]["depth"], 1,
        "the move records one undoable transaction"
    );
}

/// A destination-name conflict takes the keep-both auto-rename policy: the
/// occupant keeps its name, the pasted entry takes the smallest free suffix,
/// and nothing is replaced.
#[gpui_kit::test]
fn a_paste_conflict_auto_renames_and_keeps_both_entries(cx: &mut TestAppContext) {
    let fixture = setup(cx, &["a.txt"]);
    std::fs::write(fixture.root.join(SUBDIR).join("a.txt"), b"occupant")
        .expect("write the occupant fixture file");
    std::fs::write(fixture.root.join("a.txt"), b"incoming")
        .expect("refresh the incoming fixture file");
    fixture.settle(cx);

    fixture.click_row(cx, 1);
    fixture.press(cx, "ctrl-x");
    fixture.enter_subdirectory(cx);
    fixture.press(cx, "ctrl-v");
    fixture.settle(cx);

    let occupant = file_text(&fixture.root.join(SUBDIR).join("a.txt"));
    let renamed = file_text(&fixture.root.join(SUBDIR).join("a (2).txt"));
    assert_eq!(occupant, b"occupant", "the occupant is never replaced");
    assert_eq!(
        renamed, b"incoming",
        "the pasted entry takes the free suffix"
    );
    let probe = fixture.probe(cx);
    assert_eq!(probe["paste"]["last"], "done");
    assert!(probe["opError"].is_null());
}

/// A source entry that vanished after the cut fails per entry inside the
/// batch report: the run surfaces the redacted reason and keeps the cut mark
/// so the move can be retried elsewhere.
#[gpui_kit::test]
fn a_vanished_source_entry_fails_the_paste_and_keeps_the_cut_mark(cx: &mut TestAppContext) {
    let fixture = setup(cx, &["gone.txt"]);
    fixture.click_row(cx, 1);
    fixture.press(cx, "ctrl-x");

    // The source entry disappears after the cut, like an external process
    // removing it before the paste runs.
    std::fs::remove_file(fixture.root.join("gone.txt")).expect("remove the source entry");

    fixture.enter_subdirectory(cx);
    fixture.press(cx, "ctrl-v");
    fixture.settle(cx);

    let probe = fixture.probe(cx);
    assert_eq!(probe["paste"]["last"], "partial");
    assert!(
        !probe["opError"].is_null(),
        "the failure carries its redacted reason"
    );
    assert_eq!(
        probe["clipboard"]["count"], 1,
        "a failed cut paste keeps the mark"
    );
    assert_eq!(probe["clipboard"]["cut"], true);
    assert_eq!(
        probe["undo"]["depth"], 0,
        "nothing was transferred, so nothing is undoable"
    );
}

/// Paste without clipboard content is a calm no-op.
#[gpui_kit::test]
fn paste_without_clipboard_content_is_a_no_op(cx: &mut TestAppContext) {
    let fixture = setup(cx, &["a.txt"]);
    fixture.press(cx, "ctrl-v");
    fixture.settle(cx);
    let probe = fixture.probe(cx);
    assert!(probe["paste"]["last"].is_null());
    assert_eq!(probe["clipboard"]["count"], 0);
    assert!(probe["opError"].is_null());
    assert!(fixture.root.join("a.txt").is_file());
}
