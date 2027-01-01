//! Behavioral specifications for the undo transaction engine (ADR-0004).
//!
//! Every test drives the engine against real temporary directories; the
//! recycle-bin capability is a filesystem-backed test implementation so the
//! restore path performs real moves instead of synthetic assertions.

use std::error::Error as _;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

use tempfile::tempdir;
use winds_core::contract::{EntryId, EntryIdIssuer, EntryName, RootId};
use winds_core::diagnostics::{DiagnosedError, DiagnosticContext, MessageKey};
use winds_core::undo::{
    ConflictNameTemplate, NoReplaceRename, OverwriteStaging, RecordOutcome, RecycleBin,
    RecycleEntry, Transaction, TransactionCompletion, UNDO_SCOPE_DEPTH, UndoContext, UndoError,
    UndoOperation, UndoOutcome, UndoScope, UndoStep, UndoStepBudget,
};

fn test_id(ordinal: u64) -> EntryId {
    EntryIdIssuer::new().issue_degraded(&RootId("fixture".to_owned()), 0, ordinal)
}

/// Filesystem-backed stand-in for the host recycle-bin capability: deleted
/// entries are moved into a real bin directory and restored by moving back.
struct TempRecycleBin {
    bin_dir: PathBuf,
}

impl TempRecycleBin {
    fn new(bin_dir: &Path) -> Self {
        fs::create_dir_all(bin_dir).expect("create bin directory");
        Self {
            bin_dir: bin_dir.to_path_buf(),
        }
    }

    fn send_to_bin(&self, path: &Path, token: &str) -> RecycleEntry {
        fs::rename(path, self.bin_dir.join(token)).expect("move into recycle bin");
        RecycleEntry::new(token)
    }

    fn purge(&self, token: &str) {
        let stored = self.bin_dir.join(token);
        if stored.is_dir() {
            fs::remove_dir_all(&stored).expect("purge bin directory");
        } else {
            fs::remove_file(&stored).expect("purge bin file");
        }
    }

    fn is_empty(&self) -> bool {
        fs::read_dir(&self.bin_dir)
            .expect("read bin directory")
            .next()
            .is_none()
    }
}

impl RecycleBin for TempRecycleBin {
    fn restore(&self, entry: &RecycleEntry, target: &Path) -> Result<(), UndoError> {
        let stored = self.bin_dir.join(entry.token());
        if fs::symlink_metadata(&stored).is_err() {
            return Err(UndoError::EntryUnavailable {
                context: DiagnosticContext::with_path("restore_recycle_entry", target),
            });
        }
        // Non-replacing restore: an occupant that appeared after the engine's
        // pre-check is never overwritten.
        if fs::symlink_metadata(target).is_ok() {
            return Err(UndoError::Conflict {
                context: DiagnosticContext::with_path("restore_recycle_entry", target),
            });
        }
        fs::rename(&stored, target).map_err(|source| UndoError::RollbackFailed {
            context: DiagnosticContext::with_path("restore_recycle_entry", target),
            source,
        })
    }
}

/// Filesystem-backed stand-in for the host atomic no-replace rename: it checks
/// the destination and performs a real move only while it stays free.
struct TempNoReplaceRename;

impl NoReplaceRename for TempNoReplaceRename {
    fn rename_no_replace(&self, from: &Path, to: &Path) -> io::Result<()> {
        // A case-only rename targets the same entry on Windows.
        if !from.as_os_str().eq_ignore_ascii_case(to.as_os_str())
            && fs::symlink_metadata(to).is_ok()
        {
            return Err(io::Error::from(io::ErrorKind::AlreadyExists));
        }
        match fs::rename(from, to) {
            Ok(()) => Ok(()),
            Err(error) if error.raw_os_error() == Some(17) => {
                let mut reader = fs::File::open(from)?;
                let mut target = fs::OpenOptions::new()
                    .write(true)
                    .create_new(true)
                    .open(to)?;
                let result = io::copy(&mut reader, &mut target)
                    .and_then(|_| fs::remove_file(from))
                    .map(|_| ());
                if result.is_err() {
                    let _ = fs::remove_file(to);
                }
                result
            }
            Err(error) => Err(error),
        }
    }
}

/// Simulates an external occupant landing between the engine's target
/// pre-check and the no-replace rename call; later calls perform real moves.
struct LateOccupantRename {
    occupant: PathBuf,
    contents: &'static str,
    injected: AtomicBool,
}

impl NoReplaceRename for LateOccupantRename {
    fn rename_no_replace(&self, from: &Path, to: &Path) -> io::Result<()> {
        if !self.injected.swap(true, Ordering::SeqCst) {
            fs::write(&self.occupant, self.contents)?;
            return Err(io::Error::from(io::ErrorKind::AlreadyExists));
        }
        TempNoReplaceRename.rename_no_replace(from, to)
    }
}

/// Simulates an external occupant landing between the engine's target
/// pre-check and the recycle-bin restore call; later calls restore really.
struct LateOccupantRecycleBin {
    bin_dir: PathBuf,
    occupant: PathBuf,
    contents: &'static str,
    injected: AtomicBool,
}

impl RecycleBin for LateOccupantRecycleBin {
    fn restore(&self, entry: &RecycleEntry, target: &Path) -> Result<(), UndoError> {
        if !self.injected.swap(true, Ordering::SeqCst) {
            fs::write(&self.occupant, self.contents).map_err(|source| {
                UndoError::RollbackFailed {
                    context: DiagnosticContext::with_path("restore_recycle_entry", target),
                    source,
                }
            })?;
            return Err(UndoError::Conflict {
                context: DiagnosticContext::with_path("restore_recycle_entry", target),
            });
        }
        let stored = self.bin_dir.join(entry.token());
        if fs::symlink_metadata(target).is_ok() {
            return Err(UndoError::Conflict {
                context: DiagnosticContext::with_path("restore_recycle_entry", target),
            });
        }
        fs::rename(&stored, target).map_err(|source| UndoError::RollbackFailed {
            context: DiagnosticContext::with_path("restore_recycle_entry", target),
            source,
        })
    }
}

/// Builds a rollback context with the real-I/O no-replace rename stand-in.
fn context<'a>(bin: &'a dyn RecycleBin, template: &'a ConflictNameTemplate) -> UndoContext<'a> {
    UndoContext::new(bin, template).with_no_replace_rename(&TempNoReplaceRename)
}

/// Reads `undo.conflict_recovery_name` from a locale catalog without pulling a
/// JSON dependency into the test crate.
fn locale_template(locale: &str) -> ConflictNameTemplate {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../locales")
        .join(locale)
        .join("ui.json");
    let text = fs::read_to_string(&path).expect("locale catalog is readable");
    let key = "\"undo.conflict_recovery_name\"";
    let key_start = text.find(key).expect("conflict recovery name key exists");
    let after_key = &text[key_start + key.len()..];
    let colon = after_key.find(':').expect("key has a value");
    let quoted = after_key[colon + 1..].trim_start();
    let body = quoted
        .strip_prefix('"')
        .expect("conflict recovery name is a string");
    ConflictNameTemplate::new(parse_json_string(body))
}

fn parse_json_string(rest: &str) -> String {
    let mut out = String::new();
    let mut chars = rest.chars();
    while let Some(ch) = chars.next() {
        match ch {
            '"' => break,
            '\\' => match chars.next() {
                Some('"') => out.push('"'),
                Some('\\') => out.push('\\'),
                Some('n') => out.push('\n'),
                Some(other) => out.push(other),
                None => break,
            },
            other => out.push(other),
        }
    }
    out
}

struct RejectingBudget;

impl UndoStepBudget for RejectingBudget {
    fn admits(&self, _transaction: &Transaction) -> bool {
        false
    }
}

struct RecordingStaging {
    released: Arc<Mutex<Vec<UndoOperation>>>,
}

impl OverwriteStaging for RecordingStaging {
    fn release(&mut self, transaction: &Transaction) {
        self.released
            .lock()
            .expect("staging released record lock")
            .push(transaction.operation());
    }
}

/// Rollback is real blocking I/O that the host schedules on a background
/// executor (ADR-0007), so the scope, the rollback context, and the outcome
/// handed back to the host must all be transferable across threads.
#[test]
fn undo_scope_context_and_outcome_are_send() {
    fn assert_send<T: Send>() {}
    assert_send::<UndoScope>();
    assert_send::<UndoContext<'_>>();
    assert_send::<UndoOutcome>();
}

#[test]
fn undoing_a_recycle_bin_delete_restores_the_entry_at_its_original_path() {
    let dir = tempdir().expect("temporary directory");
    let bin = TempRecycleBin::new(&dir.path().join("bin"));
    let original = dir.path().join("报告.txt");
    fs::write(&original, "原始内容").expect("create file");
    let id = test_id(1);
    let recycle = bin.send_to_bin(&original, "token-1");
    assert!(!original.exists());

    let mut scope = UndoScope::new();
    let transaction = Transaction::complete(
        UndoOperation::Delete,
        vec![UndoStep::deleted(id.clone(), &original, recycle)],
    );
    assert_eq!(scope.push(transaction), RecordOutcome::Recorded);

    let template = locale_template("zh-CN");
    let context = context(&bin, &template);
    let outcome = scope.undo(&context).expect("undo runs");

    assert_eq!(outcome.operation(), UndoOperation::Delete);
    assert_eq!(outcome.source_completion(), TransactionCompletion::Complete);
    assert_eq!(outcome.rolled_back(), &[id]);
    assert!(outcome.skipped().is_empty());
    assert!(outcome.conflict_renames().is_empty());
    assert_eq!(
        fs::read_to_string(&original).expect("file restored at original path"),
        "原始内容"
    );
    assert!(bin.is_empty());
    assert_eq!(scope.depth(), 0);
}

#[test]
fn undoing_a_delete_conflict_renames_the_restored_entry_and_keeps_the_new_file() {
    let dir = tempdir().expect("temporary directory");
    let bin = TempRecycleBin::new(&dir.path().join("bin"));
    let original = dir.path().join("report.txt");
    fs::write(&original, "旧内容").expect("create old file");
    let id = test_id(2);
    let recycle = bin.send_to_bin(&original, "token-2");
    fs::write(&original, "新内容").expect("create replacement file");

    let mut scope = UndoScope::new();
    scope.push(Transaction::complete(
        UndoOperation::Delete,
        vec![UndoStep::deleted(id.clone(), &original, recycle)],
    ));
    let template = locale_template("zh-CN");
    let outcome = scope.undo(&context(&bin, &template)).expect("undo runs");

    assert_eq!(outcome.rolled_back(), std::slice::from_ref(&id));
    assert!(outcome.skipped().is_empty());
    assert_eq!(outcome.conflict_renames().len(), 1);
    let renamed = &outcome.conflict_renames()[0];
    assert_eq!(renamed.entry_id, id);
    assert_eq!(renamed.name.as_str(), "report (冲突恢复).txt");
    assert_eq!(
        fs::read_to_string(&original).expect("replacement file stays"),
        "新内容"
    );
    assert_eq!(
        fs::read_to_string(dir.path().join("report (冲突恢复).txt"))
            .expect("restored file uses conflict recovery name"),
        "旧内容"
    );
}

#[test]
fn undoing_a_deleted_folder_conflict_keeps_the_replacement_folder() {
    let dir = tempdir().expect("temporary directory");
    let bin = TempRecycleBin::new(&dir.path().join("bin"));
    let original = dir.path().join("资料");
    fs::create_dir(&original).expect("create folder");
    fs::write(original.join("inside.txt"), "内容").expect("create nested file");
    let id = test_id(3);
    let recycle = bin.send_to_bin(&original, "token-3");
    fs::create_dir(&original).expect("create replacement folder");

    let mut scope = UndoScope::new();
    scope.push(Transaction::complete(
        UndoOperation::Delete,
        vec![UndoStep::deleted(id, &original, recycle)],
    ));
    let template = locale_template("zh-CN");
    let outcome = scope.undo(&context(&bin, &template)).expect("undo runs");

    assert!(outcome.skipped().is_empty());
    assert_eq!(outcome.conflict_renames().len(), 1);
    assert_eq!(
        outcome.conflict_renames()[0].name.as_str(),
        "资料 (冲突恢复)"
    );
    assert!(original.is_dir());
    assert!(
        fs::read_dir(&original)
            .expect("read replacement folder")
            .next()
            .is_none(),
        "the replacement folder must not be touched"
    );
    assert_eq!(
        fs::read_to_string(dir.path().join("资料 (冲突恢复)").join("inside.txt"))
            .expect("restored folder keeps content"),
        "内容"
    );
}

#[test]
fn undoing_a_move_returns_the_entry_to_its_source_directory() {
    let dir = tempdir().expect("temporary directory");
    let bin = TempRecycleBin::new(&dir.path().join("bin"));
    let source_dir = dir.path().join("来源");
    let target_dir = dir.path().join("目标");
    fs::create_dir_all(&source_dir).expect("create source directory");
    fs::create_dir_all(&target_dir).expect("create target directory");
    let from = source_dir.join("数据.bin");
    let to = target_dir.join("数据.bin");
    fs::write(&from, "payload").expect("create source file");
    fs::rename(&from, &to).expect("move file");
    let id = test_id(4);

    let mut scope = UndoScope::new();
    scope.push(Transaction::complete(
        UndoOperation::Move,
        vec![UndoStep::moved(id.clone(), &from, &to)],
    ));
    let template = locale_template("zh-CN");
    let outcome = scope.undo(&context(&bin, &template)).expect("undo runs");

    assert_eq!(outcome.rolled_back(), &[id]);
    assert_eq!(
        fs::read_to_string(&from).expect("file moved back"),
        "payload"
    );
    assert!(!to.exists());
}

#[test]
fn undoing_a_move_into_an_occupied_source_uses_the_conflict_recovery_name() {
    let dir = tempdir().expect("temporary directory");
    let bin = TempRecycleBin::new(&dir.path().join("bin"));
    let source_dir = dir.path().join("src");
    let target_dir = dir.path().join("dst");
    fs::create_dir_all(&source_dir).expect("create source directory");
    fs::create_dir_all(&target_dir).expect("create target directory");
    let from = source_dir.join("notes.md");
    let to = target_dir.join("notes.md");
    fs::write(&from, "moved").expect("create source file");
    fs::rename(&from, &to).expect("move file");
    fs::write(&from, "new occupant").expect("occupy source path");
    let id = test_id(5);

    let mut scope = UndoScope::new();
    scope.push(Transaction::complete(
        UndoOperation::Move,
        vec![UndoStep::moved(id.clone(), &from, &to)],
    ));
    let template = locale_template("zh-CN");
    let outcome = scope.undo(&context(&bin, &template)).expect("undo runs");

    assert_eq!(outcome.rolled_back(), std::slice::from_ref(&id));
    assert_eq!(outcome.conflict_renames().len(), 1);
    assert_eq!(outcome.conflict_renames()[0].entry_id, id);
    assert_eq!(
        outcome.conflict_renames()[0].name.as_str(),
        "notes (冲突恢复).md"
    );
    assert_eq!(
        fs::read_to_string(&from).expect("occupant stays"),
        "new occupant"
    );
    assert!(!to.exists());
    assert_eq!(
        fs::read_to_string(source_dir.join("notes (冲突恢复).md")).expect("moved file restored"),
        "moved"
    );
}

#[test]
fn undoing_a_rename_restores_the_original_name() {
    let dir = tempdir().expect("temporary directory");
    let bin = TempRecycleBin::new(&dir.path().join("bin"));
    let from = dir.path().join("草稿.txt");
    let to = dir.path().join("定稿.txt");
    fs::write(&from, "text").expect("create file");
    fs::rename(&from, &to).expect("rename file");
    let id = test_id(6);

    let mut scope = UndoScope::new();
    scope.push(Transaction::complete(
        UndoOperation::Rename,
        vec![UndoStep::renamed(id.clone(), &from, &to)],
    ));
    let template = locale_template("zh-CN");
    let outcome = scope.undo(&context(&bin, &template)).expect("undo runs");

    assert_eq!(outcome.rolled_back(), &[id]);
    assert!(outcome.conflict_renames().is_empty());
    assert_eq!(fs::read_to_string(&from).expect("renamed back"), "text");
    assert!(!to.exists());
}

#[test]
fn undoing_a_rename_back_into_an_occupied_name_uses_the_conflict_recovery_name() {
    let dir = tempdir().expect("temporary directory");
    let bin = TempRecycleBin::new(&dir.path().join("bin"));
    let from = dir.path().join("a.txt");
    let to = dir.path().join("b.txt");
    fs::write(&from, "renamed").expect("create file");
    fs::rename(&from, &to).expect("rename file");
    fs::write(&from, "occupant").expect("occupy original name");
    let id = test_id(7);

    let mut scope = UndoScope::new();
    scope.push(Transaction::complete(
        UndoOperation::Rename,
        vec![UndoStep::renamed(id.clone(), &from, &to)],
    ));
    let template = locale_template("zh-CN");
    let outcome = scope.undo(&context(&bin, &template)).expect("undo runs");

    assert_eq!(outcome.conflict_renames().len(), 1);
    assert_eq!(
        outcome.conflict_renames()[0].name.as_str(),
        "a (冲突恢复).txt"
    );
    assert_eq!(
        fs::read_to_string(&from).expect("occupant stays"),
        "occupant"
    );
    assert!(!to.exists());
    assert_eq!(
        fs::read_to_string(dir.path().join("a (冲突恢复).txt")).expect("renamed file restored"),
        "renamed"
    );
}

#[test]
fn undoing_a_created_folder_removes_it() {
    let dir = tempdir().expect("temporary directory");
    let bin = TempRecycleBin::new(&dir.path().join("bin"));
    let folder = dir.path().join("新建文件夹");
    fs::create_dir(&folder).expect("create folder");
    let id = test_id(8);

    let mut scope = UndoScope::new();
    scope.push(Transaction::complete(
        UndoOperation::CreateFolder,
        vec![UndoStep::created_folder(id.clone(), &folder)],
    ));
    let template = locale_template("zh-CN");
    let outcome = scope.undo(&context(&bin, &template)).expect("undo runs");

    assert_eq!(outcome.rolled_back(), &[id]);
    assert!(!folder.exists());
}

#[test]
fn undoing_a_created_folder_skips_when_it_now_contains_new_entries() {
    let dir = tempdir().expect("temporary directory");
    let bin = TempRecycleBin::new(&dir.path().join("bin"));
    let folder = dir.path().join("新建文件夹");
    fs::create_dir(&folder).expect("create folder");
    fs::write(folder.join("user-file.txt"), "keep me").expect("user adds a file");
    let id = test_id(9);

    let mut scope = UndoScope::new();
    scope.push(Transaction::complete(
        UndoOperation::CreateFolder,
        vec![UndoStep::created_folder(id.clone(), &folder)],
    ));
    let template = locale_template("zh-CN");
    let outcome = scope.undo(&context(&bin, &template)).expect("undo runs");

    assert!(outcome.rolled_back().is_empty());
    assert_eq!(outcome.skipped().len(), 1);
    let skipped = &outcome.skipped()[0];
    assert_eq!(skipped.entry_id, id);
    assert_eq!(skipped.reason(), MessageKey::UNDO_DIRECTORY_NOT_EMPTY);
    assert_eq!(
        skipped.error().diagnostic_context().path.as_deref(),
        Some(folder.as_path())
    );
    assert!(skipped.error().source().is_some());
    assert!(!format!("{}", skipped.error()).contains("新建文件夹"));
    assert!(folder.is_dir());
    assert_eq!(
        fs::read_to_string(folder.join("user-file.txt")).expect("user file kept"),
        "keep me"
    );
}

#[test]
fn undoing_a_created_folder_that_is_gone_is_skipped_as_unavailable() {
    let dir = tempdir().expect("temporary directory");
    let bin = TempRecycleBin::new(&dir.path().join("bin"));
    let folder = dir.path().join("已消失");
    let id = test_id(10);

    let mut scope = UndoScope::new();
    scope.push(Transaction::complete(
        UndoOperation::CreateFolder,
        vec![UndoStep::created_folder(id.clone(), &folder)],
    ));
    let template = locale_template("zh-CN");
    let outcome = scope.undo(&context(&bin, &template)).expect("undo runs");

    assert!(outcome.rolled_back().is_empty());
    assert_eq!(outcome.skipped().len(), 1);
    let skipped = &outcome.skipped()[0];
    assert_eq!(skipped.entry_id, id);
    assert_eq!(skipped.reason(), MessageKey::UNDO_ENTRY_UNAVAILABLE);
    assert_eq!(
        skipped.error().diagnostic_context().path.as_deref(),
        Some(folder.as_path())
    );
}

#[test]
fn undo_skips_a_restore_when_both_the_original_and_recovery_names_are_occupied() {
    let dir = tempdir().expect("temporary directory");
    let bin = TempRecycleBin::new(&dir.path().join("bin"));
    let original = dir.path().join("report.txt");
    fs::write(&original, "旧内容").expect("create old file");
    let id = test_id(13);
    let recycle = bin.send_to_bin(&original, "token-13");
    fs::write(&original, "占位一").expect("occupy original path");
    let recovery = dir.path().join("report (冲突恢复).txt");
    fs::write(&recovery, "占位二").expect("occupy recovery path");

    let mut scope = UndoScope::new();
    scope.push(Transaction::complete(
        UndoOperation::Delete,
        vec![UndoStep::deleted(id.clone(), &original, recycle)],
    ));
    let template = locale_template("zh-CN");
    let outcome = scope.undo(&context(&bin, &template)).expect("undo runs");

    assert!(outcome.rolled_back().is_empty());
    assert!(outcome.conflict_renames().is_empty());
    assert_eq!(outcome.skipped().len(), 1);
    let skipped = &outcome.skipped()[0];
    assert_eq!(skipped.entry_id, id);
    assert_eq!(skipped.reason(), MessageKey::UNDO_TARGET_OCCUPIED);
    assert_eq!(
        skipped.error().diagnostic_context().path.as_deref(),
        Some(recovery.as_path())
    );
    assert_eq!(
        fs::read_to_string(&original).expect("original kept"),
        "占位一"
    );
    assert_eq!(
        fs::read_to_string(&recovery).expect("recovery kept"),
        "占位二"
    );
    assert!(!bin.is_empty(), "the recycle-bin entry stays available");
}

#[test]
fn undoing_a_move_skips_when_the_moved_entry_is_no_longer_at_the_destination() {
    let dir = tempdir().expect("temporary directory");
    let bin = TempRecycleBin::new(&dir.path().join("bin"));
    let from = dir.path().join("source.txt");
    let to = dir.path().join("moved.txt");
    fs::write(&from, "payload").expect("create file");
    fs::rename(&from, &to).expect("move file");
    fs::remove_file(&to).expect("entry disappears afterwards");
    let id = test_id(14);

    let mut scope = UndoScope::new();
    scope.push(Transaction::complete(
        UndoOperation::Move,
        vec![UndoStep::moved(id.clone(), &from, &to)],
    ));
    let template = locale_template("zh-CN");
    let outcome = scope.undo(&context(&bin, &template)).expect("undo runs");

    assert!(outcome.rolled_back().is_empty());
    assert_eq!(outcome.skipped().len(), 1);
    let skipped = &outcome.skipped()[0];
    assert_eq!(skipped.entry_id, id);
    assert_eq!(skipped.reason(), MessageKey::UNDO_ENTRY_UNAVAILABLE);
    assert_eq!(
        skipped.error().diagnostic_context().path.as_deref(),
        Some(to.as_path())
    );
    assert!(!from.exists());
}

#[test]
fn a_transaction_without_successful_steps_is_not_recorded() {
    let mut scope = UndoScope::new();
    let empty = Transaction::complete(UndoOperation::Delete, Vec::new());
    assert_eq!(scope.push(empty), RecordOutcome::Empty);
    assert_eq!(scope.depth(), 0);
    assert!(scope.is_empty());
}

#[test]
fn undo_summarizes_entries_missing_from_the_recycle_bin_and_restores_the_rest() {
    let dir = tempdir().expect("temporary directory");
    let bin = TempRecycleBin::new(&dir.path().join("bin"));
    let first = dir.path().join("first.txt");
    let second = dir.path().join("second.txt");
    fs::write(&first, "first").expect("create first file");
    fs::write(&second, "second").expect("create second file");
    let first_id = test_id(11);
    let second_id = test_id(12);
    let first_recycle = bin.send_to_bin(&first, "token-11");
    let second_recycle = bin.send_to_bin(&second, "token-12");
    bin.purge("token-12");

    let mut scope = UndoScope::new();
    scope.push(Transaction::complete(
        UndoOperation::Delete,
        vec![
            UndoStep::deleted(first_id.clone(), &first, first_recycle),
            UndoStep::deleted(second_id.clone(), &second, second_recycle),
        ],
    ));
    let template = locale_template("zh-CN");
    let outcome = scope.undo(&context(&bin, &template)).expect("undo runs");

    assert_eq!(outcome.rolled_back(), &[first_id]);
    assert_eq!(outcome.skipped().len(), 1);
    let skipped = &outcome.skipped()[0];
    assert_eq!(skipped.entry_id, second_id);
    assert_eq!(skipped.reason(), MessageKey::UNDO_ENTRY_UNAVAILABLE);
    assert_eq!(
        skipped.error().diagnostic_context().path.as_deref(),
        Some(second.as_path())
    );
    assert!(!format!("{}", skipped.error()).contains("second.txt"));
    assert_eq!(fs::read_to_string(&first).expect("first restored"), "first");
    assert!(!second.exists());
}

#[test]
fn partial_batch_rolls_back_every_successful_entry_and_leaves_the_failed_one_untouched() {
    let dir = tempdir().expect("temporary directory");
    let bin = TempRecycleBin::new(&dir.path().join("bin"));
    let files_dir = dir.path().join("batch");
    fs::create_dir_all(&files_dir).expect("create batch directory");

    let mut steps = Vec::new();
    let mut expected = Vec::new();
    for ordinal in 0..100u64 {
        let path = files_dir.join(format!("item-{ordinal:03}.txt"));
        fs::write(&path, format!("payload-{ordinal}")).expect("create batch file");
        if ordinal == 49 {
            // The 50th item fails before it reaches the recycle bin.
            continue;
        }
        let recycle = bin.send_to_bin(&path, &format!("token-{ordinal:03}"));
        steps.push(UndoStep::deleted(test_id(ordinal), &path, recycle));
        expected.push(ordinal);
    }
    assert_eq!(steps.len(), 99);

    let mut scope = UndoScope::new();
    let transaction = Transaction::partial(UndoOperation::Delete, steps);
    assert_eq!(scope.push(transaction), RecordOutcome::Recorded);
    let template = locale_template("zh-CN");
    let outcome = scope.undo(&context(&bin, &template)).expect("undo runs");

    assert_eq!(outcome.operation(), UndoOperation::Delete);
    assert_eq!(outcome.source_completion(), TransactionCompletion::Partial);
    assert_eq!(outcome.rolled_back().len(), 99);
    assert!(outcome.skipped().is_empty());
    assert!(outcome.conflict_renames().is_empty());
    assert_eq!(expected.len(), 99);
    for ordinal in 0..100u64 {
        let path = files_dir.join(format!("item-{ordinal:03}.txt"));
        assert_eq!(
            fs::read_to_string(&path).expect("every entry present after undo"),
            format!("payload-{ordinal}"),
        );
    }
    assert!(bin.is_empty());
}

#[test]
fn rollback_unwinds_dependent_steps_in_reverse_order() {
    let dir = tempdir().expect("temporary directory");
    let bin = TempRecycleBin::new(&dir.path().join("bin"));
    let outer = dir.path().join("outer");
    let inner = outer.join("inner");
    fs::create_dir(&outer).expect("create outer folder");
    fs::create_dir(&inner).expect("create inner folder");
    let outer_id = test_id(20);
    let inner_id = test_id(21);

    let mut scope = UndoScope::new();
    scope.push(Transaction::complete(
        UndoOperation::CreateFolder,
        vec![
            UndoStep::created_folder(outer_id.clone(), &outer),
            UndoStep::created_folder(inner_id.clone(), &inner),
        ],
    ));
    let template = locale_template("zh-CN");
    let outcome = scope.undo(&context(&bin, &template)).expect("undo runs");

    assert_eq!(outcome.rolled_back(), &[inner_id, outer_id]);
    assert!(outcome.skipped().is_empty());
    assert!(!outer.exists());
    assert!(!inner.exists());
}

#[test]
fn scope_keeps_twenty_steps_and_drops_the_oldest() {
    let dir = tempdir().expect("temporary directory");
    let bin = TempRecycleBin::new(&dir.path().join("bin"));
    let mut scope = UndoScope::new();
    assert_eq!(UNDO_SCOPE_DEPTH, 20);

    for ordinal in 0..21u64 {
        let from = dir.path().join(format!("before-{ordinal:02}.txt"));
        let to = dir.path().join(format!("after-{ordinal:02}.txt"));
        fs::write(&from, format!("step-{ordinal}")).expect("create file");
        fs::rename(&from, &to).expect("rename file");
        let transaction = Transaction::complete(
            UndoOperation::Rename,
            vec![UndoStep::renamed(test_id(ordinal), &from, &to)],
        );
        assert_eq!(scope.push(transaction), RecordOutcome::Recorded);
        assert!(scope.depth() <= UNDO_SCOPE_DEPTH);
    }
    assert_eq!(scope.depth(), UNDO_SCOPE_DEPTH);

    let template = locale_template("zh-CN");
    let context = context(&bin, &template);
    for _ in 0..UNDO_SCOPE_DEPTH {
        let outcome = scope.undo(&context).expect("step to undo");
        assert!(outcome.skipped().is_empty());
    }
    assert!(scope.undo(&context).is_none());
    assert_eq!(scope.depth(), 0);

    // The evicted first step stays reverted; the remaining twenty are undone.
    assert!(!dir.path().join("before-00.txt").exists());
    assert!(dir.path().join("after-00.txt").exists());
    for ordinal in 1..21u64 {
        assert!(
            dir.path().join(format!("before-{ordinal:02}.txt")).exists(),
            "step {ordinal} must be undone"
        );
        assert!(!dir.path().join(format!("after-{ordinal:02}.txt")).exists());
    }
}

#[test]
fn per_window_scopes_are_independent_and_dropping_a_scope_discards_its_stack() {
    let dir = tempdir().expect("temporary directory");
    let bin = TempRecycleBin::new(&dir.path().join("bin"));
    let template = locale_template("zh-CN");

    let first_from = dir.path().join("first-a.txt");
    let first_to = dir.path().join("first-b.txt");
    fs::write(&first_from, "first").expect("create file");
    fs::rename(&first_from, &first_to).expect("rename file");
    let second_from = dir.path().join("second-a.txt");
    let second_to = dir.path().join("second-b.txt");
    fs::write(&second_from, "second").expect("create file");
    fs::rename(&second_from, &second_to).expect("rename file");

    let mut window_one = UndoScope::new();
    let mut window_two = UndoScope::new();
    window_one.push(Transaction::complete(
        UndoOperation::Rename,
        vec![UndoStep::renamed(test_id(30), &first_from, &first_to)],
    ));
    window_two.push(Transaction::complete(
        UndoOperation::Rename,
        vec![UndoStep::renamed(test_id(31), &second_from, &second_to)],
    ));

    let context = context(&bin, &template);
    assert!(window_one.undo(&context).is_some());
    assert!(first_from.exists());
    assert!(!first_to.exists());
    assert_eq!(window_two.depth(), 1);
    assert!(
        second_to.exists(),
        "the other window's step stays untouched"
    );

    // Dropping a scope models closing its window: the remaining stack is
    // neither persisted nor shared with other windows.
    let first_again = dir.path().join("first-c.txt");
    fs::rename(&first_from, &first_again).expect("rename file again");
    window_one.push(Transaction::complete(
        UndoOperation::Rename,
        vec![UndoStep::renamed(test_id(32), &first_from, &first_again)],
    ));
    assert_eq!(window_one.depth(), 1);
    drop(window_one);
    let mut reopened = UndoScope::new();
    assert!(reopened.is_empty());
    assert!(reopened.undo(&context).is_none());
    assert!(first_again.exists());
    assert!(!first_from.exists());

    assert!(window_two.undo(&context).is_some());
    assert!(second_from.exists());
    assert!(!second_to.exists());
}

#[test]
fn undo_pops_the_step_and_offers_no_redo() {
    let dir = tempdir().expect("temporary directory");
    let bin = TempRecycleBin::new(&dir.path().join("bin"));
    let from = dir.path().join("once.txt");
    let to = dir.path().join("renamed.txt");
    fs::write(&from, "only").expect("create file");
    fs::rename(&from, &to).expect("rename file");

    let mut scope = UndoScope::new();
    scope.push(Transaction::complete(
        UndoOperation::Rename,
        vec![UndoStep::renamed(test_id(32), &from, &to)],
    ));
    let template = locale_template("zh-CN");
    let context = context(&bin, &template);

    assert!(scope.undo(&context).is_some());
    assert_eq!(scope.depth(), 0);
    assert!(scope.undo(&context).is_none());
    // The undone step is not re-applied and cannot be redone.
    assert!(from.exists());
    assert!(!to.exists());
}

#[test]
fn conflict_recovery_template_is_localized_for_both_languages() {
    let zh = locale_template("zh-CN");
    let en = locale_template("en-US");
    let original = EntryName::new("report.tar.gz").expect("valid name");

    assert_eq!(
        zh.recover_name(&original).expect("zh name").as_str(),
        "report.tar (冲突恢复).gz"
    );
    assert_eq!(
        en.recover_name(&original).expect("en name").as_str(),
        "report.tar (conflict recovery).gz"
    );
    let folder = EntryName::new("资料").expect("valid folder name");
    assert_eq!(
        zh.recover_name(&folder).expect("zh folder").as_str(),
        "资料 (冲突恢复)"
    );
}

#[test]
fn step_budget_slot_can_reject_a_transaction_without_touching_the_stack() {
    let dir = tempdir().expect("temporary directory");
    let from = dir.path().join("from.txt");
    let to = dir.path().join("to.txt");
    fs::write(&from, "data").expect("create file");
    fs::rename(&from, &to).expect("rename file");

    let released = Arc::new(Mutex::new(Vec::new()));
    let mut scope = UndoScope::new();
    scope.set_step_budget(Box::new(RejectingBudget));
    scope.set_overwrite_staging(Box::new(RecordingStaging {
        released: Arc::clone(&released),
    }));
    let transaction = Transaction::complete(
        UndoOperation::Rename,
        vec![UndoStep::renamed(test_id(40), &from, &to)],
    );
    assert_eq!(scope.push(transaction), RecordOutcome::Degraded);
    assert_eq!(scope.depth(), 0);
    assert_eq!(
        *released.lock().expect("staging released record lock"),
        vec![UndoOperation::Rename]
    );
    assert!(!from.exists());
    assert!(to.exists());
}

#[test]
fn staging_slot_releases_backups_on_eviction_and_undo() {
    let dir = tempdir().expect("temporary directory");
    let bin = TempRecycleBin::new(&dir.path().join("bin"));
    let released = Arc::new(Mutex::new(Vec::new()));
    let mut scope = UndoScope::new();
    scope.set_overwrite_staging(Box::new(RecordingStaging {
        released: Arc::clone(&released),
    }));

    let from = dir.path().join("source.txt");
    let to = dir.path().join("target.txt");
    fs::write(&from, "data").expect("create file");
    fs::rename(&from, &to).expect("rename file");

    let make_transaction = |ordinal: u64| {
        Transaction::complete(
            UndoOperation::Rename,
            vec![UndoStep::renamed(test_id(ordinal), &from, &to)],
        )
    };
    for ordinal in 0..UNDO_SCOPE_DEPTH {
        assert_eq!(
            scope.push(make_transaction(ordinal as u64)),
            RecordOutcome::Recorded
        );
    }
    assert!(
        released
            .lock()
            .expect("staging released record lock")
            .is_empty()
    );
    assert_eq!(
        scope.push(make_transaction(UNDO_SCOPE_DEPTH as u64)),
        RecordOutcome::Recorded
    );
    assert_eq!(
        released.lock().expect("staging released record lock").len(),
        1
    );

    let template = locale_template("zh-CN");
    let outcome = scope.undo(&context(&bin, &template)).expect("undo runs");
    assert!(outcome.skipped().is_empty());
    assert_eq!(
        released.lock().expect("staging released record lock").len(),
        2
    );
}

#[test]
fn rollback_recovers_via_conflict_name_when_an_occupant_appears_after_precheck() {
    let dir = tempdir().expect("temporary directory");
    let bin = TempRecycleBin::new(&dir.path().join("bin"));
    let from = dir.path().join("来源.txt");
    let to = dir.path().join("目标.txt");
    fs::write(&to, "rolled back").expect("create moved file");
    let late = LateOccupantRename {
        occupant: from.clone(),
        contents: "late occupant",
        injected: AtomicBool::new(false),
    };

    let mut scope = UndoScope::new();
    scope.push(Transaction::complete(
        UndoOperation::Move,
        vec![UndoStep::moved(test_id(50), &from, &to)],
    ));
    let template = locale_template("zh-CN");
    let context = UndoContext::new(&bin, &template).with_no_replace_rename(&late);
    let outcome = scope.undo(&context).expect("undo runs");

    assert!(outcome.skipped().is_empty());
    assert_eq!(outcome.conflict_renames().len(), 1);
    assert_eq!(
        outcome.conflict_renames()[0].name.as_str(),
        "来源 (冲突恢复).txt"
    );
    assert_eq!(
        fs::read_to_string(&from).expect("late occupant stays"),
        "late occupant"
    );
    assert!(!to.exists());
    assert_eq!(
        fs::read_to_string(dir.path().join("来源 (冲突恢复).txt"))
            .expect("moved file lands under recovery name"),
        "rolled back"
    );
}

#[test]
fn rollback_skips_when_both_desired_and_recovery_paths_are_occupied_after_precheck() {
    let dir = tempdir().expect("temporary directory");
    let bin = TempRecycleBin::new(&dir.path().join("bin"));
    let from = dir.path().join("来源.txt");
    let to = dir.path().join("目标.txt");
    let recovery = dir.path().join("来源 (冲突恢复).txt");
    fs::write(&to, "rolled back").expect("create moved file");
    fs::write(&recovery, "recovery occupant").expect("occupy recovery name");
    let late = LateOccupantRename {
        occupant: from.clone(),
        contents: "late occupant",
        injected: AtomicBool::new(false),
    };

    let mut scope = UndoScope::new();
    scope.push(Transaction::complete(
        UndoOperation::Move,
        vec![UndoStep::moved(test_id(51), &from, &to)],
    ));
    let template = locale_template("zh-CN");
    let context = UndoContext::new(&bin, &template).with_no_replace_rename(&late);
    let outcome = scope.undo(&context).expect("undo runs");

    assert!(outcome.rolled_back().is_empty());
    assert!(outcome.conflict_renames().is_empty());
    assert_eq!(outcome.skipped().len(), 1);
    assert_eq!(
        outcome.skipped()[0].reason(),
        MessageKey::UNDO_TARGET_OCCUPIED
    );
    assert_eq!(
        fs::read_to_string(&from).expect("late occupant stays"),
        "late occupant"
    );
    assert_eq!(
        fs::read_to_string(&to).expect("source stays"),
        "rolled back"
    );
    assert_eq!(
        fs::read_to_string(&recovery).expect("recovery occupant stays"),
        "recovery occupant"
    );
}

#[test]
fn undoing_a_delete_recovers_via_conflict_name_when_an_occupant_appears_after_precheck() {
    let dir = tempdir().expect("temporary directory");
    let bin_dir = dir.path().join("bin");
    let bin = TempRecycleBin::new(&bin_dir);
    let original = dir.path().join("报告.txt");
    fs::write(&original, "旧内容").expect("create old file");
    let recycle = bin.send_to_bin(&original, "token-late");
    let late = LateOccupantRecycleBin {
        bin_dir: bin_dir.clone(),
        occupant: original.clone(),
        contents: "late occupant",
        injected: AtomicBool::new(false),
    };

    let mut scope = UndoScope::new();
    scope.push(Transaction::complete(
        UndoOperation::Delete,
        vec![UndoStep::deleted(test_id(52), &original, recycle)],
    ));
    let template = locale_template("zh-CN");
    let context = UndoContext::new(&late, &template);
    let outcome = scope.undo(&context).expect("undo runs");

    assert!(outcome.skipped().is_empty());
    assert_eq!(outcome.conflict_renames().len(), 1);
    assert_eq!(
        outcome.conflict_renames()[0].name.as_str(),
        "报告 (冲突恢复).txt"
    );
    assert_eq!(
        fs::read_to_string(&original).expect("late occupant stays"),
        "late occupant"
    );
    assert_eq!(
        fs::read_to_string(dir.path().join("报告 (冲突恢复).txt"))
            .expect("deleted file restored under recovery name"),
        "旧内容"
    );
}

#[test]
fn move_rollback_is_conservatively_skipped_without_no_replace_capability() {
    let dir = tempdir().expect("temporary directory");
    let bin = TempRecycleBin::new(&dir.path().join("bin"));
    let from = dir.path().join("来源.txt");
    let to = dir.path().join("目标.txt");
    fs::write(&to, "rolled back").expect("create moved file");

    let mut scope = UndoScope::new();
    scope.push(Transaction::complete(
        UndoOperation::Move,
        vec![UndoStep::moved(test_id(53), &from, &to)],
    ));
    let template = locale_template("zh-CN");
    let context = UndoContext::new(&bin, &template);
    let outcome = scope.undo(&context).expect("undo runs");

    assert!(outcome.rolled_back().is_empty());
    assert_eq!(outcome.skipped().len(), 1);
    assert_eq!(outcome.skipped()[0].reason(), MessageKey::UNDO_FAILED);
    assert!(!from.exists());
    assert_eq!(
        fs::read_to_string(&to).expect("source stays"),
        "rolled back"
    );
}

#[test]
fn undo_types_debug_output_excludes_paths() {
    let dir = tempdir().expect("temporary directory");
    let bin = TempRecycleBin::new(&dir.path().join("bin"));
    let secret_marker = "private-diagnostic-path-segment";
    let sensitive = dir.path().join(secret_marker);
    fs::create_dir(&sensitive).expect("create folder");
    fs::write(sensitive.join("user-added.txt"), "keep").expect("user adds a file");
    let from = dir.path().join("before.txt");
    let to = dir.path().join("after.txt");
    fs::write(&to, "renamed").expect("create renamed file");
    let id = test_id(54);

    let steps = vec![
        UndoStep::created_folder(test_id(55), &sensitive),
        UndoStep::created_file(test_id(56), sensitive.join("empty.txt")),
        UndoStep::renamed(id.clone(), &from, &to),
        UndoStep::moved(id.clone(), &from, &to),
        UndoStep::deleted(id.clone(), &sensitive, RecycleEntry::new("token-debug")),
    ];
    let transaction = Transaction::partial(UndoOperation::Rename, steps.clone());
    for step in &steps {
        let debug = format!("{step:?}");
        assert!(
            !debug.contains(secret_marker),
            "step Debug leaks a path: {debug}"
        );
        assert!(
            !debug.contains("token-debug"),
            "step Debug leaks a token: {debug}"
        );
    }
    let transaction_debug = format!("{transaction:?}");
    assert!(
        !transaction_debug.contains(secret_marker),
        "transaction Debug leaks a path: {transaction_debug}"
    );

    let mut scope = UndoScope::new();
    scope.push(Transaction::complete(
        UndoOperation::CreateFolder,
        vec![UndoStep::created_folder(test_id(57), &sensitive)],
    ));
    let template = locale_template("zh-CN");
    let outcome = scope.undo(&context(&bin, &template)).expect("undo runs");
    assert_eq!(outcome.skipped().len(), 1);
    let skipped_debug = format!("{:?}", outcome.skipped()[0]);
    let outcome_debug = format!("{outcome:?}");
    assert!(
        !skipped_debug.contains(secret_marker),
        "skipped Debug leaks a path: {skipped_debug}"
    );
    assert!(
        !outcome_debug.contains(secret_marker),
        "outcome Debug leaks a path: {outcome_debug}"
    );
    assert!(
        !outcome_debug.contains("private-diagnostic"),
        "outcome Debug leaks an internal error: {outcome_debug}"
    );
}

#[test]
fn pop_undo_takes_the_newest_transaction_without_rolling_it_back() {
    let bin_dir = tempdir().expect("create bin fixture");
    let bin = TempRecycleBin::new(bin_dir.path());

    let mut scope = UndoScope::new();
    let oldest = Transaction::complete(
        UndoOperation::Rename,
        vec![UndoStep::renamed(
            test_id(71),
            bin_dir.path().join("from.txt"),
            bin_dir.path().join("to.txt"),
        )],
    );
    let newest = Transaction::complete(
        UndoOperation::CreateFile,
        vec![UndoStep::created_file(
            test_id(72),
            bin_dir.path().join("new.txt"),
        )],
    );
    scope.push(oldest.clone());
    scope.push(newest.clone());

    // Popping hands the newest transaction to the caller and leaves nothing
    // newer on the stack: a subsequent undo would roll back the oldest one.
    assert_eq!(scope.pop_undo(), Some(newest.clone()));
    assert_eq!(scope.depth(), 1);
    assert_eq!(scope.pop_undo(), Some(oldest));
    assert_eq!(scope.depth(), 0);
    assert_eq!(scope.pop_undo(), None);

    // An empty scope yields no rollback through the plain undo path either.
    let template = locale_template("zh-CN");
    assert!(scope.undo(&context(&bin, &template)).is_none());

    // Pushing the popped transaction back restores it as the newest step.
    scope.push(newest.clone());
    assert_eq!(scope.depth(), 1);
    let outcome = scope.undo(&context(&bin, &template)).expect("undo runs");
    assert_eq!(outcome.operation(), UndoOperation::CreateFile);
}
