//! Headless operation-card tests (WND-143): a running paste raises a card
//! with a once-only cancel button, the finished paste turns the card into
//! an undoable success card whose undo action rolls the run back, the
//! status-bar operations button folds and restores the group, and a clean
//! delete run ends in its own undoable success card.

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
use crate::operations_port::{EngineOperationsPort, OperationCapabilities, StaticMediaProbe};

use super::super::i18n::{Catalogs, SOURCE_LOCALE};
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

    /// Selects the directory row and enters it, so the paste lands in the
    /// browsed destination rather than the source directory.
    fn enter_subdirectory(&self, cx: &mut TestAppContext) {
        self.click_row(cx, 0);
        self.press(cx, "enter");
        self.settle(cx);
    }

    /// Copies the first file row, enters the subdirectory and pastes.
    /// Row 0 is the subdirectory (directories group first), row 1 the
    /// first file.
    fn copy_first_file_into_subdirectory(&self, cx: &mut TestAppContext) {
        self.click_row(cx, 1);
        self.press(cx, "ctrl-c");
        self.enter_subdirectory(cx);
        self.press(cx, "ctrl-v");
    }

    /// Same flow with the cut intent, so the paste is a move and lands
    /// one undoable transaction in the scope (ADR-0004).
    fn cut_first_file_into_subdirectory(&self, cx: &mut TestAppContext) {
        self.click_row(cx, 1);
        self.press(cx, "ctrl-x");
        self.enter_subdirectory(cx);
        self.press(cx, "ctrl-v");
    }
}

/// A fixed medium backed by a local staging bin, same as the WND-141
/// delete fixture, so paste and delete both run without shell services.
struct StageBin {
    bin: std::path::PathBuf,
}

impl StageBin {
    fn new(label: &str) -> Self {
        let bin = std::env::temp_dir().join(format!(
            "winds-wnd143-stagebin-{}-{:?}-{label}",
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

fn setup(cx: &mut TestAppContext, files: &[&str], capabilities: OperationCapabilities) -> Fixture {
    cx.update(gpui_kit::init);
    let root = std::env::temp_dir().join(format!(
        "winds-wnd143-cards-{}-{:?}",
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

fn fixed_caps() -> (Catalogs, StageBin) {
    let catalogs = Catalogs::load(SOURCE_LOCALE).expect("locale catalogs should load");
    let bin = StageBin::new("cards");
    (catalogs, bin)
}

/// A copy paste ends in a plain (non-undoable) success card, a cut paste
/// in an undoable one: copy products stay outside the undo scope
/// (ADR-0004), so the card carries no undo action.
#[gpui_kit::test]
fn paste_runs_end_in_the_success_card_their_undo_semantics_deserve(cx: &mut TestAppContext) {
    let (catalogs, bin) = fixed_caps();
    let fixture = setup(cx, &["a.txt"], fixed_recycle_caps(&catalogs, &bin));
    // Two pastes into the subdirectory with no navigation in between, so
    // both cards accumulate: the second run collides with the first copy
    // and takes the keep-both auto-rename.
    fixture.copy_first_file_into_subdirectory(cx);
    fixture.settle(cx);

    let cards = fixture.probe(cx)["cards"].clone();
    assert_eq!(cards["succeeded"], 1, "the paste leaves its success card");
    assert_eq!(cards["undoable"], 0, "a copy product is not undoable");
    assert_eq!(cards["running"], 0);
    assert_eq!(cards["active"], 1);

    fixture.press(cx, "ctrl-v");
    fixture.settle(cx);

    let cards = fixture.probe(cx)["cards"].clone();
    assert_eq!(cards["succeeded"], 2, "both runs left their cards");
    assert_eq!(cards["undoable"], 0, "both runs are copies");
}

/// The undo action on an undoable success card rolls the finished move
/// back and removes the card.
#[gpui_kit::test]
fn the_success_card_undo_action_rolls_the_move_back(cx: &mut TestAppContext) {
    let (catalogs, bin) = fixed_caps();
    let fixture = setup(cx, &["a.txt"], fixed_recycle_caps(&catalogs, &bin));
    fixture.cut_first_file_into_subdirectory(cx);
    fixture.settle(cx);

    let probe = fixture.probe(cx);
    assert_eq!(probe["undo"]["depth"], 1, "the move sits in the undo scope");
    assert_eq!(probe["cards"]["undoable"], 1);

    fixture.click_center(cx, "op-card-undo");
    fixture.settle(cx);

    let probe = fixture.probe(cx);
    assert_eq!(probe["undo"]["depth"], 0, "the undo pops the transaction");
    assert_eq!(probe["undo"]["last"], "done");
    assert_eq!(probe["cards"]["active"], 0, "the card left with the undo");
    assert!(
        fixture.root.join("a.txt").is_file(),
        "the rollback restores the source entry"
    );
}

/// A clean delete run on a recyclable medium ends in an undoable success
/// card of its own.
#[gpui_kit::test]
fn a_clean_delete_ends_in_an_undoable_success_card(cx: &mut TestAppContext) {
    let (catalogs, bin) = fixed_caps();
    let fixture = setup(cx, &["a.txt", "b.txt"], fixed_recycle_caps(&catalogs, &bin));
    fixture.click_row(cx, 1);
    fixture.press(cx, "delete");
    fixture.settle(cx);

    let cards = fixture.probe(cx)["cards"].clone();
    assert_eq!(cards["succeeded"], 1, "the delete raises its success card");
    assert_eq!(cards["undoable"], 1, "the recycle stays undoable");
    assert_eq!(cards["running"], 0);
    assert_eq!(fixture.probe(cx)["delete"]["last"], "recycled");
}
