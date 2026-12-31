//! Headless delete and undo wiring tests (WND-141): the medium policy
//! routes a plain delete to the recycle bin, a refused medium raises the
//! strong confirm behind Shift+Delete, and one undo rolls the whole delete
//! run back through the injected recycle capability (the fixed-medium wiring
//! uses a local staging bin; the real shell path keeps its own
//! availability-guarded coverage in `platform/recycle.rs`).

use std::path::Path;
use std::rc::Rc;
use std::sync::Arc;

use gpui_kit::base::Root;
use gpui_kit::test::TestWindowExt;
use gpui_kit::{AppContext, Entity, TestAppContext, Window, WindowHandle, px, size};
use winds_app::usecases::directory_navigation::DirectoryNavigation;
use winds_core::listing::ListingEngine;
use winds_core::operations::{MediaKind, RecycleBinSink};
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

    fn list_names(&self, cx: &mut TestAppContext) -> Vec<String> {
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

    fn dispatch_undo(&self, cx: &mut TestAppContext) {
        cx.update_window(self.window.into(), |_, window, cx| {
            window.dispatch_action(Box::new(menus::MenuUndoEntry), cx);
            window.render_frame(cx);
        })
        .unwrap();
    }
}

fn setup(cx: &mut TestAppContext, files: &[&str], capabilities: OperationCapabilities) -> Fixture {
    cx.update(gpui_kit::init);
    let root = std::env::temp_dir().join(format!(
        "winds-wnd141-delete-{}-{:?}",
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
        capabilities,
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

/// Every entry counts as removable and only the purge sink is injected:
/// plain deletes are refused as irreversible and the gate can purge.
fn removable_caps() -> OperationCapabilities {
    OperationCapabilities {
        media: Some(Arc::new(StaticMediaProbe(MediaKind::Removable))),
        recycle_sink: Some(Arc::new(PurgeOnlySink)),
        recycle_restore: no_recycle_restore(),
        overwrite_stage: None,
        conflict_names: ConflictNameTemplate::new(""),
        no_replace_rename: None,
    }
}

/// A fixed medium backed by a local staging bin instead of the shell recycle
/// bin: plain deletes move entries into the bin folder and undo restores them
/// through the same object, independent of whether the host shell can recycle
/// (CI runners may not have a usable recycle bin; the real shell path keeps its
/// own availability-guarded coverage in `platform/recycle.rs`).
struct StageBin {
    bin: std::path::PathBuf,
}

impl StageBin {
    fn new(label: &str) -> Self {
        let bin = std::env::temp_dir().join(format!(
            "winds-wnd141-stagebin-{}-{:?}-{label}",
            std::process::id(),
            std::thread::current().id()
        ));
        let _ = std::fs::remove_dir_all(&bin);
        std::fs::create_dir_all(&bin).expect("create staging bin directory");
        Self { bin }
    }
}

impl RecycleBinSink for StageBin {
    fn recycle(&self, path: &Path) -> Result<winds_core::undo::RecycleEntry, std::io::Error> {
        let stored = self.bin.join(path.file_name().ok_or_else(|| {
            std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                "a relative entry is expected",
            )
        })?);
        std::fs::rename(path, &stored)?;
        Ok(winds_core::undo::RecycleEntry::new(
            stored.to_string_lossy().as_ref(),
        ))
    }

    fn purge(&self, path: &Path) -> Result<(), std::io::Error> {
        match std::fs::symlink_metadata(path) {
            Ok(metadata) if metadata.is_dir() => std::fs::remove_dir_all(path),
            Ok(_) => std::fs::remove_file(path),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(error) => Err(error),
        }
    }
}

impl winds_core::undo::RecycleBin for StageBin {
    fn restore(
        &self,
        entry: &winds_core::undo::RecycleEntry,
        target: &Path,
    ) -> Result<(), winds_core::undo::UndoError> {
        let stored = std::path::PathBuf::from(entry.token());
        if std::fs::symlink_metadata(&stored).is_err() {
            return Err(winds_core::undo::UndoError::EntryUnavailable {
                context: winds_core::diagnostics::DiagnosticContext::with_path(
                    "restore_staged_entry",
                    &stored,
                ),
            });
        }
        if std::fs::symlink_metadata(target).is_ok() {
            return Err(winds_core::undo::UndoError::Conflict {
                context: winds_core::diagnostics::DiagnosticContext::with_path(
                    "restore_staged_entry",
                    target,
                ),
            });
        }
        std::fs::rename(&stored, target).map_err(|source| {
            winds_core::undo::UndoError::RollbackFailed {
                context: winds_core::diagnostics::DiagnosticContext::with_path(
                    "restore_staged_entry",
                    target,
                ),
                source,
            }
        })
    }
}

fn fixed_recycle_caps(catalogs: &Catalogs, bin: &StageBin) -> OperationCapabilities {
    OperationCapabilities {
        media: Some(Arc::new(StaticMediaProbe(MediaKind::Fixed))),
        recycle_sink: Some(Arc::new(StageBin {
            bin: bin.bin.clone(),
        })),
        recycle_restore: Arc::new(StageBin {
            bin: bin.bin.clone(),
        }),
        overwrite_stage: None,
        conflict_names: ConflictNameTemplate::new(
            catalogs.resolve("undo.conflict_recovery_name", &[]),
        ),
        no_replace_rename: Some(crate::platform::rollback::no_replace_renamer()),
    }
}

#[gpui_kit::test]
fn shift_delete_gates_a_no_recycle_medium_and_deny_keeps_the_entry(cx: &mut TestAppContext) {
    let fixture = setup(cx, &["a.txt", "b.txt"], removable_caps());
    fixture.click_row(cx, 0);
    fixture.press(cx, "shift-delete");
    fixture.settle(cx);
    let state = fixture.probe(cx)["confirm"].clone();
    assert!(
        state["open"].as_bool().expect("open is a bool"),
        "the refused medium raises the strong confirm"
    );
    assert_eq!(state["count"], 1);

    // Escape is a safe deny: nothing leaves the disk and no delete run was
    // started, so no delete outcome is recorded.
    fixture.press(cx, "escape");
    fixture.settle(cx);
    assert!(
        fixture.root.join("a.txt").is_file(),
        "a deny deletes nothing"
    );
    let probe = fixture.probe(cx);
    assert!(
        probe["delete"]["last"].is_null(),
        "no run ran under the gate"
    );
    assert_eq!(probe["delete"]["pending"], 0, "the deny drops the targets");
    assert_eq!(probe["undo"]["depth"], 0);
    assert!(
        fixture.list_names(cx).contains(&"a.txt".to_owned()),
        "the reload keeps the denied entry"
    );
}

#[gpui_kit::test]
fn shift_delete_allow_purges_the_entry_permanently(cx: &mut TestAppContext) {
    let fixture = setup(cx, &["a.txt", "b.txt"], removable_caps());
    fixture.click_row(cx, 0);
    fixture.press(cx, "shift-delete");
    fixture.settle(cx);

    fixture.click_center(cx, "confirm-danger");
    fixture.settle(cx);
    assert!(
        !fixture.root.join("a.txt").exists(),
        "the allow purges the entry from the disk"
    );
    let probe = fixture.probe(cx);
    assert_eq!(probe["delete"]["last"], "permanent");
    assert_eq!(
        probe["undo"]["depth"], 0,
        "a purge never records undo state"
    );
    assert!(
        !fixture.list_names(cx).contains(&"a.txt".to_owned()),
        "the reload shows the purge"
    );
}

/// The plain delete on a fixed medium recycles through the injected bin and
/// undo restores the entry from the same bin (ADR-0004).
#[gpui_kit::test]
fn plain_delete_recycles_on_fixed_media_and_undo_restores(cx: &mut TestAppContext) {
    let catalogs = Catalogs::load(SOURCE_LOCALE).expect("locale catalogs should load");
    let stage_bin = StageBin::new("fixed-delete");
    let fixture = setup(
        cx,
        &["a.txt", "b.txt"],
        fixed_recycle_caps(&catalogs, &stage_bin),
    );
    let stage_dir = stage_bin.bin.clone();
    fixture.click_row(cx, 0);
    fixture.press(cx, "delete");
    fixture.settle(cx);

    assert!(
        !fixture.root.join("a.txt").exists(),
        "the recycled entry leaves its directory"
    );
    let probe = fixture.probe(cx);
    assert_eq!(probe["delete"]["last"], "recycled");
    assert_eq!(
        probe["undo"]["depth"], 1,
        "the recycle delete records an undoable transaction"
    );

    fixture.dispatch_undo(cx);
    fixture.settle(cx);
    assert!(
        fixture.root.join("a.txt").is_file(),
        "undo restores the recycled entry"
    );
    let probe = fixture.probe(cx);
    assert_eq!(probe["undo"]["last"], "done");
    assert_eq!(probe["undo"]["depth"], 0, "the rollback consumed the step");
    assert!(probe["opError"].is_null(), "the rollback reports no error");
    assert!(
        fixture.list_names(cx).contains(&"a.txt".to_owned()),
        "the reload shows the restored entry"
    );
    let _ = std::fs::remove_dir_all(&stage_dir);
}

/// An undo with an empty scope is a calm no-op, not an error.
#[gpui_kit::test]
fn undo_with_an_empty_scope_reports_empty(cx: &mut TestAppContext) {
    let fixture = setup(cx, &["a.txt"], removable_caps());
    fixture.dispatch_undo(cx);
    fixture.settle(cx);
    let probe = fixture.probe(cx);
    assert_eq!(probe["undo"]["last"], "empty");
    assert_eq!(probe["undo"]["depth"], 0);
    assert!(probe["opError"].is_null(), "an empty scope is not an error");
    assert!(fixture.root.join("a.txt").is_file());
}
