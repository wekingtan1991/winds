//! Headless strong-confirm tests (WND-138): the permanent-delete gate
//! opens with focus on cancel, blocks background keys while modal, keeps
//! Tab inside, and returns allow only from the danger button.
//!
//! The fixture injects a removable medium (WND-141): the plain delete of
//! such an entry is refused by the medium policy and raises the gate, which
//! is exactly the WND-138 flow. A fixed-medium entry recycles directly
//! without a gate and is covered by the delete/undo wiring tests.

use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;

use gpui_kit::base::Root;
use gpui_kit::test::TestWindowExt;
use gpui_kit::{AppContext, Entity, TestAppContext, Window, WindowHandle, px, size};
use winds_app::usecases::directory_navigation::DirectoryNavigation;
use winds_core::listing::ListingEngine;
use winds_core::operations::MediaKind;
use winds_core::undo::ConflictNameTemplate;

use crate::directory_port::EngineDirectoryPort;
use crate::operations_port::{
    EngineOperationsPort, OperationCapabilities, PurgeOnlySink, StaticMediaProbe,
    no_recycle_restore,
};

use super::super::i18n::{Catalogs, SOURCE_LOCALE};
use super::super::menus;
use super::super::pages::ProductPage;
use super::super::test_control::execute_action;
use super::super::test_control::input::{TestAction, TestButton};
use super::super::theme::{Fonts, load_palette};

pub(super) struct Fixture {
    pub(super) root: PathBuf,
    pub(super) window: WindowHandle<Root>,
    pub(super) view: Entity<ProductPage<EngineDirectoryPort>>,
}

impl Fixture {
    fn confirm_state(&self, cx: &mut TestAppContext) -> serde_json::Value {
        let mut result = None;
        cx.update_window(self.window.into(), |_, _, cx| {
            result = Some(self.view.read(cx).probe_state()["confirm"].clone());
        })
        .unwrap();
        result.expect("confirm snapshot was captured")
    }

    pub(super) fn probe(&self, cx: &mut TestAppContext) -> serde_json::Value {
        let mut result = None;
        cx.update_window(self.window.into(), |_, _, cx| {
            result = Some(self.view.read(cx).probe_state());
        })
        .unwrap();
        result.expect("probe snapshot was captured")
    }

    pub(super) fn render(&self, cx: &mut TestAppContext) {
        cx.update_window(self.window.into(), |_, window, cx| {
            window.render_frame(cx);
        })
        .unwrap();
    }

    pub(super) fn settle(&self, cx: &mut TestAppContext) {
        for _ in 0..4 {
            self.render(cx);
            cx.run_until_parked();
            self.render(cx);
        }
    }

    pub(super) fn click_row(&self, cx: &mut TestAppContext, row: usize) {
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

    fn dispatch_delete(&self, cx: &mut TestAppContext) {
        cx.update_window(self.window.into(), |_, window, cx| {
            window.dispatch_action(Box::new(menus::MenuDeleteEntry), cx);
            window.render_frame(cx);
        })
        .unwrap();
    }

    pub(super) fn press(&self, cx: &mut TestAppContext, chord: &str) {
        cx.update_window(self.window.into(), |_, window, cx| {
            window.press(chord, cx);
            window.render_frame(cx);
        })
        .unwrap();
    }

    pub(super) fn click_center(&self, cx: &mut TestAppContext, id: &'static str) {
        cx.update_window(self.window.into(), |_, window, cx| {
            window.render_frame(cx);
            let center = window.find(id).bounds().center();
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
}

pub(super) fn setup(cx: &mut TestAppContext, files: &[&str]) -> Fixture {
    cx.update(gpui_kit::init);
    let root = std::env::temp_dir().join(format!(
        "winds-wnd138-confirm-{}-{:?}",
        std::process::id(),
        std::thread::current().id()
    ));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).expect("create temp fixture root");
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

    let operations_port = EngineOperationsPort::with_capabilities(
        Arc::clone(&engine),
        cx.background_executor.clone(),
        OperationCapabilities {
            // Every entry classifies as removable, so a plain delete is
            // refused as irreversible and raises the gate under test; the
            // purge sink executes the confirmed deletion.
            media: Some(Arc::new(StaticMediaProbe(MediaKind::Removable))),
            recycle_sink: Some(Arc::new(PurgeOnlySink)),
            recycle_restore: no_recycle_restore(),
            overwrite_stage: None,
            conflict_names: ConflictNameTemplate::new(""),
            no_replace_rename: None,
        },
    );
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

/// Opens the gate on the first row and returns the selected row's name.
fn open_gate_on_first_row(cx: &mut TestAppContext, fixture: &Fixture) -> String {
    fixture.click_row(cx, 0);
    fixture.dispatch_delete(cx);
    fixture.settle(cx);
    let state = fixture.confirm_state(cx);
    assert!(state["open"].as_bool().expect("open is a bool"));
    state["preview"].as_array().expect("preview is an array")[0]
        .as_str()
        .expect("a preview name is a string")
        .to_owned()
}

#[gpui_kit::test]
fn delete_opens_the_strong_confirm_with_focus_on_cancel(cx: &mut TestAppContext) {
    let fixture = setup(cx, &["a.txt", "b.txt", "c.txt", "d.txt", "e.txt"]);
    let name = open_gate_on_first_row(cx, &fixture);

    let state = fixture.confirm_state(cx);
    assert_eq!(state["count"], 1);
    assert_eq!(
        state["preview"],
        serde_json::json!([name.as_str()]),
        "the preview lists the selected entry"
    );
    assert_eq!(state["title"], "永久删除项目");
    assert_eq!(
        state["dangerLabel"], "永久删除 1 个项目",
        "the danger button label carries the count"
    );
    assert!(
        state["decision"].is_null(),
        "no decision before the user acts"
    );

    // Initial keyboard focus sits on the safe cancel button, and the page
    // state stays readable while the modal is open.
    fixture.render(cx);
    cx.update_window(fixture.window.into(), |_, window, _| {
        assert_eq!(
            window.find("confirm-cancel").focused(),
            Some(true),
            "initial focus rests on cancel"
        );
        assert!(window.find("confirm-danger").visible());
        assert!(window.find("confirm-description").visible());
        assert!(window.find(("confirm-entry", 0usize)).visible());
    })
    .unwrap();
}

#[gpui_kit::test]
fn modal_blocks_background_keys_and_keeps_tab_inside(cx: &mut TestAppContext) {
    let fixture = setup(cx, &["a.txt", "b.txt", "c.txt"]);
    fixture.click_row(cx, 0);
    let selected_before = fixture.probe(cx)["selection"]["rows"].clone();
    fixture.dispatch_delete(cx);
    fixture.settle(cx);

    // Background chords do not reach the page while the modal is open.
    fixture.press(cx, "ctrl-l");
    assert_eq!(
        fixture.probe(cx)["editing"],
        false,
        "the address bar shortcut does not fire under the mask"
    );
    fixture.press(cx, "ctrl+a");
    assert_eq!(
        fixture.probe(cx)["selection"]["rows"],
        selected_before,
        "select-all does not reach the list under the mask"
    );
    // Direction keys stay behind the mask too.
    fixture.press(cx, "down");
    fixture.press(cx, "up");
    assert_eq!(
        fixture.probe(cx)["selection"]["rows"],
        selected_before,
        "arrow keys do not move the list selection under the mask"
    );

    // Tab cycles inside the dialog only.
    fixture.press(cx, "tab");
    fixture.render(cx);
    cx.update_window(fixture.window.into(), |_, window, _| {
        let cancel = window.find("confirm-cancel").focused();
        let danger = window.find("confirm-danger").focused();
        assert_ne!(
            cancel,
            Some(true),
            "tab moved focus away from the cancel button"
        );
        assert!(
            danger == Some(true)
                || window
                    .try_find("close")
                    .is_some_and(|c| c.focused() == Some(true)),
            "tab stays on a dialog control: cancel={cancel:?} danger={danger:?}"
        );
    })
    .unwrap();
    fixture.press(cx, "tab");
    fixture.press(cx, "tab");
    fixture.render(cx);
    cx.update_window(fixture.window.into(), |_, window, _| {
        let inside = ["confirm-cancel", "confirm-danger", "close"]
            .iter()
            .any(|id| {
                window
                    .try_find(*id)
                    .is_some_and(|c| c.focused() == Some(true))
            });
        assert!(inside, "tab keeps cycling inside the dialog");
    })
    .unwrap();
}

#[gpui_kit::test]
fn escape_and_cancel_return_deny(cx: &mut TestAppContext) {
    let fixture = setup(cx, &["a.txt", "b.txt"]);
    let name = open_gate_on_first_row(cx, &fixture);

    // Escape is a safe cancel: deny, close, focus back to the page.
    fixture.press(cx, "escape");
    fixture.settle(cx);
    let state = fixture.confirm_state(cx);
    assert!(!state["open"].as_bool().expect("open is a bool"));
    assert_eq!(state["lastDecision"], "deny");
    assert!(state["dangerLabel"].is_null());
    assert!(
        fixture.probe(cx)["listWindow"]["names"]
            .as_array()
            .expect("names is an array")
            .contains(&serde_json::json!(name)),
        "a deny never initiates the deletion"
    );

    // The page receives keys again: the address shortcut fires.
    fixture.press(cx, "ctrl-l");
    assert!(
        fixture.probe(cx)["editing"]
            .as_bool()
            .expect("editing is a bool")
    );
    fixture.press(cx, "escape");

    // The cancel button denies the same way.
    fixture.dispatch_delete(cx);
    fixture.settle(cx);
    assert!(
        fixture.confirm_state(cx)["open"]
            .as_bool()
            .expect("open is a bool")
    );
    fixture.click_center(cx, "confirm-cancel");
    fixture.settle(cx);
    let state = fixture.confirm_state(cx);
    assert!(!state["open"].as_bool().expect("open is a bool"));
    assert_eq!(state["lastDecision"], "deny");
}

#[gpui_kit::test]
fn danger_allow_executes_the_confirmed_permanent_delete(cx: &mut TestAppContext) {
    let fixture = setup(cx, &["a.txt", "b.txt"]);
    let name = open_gate_on_first_row(cx, &fixture);

    fixture.click_center(cx, "confirm-danger");
    fixture.settle(cx);
    let state = fixture.confirm_state(cx);
    assert!(!state["open"].as_bool().expect("open is a bool"));
    assert_eq!(state["lastDecision"], "allow");
    // The allow decision executes the pending deletion: the entry leaves
    // the disk without an undoable transaction, and the reload reflects it.
    assert!(
        !fixture.root.join(&name).exists(),
        "the confirmed entry is permanently deleted"
    );
    let probe = fixture.probe(cx);
    assert_eq!(probe["delete"]["last"], "permanent");
    assert_eq!(probe["undo"]["depth"], 0, "a permanent delete never undoes");
    let names = probe["listWindow"]["names"]
        .as_array()
        .expect("names is an array")
        .iter()
        .map(|value| value.as_str().expect("a name is a string"))
        .collect::<Vec<_>>();
    assert!(
        !names.contains(&name.as_str()),
        "the reload shows the deletion"
    );
    assert!(names.contains(&"b.txt"), "the untouched entry stays");
}

#[gpui_kit::test]
fn close_button_is_a_safe_cancel(cx: &mut TestAppContext) {
    let fixture = setup(cx, &["a.txt", "b.txt"]);
    open_gate_on_first_row(cx, &fixture);

    // The header close button dispatches the dialog's Cancel action, so it
    // must record the same safe deny as Escape and the cancel button.
    fixture.click_center(cx, "close");
    fixture.settle(cx);
    let state = fixture.confirm_state(cx);
    assert!(!state["open"].as_bool().expect("open is a bool"));
    assert_eq!(state["lastDecision"], "deny");
    assert!(state["decision"].is_null() || state["decision"] == "deny");
}
