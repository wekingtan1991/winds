//! Headless operation-summary wiring tests (WND-133): a partial paste lands
//! in the status-bar slot without a modal, a zero-success paste raises the
//! notice whose details action expands the panel, detail rows locate entries
//! in the loaded window without stealing list focus, the panel's Esc and Tab
//! stay inside the panel, and retry re-runs the failed sources.

use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;

use gpui_kit::base::Root;
use gpui_kit::test::TestWindowExt;
use gpui_kit::{AppContext, Entity, TestAppContext, Window, WindowHandle, px, size};
use winds_app::usecases::directory_navigation::DirectoryNavigation;
use winds_core::contract::{EntryId, EntryRow};
use winds_core::diagnostics::MessageKey;
use winds_core::listing::ListingEngine;

use crate::directory_port::EngineDirectoryPort;
use crate::operations_port::EngineOperationsPort;

use super::super::i18n::{Catalogs, SOURCE_LOCALE};
use super::super::menus;
use super::super::pages::ProductPage;
use super::super::summary;
use super::super::test_control::execute_action;
use super::super::test_control::input::{TestAction, TestButton};
use super::super::theme::{Fonts, load_palette};

const SRC: &str = "来源";
const DST: &str = "目标";

struct Fixture {
    root: PathBuf,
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

    fn summary(&self, cx: &mut TestAppContext) -> serde_json::Value {
        self.probe(cx)["summary"].clone()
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

    fn wait_for(&self, cx: &mut TestAppContext, done: impl Fn(&serde_json::Value) -> bool) {
        for _ in 0..30 {
            self.settle(cx);
            if done(&self.probe(cx)) {
                return;
            }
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

    fn click_center(&self, cx: &mut TestAppContext, id: &'static str) {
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

    fn click_summary_row(&self, cx: &mut TestAppContext, row: usize) {
        cx.update_window(self.window.into(), |_, window, cx| {
            window.render_frame(cx);
            let center = window.find(("summary-row", row)).bounds().center();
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

    fn dispatch(&self, cx: &mut TestAppContext, action: Box<dyn gpui_kit::Action>) {
        cx.update_window(self.window.into(), |_, window, cx| {
            window.dispatch_action(action, cx);
            window.render_frame(cx);
        })
        .unwrap();
    }

    fn focused(&self, cx: &mut TestAppContext, id: &'static str) -> Option<bool> {
        let mut focused = None;
        cx.update_window(self.window.into(), |_, window, _| {
            focused = window.find(id).focused();
        })
        .unwrap();
        focused
    }

    /// Enters the source directory, stages a copy of every source file and
    /// physically removes `vanished` of them before pasting into the target
    /// directory. The missing sources make the paste fail per entry.
    fn paste_with_missing_sources(&self, cx: &mut TestAppContext, vanished: usize) {
        // Directories group first: row 0 is 来源, row 1 is 目标.
        self.click_row(cx, 0);
        self.press(cx, "enter");
        self.settle(cx);
        self.press(cx, "ctrl-a");
        self.dispatch(cx, Box::new(menus::MenuCopyEntry));
        self.settle(cx);
        for name in ["a.txt", "b.txt", "c.txt"].iter().take(vanished) {
            std::fs::remove_file(self.root.join(SRC).join(name)).expect("remove source");
        }
        self.press(cx, "alt-up");
        self.settle(cx);
        self.click_row(cx, 1);
        self.press(cx, "enter");
        self.settle(cx);
        self.dispatch(cx, Box::new(menus::MenuPasteEntry));
        self.wait_for(cx, |probe| probe["summary"]["present"] == true);
    }

    /// Installs a summary whose failed row carries an id from the loaded
    /// page window, so the row-click locator can be tested in isolation from
    /// a real batch failure (whose source ids belong to another directory).
    fn install_locatable_summary(&self, cx: &mut TestAppContext) -> EntryId {
        let id = cx
            .update_window(self.window.into(), |_, window, cx| {
                let id = self
                    .view
                    .read(cx)
                    .window
                    .rows()
                    .iter()
                    .find_map(|row| match row {
                        EntryRow::Data(entry) => Some(entry.id.clone()),
                        _ => None,
                    })
                    .expect("a data row in the loaded window");
                let summary = summary::OperationSummary {
                    severity: summary::SummarySeverity::Error,
                    undo_degraded: false,
                    cancelled: false,
                    completed_count: 1,
                    restored_count: 0,
                    failed: vec![summary::SummaryRow {
                        entry_id: Some(id.clone()),
                        name: Some("a.txt".to_owned()),
                        reason: Some(MessageKey::OPERATIONS_COPY_FAILED),
                    }],
                    skipped: Vec::new(),
                    conflicts: Vec::new(),
                    undo_skipped: Vec::new(),
                    retry: None,
                    opens_notice: false,
                    whole_reason: None,
                };
                self.view.update(cx, |page, cx| {
                    page.install_summary(summary, window, cx);
                });
                window.render_frame(cx);
                self.view.update(cx, |page, cx| {
                    page.expand_summary_panel(window, cx);
                });
                window.render_frame(cx);
                id
            })
            .unwrap();
        self.wait_for(cx, |probe| probe["summary"]["open"] == true);
        id
    }
}

fn setup(cx: &mut TestAppContext) -> Fixture {
    cx.update(gpui_kit::init);
    let root = std::env::temp_dir().join(format!(
        "winds-wnd133-summary-{}-{:?}",
        std::process::id(),
        std::thread::current().id()
    ));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(root.join(SRC)).expect("create source fixture directory");
    std::fs::create_dir_all(root.join(DST)).expect("create target fixture directory");
    for name in ["a.txt", "b.txt", "c.txt"] {
        std::fs::write(root.join(SRC).join(name), b"content").expect("write source fixture");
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
fn a_partial_paste_lands_in_the_slot_without_a_notice(cx: &mut TestAppContext) {
    let fixture = setup(cx);
    fixture.paste_with_missing_sources(cx, 1);

    let state = fixture.summary(cx);
    assert_eq!(state["present"], true, "a partial run installs a summary");
    assert_eq!(state["severity"], "error");
    assert_eq!(state["failed"], 1);
    assert_eq!(state["partialCount"], 1);
    assert_eq!(
        state["notice"]["open"], false,
        "partial success has no modal"
    );
    assert_eq!(state["reminder"], true);
    assert!(
        state["rows"]
            .as_array()
            .expect("rows is an array")
            .contains(&serde_json::json!("a.txt"))
    );

    fixture.click_center(cx, "summary-toggle");
    fixture.settle(cx);
    let state = fixture.summary(cx);
    assert_eq!(state["open"], true, "the slot expands the detail panel");
    assert_eq!(fixture.focused(cx, "summary-retry"), Some(true));
}

#[gpui_kit::test]
fn a_zero_success_paste_opens_the_notice_and_view_details_expands_the_panel(
    cx: &mut TestAppContext,
) {
    let fixture = setup(cx);
    fixture.paste_with_missing_sources(cx, 3);

    let state = fixture.summary(cx);
    assert_eq!(state["present"], true);
    assert_eq!(
        state["notice"]["open"], true,
        "a wholesale failure opens notice"
    );
    assert_eq!(state["open"], false);

    fixture.click_center(cx, "notice-view");
    fixture.settle(cx);
    let state = fixture.summary(cx);
    assert_eq!(state["notice"]["open"], false);
    assert_eq!(state["notice"]["lastDecision"], "viewDetails");
    assert_eq!(state["open"], true, "view details expands the panel");
    assert_eq!(
        fixture.focused(cx, "summary-retry"),
        Some(true),
        "the panel focuses the retry action when one is available"
    );
    assert_eq!(fixture.focused(cx, "summary-close"), Some(false));
}

#[gpui_kit::test]
fn clicking_a_detail_row_selects_it_without_focusing_the_list(cx: &mut TestAppContext) {
    let fixture = setup(cx);
    let id = fixture.install_locatable_summary(cx);
    assert_eq!(fixture.summary(cx)["open"], true);

    fixture.click_summary_row(cx, 0);
    fixture.settle(cx);
    let state = fixture.probe(cx);
    let expected_row = cx
        .update_window(fixture.window.into(), |_, _, cx| {
            fixture.view.read(cx).row_of_entry(&id)
        })
        .unwrap()
        .expect("the row is still in the loaded window");
    assert_eq!(
        state["selection"]["focusedRow"], expected_row,
        "the detail row selects the matching list row"
    );
    assert!(
        state["selection"]["rows"]
            .as_array()
            .expect("selected rows is an array")
            .contains(&serde_json::json!(expected_row))
    );
    assert_eq!(state["summary"]["open"], true, "the panel stays open");
    assert_eq!(
        fixture.focused(cx, "summary-close"),
        Some(true),
        "keyboard focus stays in the panel and never enters the list"
    );
}

#[gpui_kit::test]
fn escape_closes_the_panel_and_returns_focus_to_the_slot(cx: &mut TestAppContext) {
    let fixture = setup(cx);
    fixture.paste_with_missing_sources(cx, 1);
    fixture.click_center(cx, "summary-toggle");
    fixture.settle(cx);
    assert_eq!(fixture.summary(cx)["open"], true);

    fixture.press(cx, "escape");
    fixture.settle(cx);
    assert_eq!(fixture.summary(cx)["open"], false);
    assert_eq!(fixture.focused(cx, "summary-toggle"), Some(true));
}

#[gpui_kit::test]
fn tab_cycles_between_the_panels_actions(cx: &mut TestAppContext) {
    let fixture = setup(cx);
    fixture.paste_with_missing_sources(cx, 1);
    fixture.click_center(cx, "summary-toggle");
    fixture.settle(cx);
    assert_eq!(fixture.focused(cx, "summary-retry"), Some(true));

    fixture.press(cx, "tab");
    fixture.settle(cx);
    assert_eq!(fixture.focused(cx, "summary-close"), Some(true));

    fixture.press(cx, "tab");
    fixture.settle(cx);
    assert_eq!(fixture.focused(cx, "summary-retry"), Some(true));
}

#[gpui_kit::test]
fn retry_replaces_the_failed_summary(cx: &mut TestAppContext) {
    let fixture = setup(cx);
    fixture.paste_with_missing_sources(cx, 1);
    fixture.click_center(cx, "summary-toggle");
    fixture.settle(cx);
    assert_eq!(fixture.summary(cx)["failed"], 1);

    // Restore the missing source so the failed-source retry now succeeds.
    std::fs::write(fixture.root.join(SRC).join("a.txt"), b"content")
        .expect("restore the failed source");
    fixture.click_center(cx, "summary-retry");
    fixture.wait_for(cx, |probe| probe["summary"]["present"] == false);

    let state = fixture.summary(cx);
    assert_eq!(
        state["present"], false,
        "the successful retry clears the slot"
    );
    assert_eq!(state["open"], false);
    assert_eq!(fixture.probe(cx)["cards"]["succeeded"], 1);
}
