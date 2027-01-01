//! Behavioral specifications for the create and rename file operations
//! engine (WND-57): real temporary directories, undo integration, and
//! redacted user-visible errors.

use std::cell::{Cell, RefCell};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU32, Ordering};

use tempfile::tempdir;
use winds_core::contract::{DirTarget, RootId};
use winds_core::diagnostics::{DiagnosticContext, MessageKey, UserFacingError};
use winds_core::operations::{
    CollisionAnswer, CollisionDecision, CollisionPolicy, ConflictInfo, FileOperationsEngine,
    MediaKind, MediaProbe, OperationsError, PasteIntent, RecycleBinSink, TransferObserver,
    TransferProgress, TransferRun, TransferStep, TransferredEntry,
};
use winds_core::paths::{PathEngine, PathsError, RootKind};
use winds_core::undo::{
    ConflictNameTemplate, NoReplaceRename, OverwriteStageSink, OverwriteStaging, RecordOutcome,
    RecycleBin, RecycleEntry, StagedOverwrite, Transaction, TransactionCompletion, UndoContext,
    UndoError, UndoOperation, UndoScope, UndoStep,
};

/// Stand-in recycle-bin capability: create and rename rollback never touches
/// the bin, so any call here is a test failure.
struct NoBin;

impl RecycleBin for NoBin {
    fn restore(&self, _entry: &RecycleEntry, target: &Path) -> Result<(), UndoError> {
        panic!("create/rename rollback must not consult the recycle bin: {target:?}");
    }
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

fn engine_with_root(path: &Path) -> (PathEngine, RootId) {
    let mut paths = PathEngine::new();
    let root = paths.register_root(path).expect("temporary root registers");
    (paths, root)
}

fn parent_target(paths: &PathEngine, root: &RootId) -> DirTarget {
    DirTarget::new(
        paths
            .make_entry_id(root, "")
            .expect("parent target id is created"),
    )
}

fn entry_target(paths: &PathEngine, root: &RootId, relative: &str) -> DirTarget {
    DirTarget::new(
        paths
            .make_entry_id(root, relative)
            .expect("entry target id is created"),
    )
}

/// Runs [`FileOperationsEngine::transfer_with`] without the irreversible
/// overwrite flag and unwraps the placed step: these flows never request the
/// skip policy, so a skipped step is a test bug.
fn transfer_placed(
    engine: &FileOperationsEngine<'_>,
    source: &DirTarget,
    dest_parent: &DirTarget,
    intent: PasteIntent,
    collision: CollisionPolicy,
    observer: Option<&dyn TransferObserver>,
) -> TransferredEntry {
    let run = TransferRun {
        allow_permanent_overwrite: false,
        observer,
        is_cancelled: &|| false,
    };
    match engine
        .transfer_with(source, dest_parent, intent, collision, &run)
        .expect("the transfer commits")
    {
        TransferStep::Placed(entry) => entry,
        TransferStep::Skipped(_) => unreachable!("these tests never request the skip policy"),
    }
}

#[test]
fn scenario_case_create_folder_registers_undo_transaction() {
    let dir = tempdir().expect("temporary directory");
    let (paths, root) = engine_with_root(dir.path());
    let engine = FileOperationsEngine::new(&paths);
    let parent = parent_target(&paths, &root);

    let created = engine
        .create_folder(&parent, "新建资料夹")
        .expect("folder is created");
    let created_dir = dir.path().join("新建资料夹");
    assert!(created_dir.is_dir());
    assert_eq!(created.name().as_str(), "新建资料夹");

    let transaction = created.into_transaction();
    assert_eq!(transaction.operation(), UndoOperation::CreateFolder);
    assert!(!transaction.is_empty());

    let mut scope = UndoScope::new();
    assert_eq!(scope.push(transaction), RecordOutcome::Recorded);

    let bin = NoBin;
    let template = locale_template("zh-CN");
    let context = UndoContext::new(&bin, &template).with_no_replace_rename(&TempNoReplaceRename);
    let outcome = scope.undo(&context).expect("undo runs");
    assert_eq!(outcome.operation(), UndoOperation::CreateFolder);
    assert!(outcome.skipped().is_empty());
    assert!(!created_dir.exists(), "the empty created folder is removed");
    assert_eq!(scope.depth(), 0);
}

#[test]
fn scenario_case_rename_commits_and_undo_restores() {
    let dir = tempdir().expect("temporary directory");
    let original = dir.path().join("草稿.txt");
    fs::write(&original, "正文内容").expect("file is written");
    let (paths, root) = engine_with_root(dir.path());
    let engine = FileOperationsEngine::new(&paths);
    let target = entry_target(&paths, &root, "草稿.txt");

    let renamed = engine.rename(&target, "定稿.txt").expect("rename commits");
    let renamed_path = dir.path().join("定稿.txt");
    assert!(!original.exists(), "the old name is gone");
    assert!(renamed_path.is_file());
    assert_eq!(renamed.name().as_str(), "定稿.txt");

    let transaction = renamed.into_transaction();
    assert_eq!(transaction.operation(), UndoOperation::Rename);
    let mut scope = UndoScope::new();
    assert_eq!(scope.push(transaction), RecordOutcome::Recorded);

    let bin = NoBin;
    let template = locale_template("zh-CN");
    let context = UndoContext::new(&bin, &template).with_no_replace_rename(&TempNoReplaceRename);
    let outcome = scope.undo(&context).expect("undo runs");
    assert_eq!(outcome.operation(), UndoOperation::Rename);
    assert!(outcome.skipped().is_empty());
    assert!(!renamed_path.exists());
    assert_eq!(
        fs::read_to_string(&original).expect("renamed back to the original name"),
        "正文内容",
    );
}

#[test]
fn create_folder_rejects_names_that_violate_windows_naming_rules() {
    let dir = tempdir().expect("temporary directory");
    let (paths, root) = engine_with_root(dir.path());
    let engine = FileOperationsEngine::new(&paths);
    let parent = parent_target(&paths, &root);

    for name in [
        "CON.txt",
        "新建.",
        "尾随空格 ",
        "a<b",
        "",
        "\u{0007}",
        "x|y",
    ] {
        let error = engine
            .create_folder(&parent, name)
            .expect_err("invalid names are rejected");
        assert!(matches!(error, OperationsError::InvalidName { .. }));
        assert_eq!(error.message_key(), MessageKey::PATHS_INVALID_ENTRY_NAME);
    }
    assert_eq!(
        fs::read_dir(dir.path()).expect("root unchanged").count(),
        0,
        "rejected names leave no filesystem traces",
    );
}

#[test]
fn create_folder_conflicts_with_an_existing_entry_and_stays_redacted() {
    let dir = tempdir().expect("temporary directory");
    let existing = dir.path().join("已存在");
    fs::create_dir(&existing).expect("existing folder is created");
    let (paths, root) = engine_with_root(dir.path());
    let engine = FileOperationsEngine::new(&paths);
    let parent = parent_target(&paths, &root);

    let error = engine
        .create_folder(&parent, "已存在")
        .expect_err("occupied names conflict");
    assert!(matches!(error, OperationsError::Conflict { .. }));
    assert_eq!(error.message_key(), MessageKey::OPERATIONS_CONFLICT);
    let visible = error.to_string();
    assert!(
        !visible.contains(dir.path().to_string_lossy().as_ref()),
        "display output must not contain the path: {visible}",
    );
    assert!(existing.is_dir(), "the existing folder is untouched");
}

#[test]
fn create_file_rolls_back_while_empty_and_keeps_user_content() {
    let dir = tempdir().expect("temporary directory");
    let (paths, root) = engine_with_root(dir.path());
    let engine = FileOperationsEngine::new(&paths);
    let parent = parent_target(&paths, &root);
    let bin = NoBin;
    let template = locale_template("zh-CN");
    let context = UndoContext::new(&bin, &template).with_no_replace_rename(&TempNoReplaceRename);

    // An empty created file rolls back completely.
    let created = engine
        .create_file(&parent, "笔记.txt")
        .expect("file is created");
    let note = dir.path().join("笔记.txt");
    assert!(note.is_file());
    let transaction = created.into_transaction();
    assert_eq!(transaction.operation(), UndoOperation::CreateFile);
    let mut scope = UndoScope::new();
    scope.push(transaction);
    let outcome = scope.undo(&context).expect("undo runs");
    assert!(outcome.skipped().is_empty());
    assert!(!note.exists(), "the empty created file is removed");

    // A file the user has typed into is kept and reported as a conflict skip.
    let created = engine
        .create_file(&parent, "正文.txt")
        .expect("second file is created");
    let body = dir.path().join("正文.txt");
    fs::write(&body, "用户输入").expect("user content is written");
    let mut scope = UndoScope::new();
    scope.push(created.into_transaction());
    let outcome = scope.undo(&context).expect("undo runs");
    assert_eq!(outcome.skipped().len(), 1);
    assert_eq!(
        outcome.skipped()[0].reason(),
        MessageKey::UNDO_TARGET_OCCUPIED,
        "content-keeping skip maps to the occupied target reason",
    );
    assert_eq!(
        fs::read_to_string(&body).expect("user content is preserved"),
        "用户输入",
    );
}

#[test]
fn rename_rejects_occupied_targets_without_touching_either_entry() {
    let dir = tempdir().expect("temporary directory");
    let source = dir.path().join("来源.txt");
    let occupied = dir.path().join("占用.txt");
    fs::write(&source, "来源内容").expect("source is written");
    fs::write(&occupied, "占用内容").expect("occupied is written");
    let (paths, root) = engine_with_root(dir.path());
    let engine = FileOperationsEngine::new(&paths);
    let target = entry_target(&paths, &root, "来源.txt");

    let error = engine
        .rename(&target, "占用.txt")
        .expect_err("occupied targets conflict");
    assert!(matches!(error, OperationsError::Conflict { .. }));
    assert_eq!(
        fs::read_to_string(&source).expect("source unchanged"),
        "来源内容",
    );
    assert_eq!(
        fs::read_to_string(&occupied).expect("occupied unchanged"),
        "占用内容",
    );
}

#[test]
fn rename_of_a_missing_entry_fails_cleanly_and_redacted() {
    let dir = tempdir().expect("temporary directory");
    let (paths, root) = engine_with_root(dir.path());
    let engine = FileOperationsEngine::new(&paths);
    let target = entry_target(&paths, &root, "不存在.txt");

    let error = engine
        .rename(&target, "改名.txt")
        .expect_err("missing entries fail");
    assert!(matches!(error, OperationsError::RenameFailed { .. }));
    assert_eq!(error.message_key(), MessageKey::OPERATIONS_RENAME_FAILED);
    let visible = error.to_string();
    assert!(
        !visible.contains(dir.path().to_string_lossy().as_ref()),
        "display output must not contain the path: {visible}",
    );
}

#[test]
fn rename_accepts_case_only_changes_and_treats_identical_names_as_noops() {
    let dir = tempdir().expect("temporary directory");
    let original = dir.path().join("notes.txt");
    fs::write(&original, "内容").expect("file is written");
    let (paths, root) = engine_with_root(dir.path());
    let engine = FileOperationsEngine::new(&paths);
    let target = entry_target(&paths, &root, "notes.txt");

    let renamed = engine
        .rename(&target, "NOTES.txt")
        .expect("case-only rename commits");
    assert!(dir.path().join("NOTES.txt").is_file());
    // Windows resolves paths case-insensitively, so the old name still
    // resolves through `exists`; assert the folder holds exactly one entry.
    let remaining = fs::read_dir(dir.path())
        .expect("directory is readable")
        .count();
    assert_eq!(remaining, 1, "case-only rename keeps a single entry");
    let mut scope = UndoScope::new();
    let outcome_id = renamed.entry_id().clone();
    scope.push(renamed.into_transaction());
    let bin = NoBin;
    let template = locale_template("zh-CN");
    let context = UndoContext::new(&bin, &template).with_no_replace_rename(&TempNoReplaceRename);
    let outcome = scope.undo(&context).expect("undo runs");
    assert_eq!(outcome.rolled_back(), &[outcome_id]);
    assert!(original.is_file(), "case-only rename rolls back");

    // Renaming to the byte-identical name is a no-op with an empty transaction.
    let target = entry_target(&paths, &root, "NOTES.txt");
    let renamed = engine
        .rename(&target, "NOTES.txt")
        .expect("identical rename is a no-op");
    assert!(renamed.into_transaction().is_empty());
}

#[test]
fn renaming_the_registered_root_is_rejected() {
    let dir = tempdir().expect("temporary directory");
    let (paths, root) = engine_with_root(dir.path());
    let engine = FileOperationsEngine::new(&paths);
    let root_target = parent_target(&paths, &root);

    let error = engine
        .rename(&root_target, "改名")
        .expect_err("the registered root is not renameable");
    assert!(matches!(error, OperationsError::Conflict { .. }));
    assert!(dir.path().is_dir());
}

#[cfg(windows)]
fn unc_alias(path: &Path) -> Option<PathBuf> {
    let text = path.to_string_lossy();
    let text = text.strip_prefix(r"\\?\").unwrap_or(&text);
    let mut chars = text.chars();
    let drive = chars.next()?;
    if !drive.is_ascii_alphabetic() || !text[1..].starts_with(":\\") {
        return None;
    }
    let rest = &text[3..];
    Some(PathBuf::from(format!(
        r"\\localhost\{}$\{rest}",
        drive.to_ascii_uppercase()
    )))
}

#[cfg(windows)]
#[test]
fn operations_work_over_unc_paths_with_chinese_names() {
    let dir = tempdir().expect("temporary directory");
    let Some(unc) = unc_alias(dir.path()) else {
        return;
    };
    if fs::read_dir(&unc).is_err() {
        eprintln!("administrative drive share unavailable; skipping real UNC operations");
        return;
    }

    let (paths, root) = engine_with_root(&unc);
    assert!(matches!(paths.roots()[0].1.kind(), RootKind::Unc { .. }));
    let engine = FileOperationsEngine::new(&paths);
    let parent = parent_target(&paths, &root);

    engine
        .create_folder(&parent, "网络资料")
        .expect("UNC folder is created");
    assert!(unc.join("网络资料").is_dir());

    let target = entry_target(&paths, &root, "网络资料");
    let renamed = engine
        .rename(&target, "网络档案")
        .expect("UNC rename commits");
    assert!(!unc.join("网络资料").exists());
    assert!(unc.join("网络档案").is_dir());

    let mut scope = UndoScope::new();
    scope.push(renamed.into_transaction());
    let bin = NoBin;
    let template = locale_template("zh-CN");
    let context = UndoContext::new(&bin, &template).with_no_replace_rename(&TempNoReplaceRename);
    let outcome = scope.undo(&context).expect("UNC undo runs");
    assert!(outcome.skipped().is_empty());
    assert!(unc.join("网络资料").is_dir(), "the old name is restored");
}

#[test]
fn created_entry_outcomes_carry_the_transaction_without_paths_in_display() {
    let dir = tempdir().expect("temporary directory");
    let (paths, root) = engine_with_root(dir.path());
    let engine = FileOperationsEngine::new(&paths);
    let parent = parent_target(&paths, &root);

    let created = engine
        .create_folder(&parent, "资料")
        .expect("folder is created");
    let outcome_id = created.entry_id().clone();
    assert_eq!(created.name().as_str(), "资料");
    let transaction = created.into_transaction();
    assert_eq!(transaction.steps().len(), 1);

    let error = engine
        .create_folder(&parent, "CON")
        .expect_err("reserved names are rejected");
    let visible = error.to_string();
    assert!(
        !visible.contains(dir.path().to_string_lossy().as_ref()) && !visible.contains("CON"),
        "display output must not contain the path or the rejected name: {visible}",
    );
    let _ = outcome_id;
}

/// Medium probe double: every entry reports the configured medium.
struct ConstantMediumProbe(MediaKind);

impl MediaProbe for ConstantMediumProbe {
    fn classify(&self, _path: &Path) -> Result<MediaKind, PathsError> {
        Ok(self.0)
    }
}

/// Recycle-bin capability double backed by a real temporary directory.
///
/// `recycle` renames the entry into the bin directory; `purge` removes it
/// outright and records the path. The same struct implements the restore
/// direction so undo round-trips stay end-to-end, mirroring the
/// `TempRecycleBin` stub in the undo tests.
struct TempRecycleSink {
    bin_dir: PathBuf,
    purged: Mutex<Vec<PathBuf>>,
    next_token: AtomicU32,
}

impl TempRecycleSink {
    fn new(root: &Path) -> Self {
        let bin_dir = root.join("bin");
        fs::create_dir(&bin_dir).expect("bin directory is created");
        Self {
            bin_dir,
            purged: Mutex::new(Vec::new()),
            next_token: AtomicU32::new(1),
        }
    }

    fn purged_paths(&self) -> Vec<PathBuf> {
        self.purged.lock().expect("purged record lock").clone()
    }
}

impl RecycleBinSink for TempRecycleSink {
    fn recycle(&self, path: &Path) -> Result<RecycleEntry, io::Error> {
        if fs::symlink_metadata(path).is_err() {
            return Err(io::Error::from(io::ErrorKind::NotFound));
        }
        let token = format!("bin-{}", self.next_token.fetch_add(1, Ordering::SeqCst));
        fs::rename(path, self.bin_dir.join(&token))?;
        Ok(RecycleEntry::new(token))
    }

    fn purge(&self, path: &Path) -> Result<(), io::Error> {
        if fs::symlink_metadata(path).is_err() {
            return Err(io::Error::from(io::ErrorKind::NotFound));
        }
        fs::remove_file(path)?;
        self.purged
            .lock()
            .expect("purged record lock")
            .push(path.to_path_buf());
        Ok(())
    }
}

impl RecycleBin for TempRecycleSink {
    fn restore(&self, entry: &RecycleEntry, target: &Path) -> Result<(), UndoError> {
        let stored = self.bin_dir.join(entry.token());
        if fs::symlink_metadata(&stored).is_err() {
            return Err(UndoError::EntryUnavailable {
                context: DiagnosticContext::with_path("restore_recycle_entry", target),
            });
        }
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

/// Real-I/O stand-in for the host atomic no-replace rename capability.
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

#[test]
fn delete_on_fixed_medium_recycles_and_undo_restores() {
    let dir = tempdir().expect("temporary directory");
    let original = dir.path().join("资料.txt");
    fs::write(&original, "正文内容").expect("file is written");
    let (paths, root) = engine_with_root(dir.path());
    let sink = TempRecycleSink::new(dir.path());
    let probe = ConstantMediumProbe(MediaKind::Fixed);
    let engine = FileOperationsEngine::new(&paths)
        .with_media_probe(&probe)
        .with_recycle_sink(&sink);
    let target = entry_target(&paths, &root, "资料.txt");

    let deleted = engine
        .delete(&target, false)
        .expect("fixed delete recycles");
    assert!(!original.exists(), "the entry left the folder");
    assert_eq!(sink.purged_paths().len(), 0, "fixed medium never purges");
    let binned = fs::read_dir(&sink.bin_dir)
        .expect("bin is readable")
        .count();
    assert_eq!(binned, 1, "the entry sits in the bin");

    let deleted_id = deleted.entry_id().clone();
    let transaction = deleted.into_transaction();
    assert_eq!(transaction.operation(), UndoOperation::Delete);
    let mut scope = UndoScope::new();
    assert_eq!(scope.push(transaction), RecordOutcome::Recorded);
    let template = locale_template("zh-CN");
    let context = UndoContext::new(&sink, &template).with_no_replace_rename(&TempNoReplaceRename);
    let outcome = scope.undo(&context).expect("undo runs");
    assert_eq!(outcome.operation(), UndoOperation::Delete);
    assert_eq!(outcome.rolled_back(), &[deleted_id]);
    assert_eq!(
        fs::read_to_string(&original).expect("the entry is restored"),
        "正文内容",
    );
}

#[test]
fn delete_without_confirmation_on_removable_medium_is_refused() {
    let dir = tempdir().expect("temporary directory");
    let original = dir.path().join("资料.txt");
    fs::write(&original, "正文内容").expect("file is written");
    let (paths, root) = engine_with_root(dir.path());
    let sink = TempRecycleSink::new(dir.path());
    let probe = ConstantMediumProbe(MediaKind::Removable);
    let engine = FileOperationsEngine::new(&paths)
        .with_media_probe(&probe)
        .with_recycle_sink(&sink);
    let target = entry_target(&paths, &root, "资料.txt");

    let error = engine
        .delete(&target, false)
        .expect_err("removable deletes need the irreversible confirmation");
    assert!(matches!(error, OperationsError::Irreversible { .. }));
    assert_eq!(error.message_key(), MessageKey::OPERATIONS_IRREVERSIBLE);
    let visible = error.to_string();
    assert!(
        !visible.contains(dir.path().to_string_lossy().as_ref()),
        "display output must not contain the path: {visible}",
    );
    assert!(original.is_file(), "refusal keeps the entry");
    assert_eq!(sink.purged_paths().len(), 0, "refusal never purges");
}

#[test]
fn confirmed_permanent_delete_purges_without_undo_step() {
    let dir = tempdir().expect("temporary directory");
    let original = dir.path().join("资料.txt");
    fs::write(&original, "正文内容").expect("file is written");
    let (paths, root) = engine_with_root(dir.path());
    let sink = TempRecycleSink::new(dir.path());
    let probe = ConstantMediumProbe(MediaKind::Network);
    let engine = FileOperationsEngine::new(&paths)
        .with_media_probe(&probe)
        .with_recycle_sink(&sink);
    let target = entry_target(&paths, &root, "资料.txt");

    let deleted = engine
        .delete(&target, true)
        .expect("confirmed delete purges");
    assert!(!original.exists(), "the entry is gone for good");
    assert_eq!(
        sink.purged_paths(),
        vec![dir.path().join("资料.txt")],
        "network medium purges instead of recycling",
    );
    assert!(
        deleted.into_transaction().is_empty(),
        "permanent deletes carry no undo step",
    );
}

#[test]
fn unknown_medium_without_probe_takes_the_irreversible_path() {
    let dir = tempdir().expect("temporary directory");
    let original = dir.path().join("资料.txt");
    fs::write(&original, "正文内容").expect("file is written");
    let (paths, root) = engine_with_root(dir.path());
    let sink = TempRecycleSink::new(dir.path());
    // No media probe injected: the conservative default is an unknown medium.
    let engine = FileOperationsEngine::new(&paths).with_recycle_sink(&sink);
    let target = entry_target(&paths, &root, "资料.txt");

    let refused = engine
        .delete(&target, false)
        .expect_err("unknown medium needs the irreversible confirmation");
    assert!(matches!(refused, OperationsError::Irreversible { .. }));
    assert!(original.is_file(), "refusal keeps the entry");

    let deleted = engine
        .delete(&target, true)
        .expect("confirmed delete purges");
    assert!(!original.exists());
    assert_eq!(sink.purged_paths().len(), 1);
    assert!(deleted.into_transaction().is_empty());
}

#[test]
fn delete_without_injected_sink_is_refused_as_unavailable() {
    let dir = tempdir().expect("temporary directory");
    let original = dir.path().join("资料.txt");
    fs::write(&original, "正文内容").expect("file is written");
    let (paths, root) = engine_with_root(dir.path());
    let probe = ConstantMediumProbe(MediaKind::Fixed);
    let engine = FileOperationsEngine::new(&paths).with_media_probe(&probe);
    let target = entry_target(&paths, &root, "资料.txt");

    let error = engine
        .delete(&target, false)
        .expect_err("deletes need the injected recycle-bin capability");
    assert!(matches!(
        error,
        OperationsError::CapabilityUnavailable { .. }
    ));
    assert_eq!(
        error.message_key(),
        MessageKey::OPERATIONS_CAPABILITY_UNAVAILABLE,
    );
    assert!(original.is_file(), "refusal keeps the entry");
}

#[test]
fn deleting_a_missing_entry_fails_and_stays_redacted() {
    let dir = tempdir().expect("temporary directory");
    let (paths, root) = engine_with_root(dir.path());
    let sink = TempRecycleSink::new(dir.path());
    let probe = ConstantMediumProbe(MediaKind::Fixed);
    let engine = FileOperationsEngine::new(&paths)
        .with_media_probe(&probe)
        .with_recycle_sink(&sink);
    let target = entry_target(&paths, &root, "不在.txt");

    let error = engine
        .delete(&target, false)
        .expect_err("missing entries fail");
    assert!(matches!(error, OperationsError::DeleteFailed { .. }));
    assert_eq!(error.message_key(), MessageKey::OPERATIONS_DELETE_FAILED);
    let visible = error.to_string();
    assert!(
        !visible.contains(dir.path().to_string_lossy().as_ref()),
        "display output must not contain the path: {visible}",
    );
}

#[test]
fn deleting_the_registered_root_is_rejected() {
    let dir = tempdir().expect("temporary directory");
    fs::write(dir.path().join("根内.txt"), "内容").expect("file is written");
    let (paths, root) = engine_with_root(dir.path());
    let sink = TempRecycleSink::new(dir.path());
    let probe = ConstantMediumProbe(MediaKind::Fixed);
    let engine = FileOperationsEngine::new(&paths)
        .with_media_probe(&probe)
        .with_recycle_sink(&sink);
    let root_target = parent_target(&paths, &root);

    let error = engine
        .delete(&root_target, true)
        .expect_err("the registered root is not deletable");
    assert!(matches!(error, OperationsError::Conflict { .. }));
    assert!(dir.path().join("根内.txt").is_file());
}

/// Builds a root with a `资料.txt` file and an `归档` subfolder.
fn transfer_fixture(dir: &Path) -> (PathEngine, RootId) {
    fs::write(dir.join("资料.txt"), "正文内容").expect("file is written");
    fs::create_dir(dir.join("归档")).expect("folder is created");
    engine_with_root(dir)
}

#[test]
fn copy_keeps_the_source_and_registers_no_undo_transaction() {
    let dir = tempdir().expect("temporary directory");
    let (paths, root) = transfer_fixture(dir.path());
    let engine = FileOperationsEngine::new(&paths);
    let source = entry_target(&paths, &root, "资料.txt");
    let dest = entry_target(&paths, &root, "归档");

    let copied = engine
        .transfer(&source, &dest, PasteIntent::Copy)
        .expect("copy commits");
    let copied_path = dir.path().join("归档").join("资料.txt");
    assert!(
        dir.path().join("资料.txt").is_file(),
        "the source stays in place",
    );
    assert_eq!(
        fs::read_to_string(&copied_path).expect("the copy is readable"),
        "正文内容",
    );
    assert_eq!(copied.name().as_str(), "资料.txt");
    let transaction = copied.into_transaction();
    assert_eq!(transaction.operation(), UndoOperation::Copy);
    assert!(transaction.is_empty(), "copy products are not undoable");
}

#[test]
fn copy_onto_an_occupied_destination_conflicts() {
    let dir = tempdir().expect("temporary directory");
    let (paths, root) = transfer_fixture(dir.path());
    fs::write(dir.path().join("归档").join("资料.txt"), "占位").expect("occupant written");
    let engine = FileOperationsEngine::new(&paths);
    let source = entry_target(&paths, &root, "资料.txt");
    let dest = entry_target(&paths, &root, "归档");

    let error = engine
        .transfer(&source, &dest, PasteIntent::Copy)
        .expect_err("occupied destinations conflict");
    assert!(matches!(error, OperationsError::Conflict { .. }));
    assert_eq!(
        fs::read_to_string(dir.path().join("归档").join("资料.txt"))
            .expect("the occupant is intact"),
        "占位",
        "the occupant is never replaced",
    );

    // Copying an entry onto its own path is a collision, not a no-op.
    let same = entry_target(&paths, &root, "");
    let error = engine
        .transfer(&source, &same, PasteIntent::Copy)
        .expect_err("copying onto itself collides");
    assert!(matches!(error, OperationsError::Conflict { .. }));
}

#[test]
fn move_within_volume_renames_and_undo_restores() {
    let dir = tempdir().expect("temporary directory");
    let (paths, root) = transfer_fixture(dir.path());
    let engine = FileOperationsEngine::new(&paths);
    let source = entry_target(&paths, &root, "资料.txt");
    let dest = entry_target(&paths, &root, "归档");

    let moved = engine
        .transfer(&source, &dest, PasteIntent::Move)
        .expect("move commits");
    let moved_path = dir.path().join("归档").join("资料.txt");
    assert!(
        !dir.path().join("资料.txt").exists(),
        "the source moved away"
    );
    assert!(moved_path.is_file());
    assert_eq!(moved.name().as_str(), "资料.txt");

    let transaction = moved.into_transaction();
    assert_eq!(transaction.operation(), UndoOperation::Move);
    let mut scope = UndoScope::new();
    assert_eq!(scope.push(transaction), RecordOutcome::Recorded);
    let bin = NoBin;
    let template = locale_template("zh-CN");
    let context = UndoContext::new(&bin, &template).with_no_replace_rename(&TempNoReplaceRename);
    let outcome = scope.undo(&context).expect("undo runs");
    assert_eq!(outcome.operation(), UndoOperation::Move);
    assert!(outcome.skipped().is_empty());
    assert!(dir.path().join("资料.txt").is_file(), "the move rolls back");
    assert!(!moved_path.exists());
}

#[test]
fn move_onto_its_own_path_is_a_noop_and_occupied_targets_conflict() {
    let dir = tempdir().expect("temporary directory");
    let (paths, root) = transfer_fixture(dir.path());
    let engine = FileOperationsEngine::new(&paths);
    let source = entry_target(&paths, &root, "资料.txt");
    let root_dir = entry_target(&paths, &root, "");

    let moved = engine
        .transfer(&source, &root_dir, PasteIntent::Move)
        .expect("moving onto its own path is a no-op");
    assert!(moved.into_transaction().is_empty());
    assert!(dir.path().join("资料.txt").is_file());

    // An occupant in the destination folder is never replaced.
    fs::write(dir.path().join("归档").join("资料.txt"), "占位").expect("occupant written");
    let dest = entry_target(&paths, &root, "归档");
    let error = engine
        .transfer(&source, &dest, PasteIntent::Move)
        .expect_err("occupied destinations conflict");
    assert!(matches!(error, OperationsError::Conflict { .. }));
    assert!(dir.path().join("资料.txt").is_file(), "the source is kept");
}

#[test]
fn moving_a_folder_within_one_volume_renames() {
    let dir = tempdir().expect("temporary directory");
    let (paths, root) = transfer_fixture(dir.path());
    fs::write(dir.path().join("归档").join("内文.txt"), "内文").expect("inner file written");
    fs::create_dir(dir.path().join("备份")).expect("destination folder is created");
    let engine = FileOperationsEngine::new(&paths);
    let source = entry_target(&paths, &root, "归档");
    let dest = entry_target(&paths, &root, "备份");

    let moved = engine
        .transfer(&source, &dest, PasteIntent::Move)
        .expect("folder move commits");
    let moved_inner = dir.path().join("备份").join("归档").join("内文.txt");
    assert!(moved_inner.is_file(), "the folder moved with contents");
    assert!(!dir.path().join("归档").exists());
    assert_eq!(moved.name().as_str(), "归档");

    let mut scope = UndoScope::new();
    scope.push(moved.into_transaction());
    let bin = NoBin;
    let template = locale_template("zh-CN");
    let context = UndoContext::new(&bin, &template).with_no_replace_rename(&TempNoReplaceRename);
    scope.undo(&context).expect("undo runs");
    assert!(
        dir.path().join("归档").join("内文.txt").is_file(),
        "the folder rolls back",
    );
    assert!(!moved_inner.exists());
}

#[test]
fn copying_a_folder_copies_the_tree_with_progress() {
    let dir = tempdir().expect("temporary directory");
    let (paths, root) = engine_with_root(dir.path());
    let source_root = dir.path().join("归档");
    let dest_parent_dir = dir.path().join("目标");
    fs::create_dir(&source_root).expect("source folder is created");
    fs::create_dir(&dest_parent_dir).expect("destination folder is created");
    fs::write(source_root.join("内文.txt"), "内文内容").expect("inner file written");
    fs::create_dir(source_root.join("嵌套")).expect("nested folder created");
    fs::write(source_root.join("嵌套").join("深层.txt"), "深层内容").expect("deep file written");
    let engine = FileOperationsEngine::new(&paths);
    let source = entry_target(&paths, &root, "归档");
    let dest_parent = entry_target(&paths, &root, "目标");

    let plain = ProgressRecorder::new();
    let copied = transfer_placed(
        &engine,
        &source,
        &dest_parent,
        PasteIntent::Copy,
        CollisionPolicy::Refuse,
        Some(&plain),
    );
    let copy_root = dest_parent_dir.join("归档");
    assert_eq!(copied.name().as_str(), "归档");
    assert_eq!(
        fs::read_to_string(copy_root.join("内文.txt")).expect("inner copy exists"),
        "内文内容",
    );
    assert_eq!(
        fs::read_to_string(copy_root.join("嵌套").join("深层.txt")).expect("deep copy exists"),
        "深层内容",
    );
    assert!(
        source_root.join("内文.txt").is_file(),
        "the source stays in place"
    );
    let snapshots = plain.snapshots();
    let last = snapshots.last().expect("progress snapshots exist");
    assert_eq!(
        last.entries_total, 4,
        "root plus inner folder plus two files"
    );
    assert_eq!(last.entries_done, 4);
    let transaction = copied.into_transaction();
    assert_eq!(transaction.operation(), UndoOperation::Copy);
    assert!(
        transaction.is_empty(),
        "copy products stay out of the undo stack"
    );
}

#[cfg(windows)]
#[test]
fn cross_volume_move_degrades_to_copy_and_delete_and_undo_restores() {
    let source_dir = tempdir().expect("temporary directory");
    let dest_dir = tempdir().expect("temporary directory");
    let Some(unc_dest) = unc_alias(dest_dir.path()) else {
        return;
    };
    if fs::read_dir(&unc_dest).is_err() {
        eprintln!("administrative drive share unavailable; skipping the cross-volume move");
        return;
    }

    let mut paths = PathEngine::new();
    let source_root = paths
        .register_root(source_dir.path())
        .expect("source root registers");
    let dest_root = paths.register_root(&unc_dest).expect("dest root registers");
    assert!(matches!(paths.roots()[1].1.kind(), RootKind::Unc { .. }));
    fs::write(source_dir.path().join("资料.txt"), "正文内容").expect("file is written");
    let engine = FileOperationsEngine::new(&paths);
    let source = entry_target(&paths, &source_root, "资料.txt");
    let dest = entry_target(&paths, &dest_root, "");

    let moved = engine
        .transfer(&source, &dest, PasteIntent::Move)
        .expect("the cross-volume move degrades instead of failing");
    let moved_path = unc_dest.join("资料.txt");
    assert!(
        !source_dir.path().join("资料.txt").exists(),
        "the source is deleted after the degraded move",
    );
    assert_eq!(
        fs::read_to_string(&moved_path).expect("the copy is readable"),
        "正文内容",
    );

    let mut scope = UndoScope::new();
    scope.push(moved.into_transaction());
    let bin = NoBin;
    let template = locale_template("zh-CN");
    let context = UndoContext::new(&bin, &template).with_no_replace_rename(&TempNoReplaceRename);
    let outcome = scope.undo(&context).expect("undo runs");
    assert!(outcome.skipped().is_empty());
    assert!(
        source_dir.path().join("资料.txt").is_file(),
        "the cross-volume rollback degrades the same way",
    );
    assert!(!moved_path.exists());
}

#[cfg(windows)]
#[test]
fn moving_a_folder_across_volumes_is_refused() {
    let source_dir = tempdir().expect("temporary directory");
    let dest_dir = tempdir().expect("temporary directory");
    let Some(unc_dest) = unc_alias(dest_dir.path()) else {
        return;
    };
    if fs::read_dir(&unc_dest).is_err() {
        eprintln!("administrative drive share unavailable; skipping the cross-volume move");
        return;
    }

    let mut paths = PathEngine::new();
    let source_root = paths
        .register_root(source_dir.path())
        .expect("source root registers");
    let dest_root = paths.register_root(&unc_dest).expect("dest root registers");
    fs::create_dir(source_dir.path().join("归档")).expect("folder is created");
    let engine = FileOperationsEngine::new(&paths);
    let source = entry_target(&paths, &source_root, "归档");
    let dest = entry_target(&paths, &dest_root, "");

    let error = engine
        .transfer(&source, &dest, PasteIntent::Move)
        .expect_err("cross-volume folder moves are refused");
    assert!(matches!(error, OperationsError::FolderCrossVolume { .. }));
    assert_eq!(
        error.message_key(),
        MessageKey::OPERATIONS_FOLDER_CROSS_VOLUME,
    );
    assert!(
        source_dir.path().join("归档").is_dir(),
        "refusal keeps the folder"
    );
}

/// Records progress snapshots; flips its own cancel flag after the first
/// snapshot so the transfer is cancelled between entries deterministically.
struct CancelAfterFirstObserver {
    snapshots: RefCell<Vec<TransferProgress>>,
    cancel_after_first: Cell<bool>,
}

impl CancelAfterFirstObserver {
    fn new() -> Self {
        Self {
            snapshots: RefCell::new(Vec::new()),
            cancel_after_first: Cell::new(false),
        }
    }
}

impl TransferObserver for CancelAfterFirstObserver {
    fn on_progress(&self, progress: TransferProgress) {
        let count = {
            let mut snapshots = self.snapshots.borrow_mut();
            snapshots.push(progress);
            snapshots.len()
        };
        if count == 1 {
            self.cancel_after_first.set(true);
        }
    }
}

/// Plain progress recorder without cancellation side effects.
struct ProgressRecorder {
    snapshots: RefCell<Vec<TransferProgress>>,
}

impl ProgressRecorder {
    fn new() -> Self {
        Self {
            snapshots: RefCell::new(Vec::new()),
        }
    }

    fn snapshots(&self) -> Vec<TransferProgress> {
        self.snapshots.borrow().clone()
    }
}

impl TransferObserver for ProgressRecorder {
    fn on_progress(&self, progress: TransferProgress) {
        self.snapshots.borrow_mut().push(progress);
    }
}

#[test]
fn auto_rename_picks_the_smallest_free_numbered_suffix() {
    let dir = tempdir().expect("temporary directory");
    let (paths, root) = transfer_fixture(dir.path());
    fs::write(dir.path().join("归档").join("资料.txt"), "占位").expect("occupant written");
    let engine = FileOperationsEngine::new(&paths);
    let source = entry_target(&paths, &root, "资料.txt");
    let dest = entry_target(&paths, &root, "归档");

    let copied = transfer_placed(
        &engine,
        &source,
        &dest,
        PasteIntent::Copy,
        CollisionPolicy::AutoRename,
        None,
    );
    assert_eq!(copied.name().as_str(), "资料 (2).txt");
    assert_eq!(
        fs::read_to_string(dir.path().join("归档").join("资料 (2).txt")).expect("the copy exists"),
        "正文内容",
    );
    assert!(
        dir.path().join("资料.txt").is_file(),
        "the source stays in place",
    );
    assert_eq!(
        fs::read_to_string(dir.path().join("归档").join("资料.txt")).expect("occupant intact"),
        "占位",
        "the occupant is never replaced",
    );
}

#[test]
fn auto_rename_sequence_skips_taken_suffixes() {
    let dir = tempdir().expect("temporary directory");
    let (paths, root) = transfer_fixture(dir.path());
    let archive = dir.path().join("归档");
    fs::write(archive.join("资料.txt"), "占位一").expect("occupant written");
    fs::write(archive.join("资料 (2).txt"), "占位二").expect("suffix written");
    let engine = FileOperationsEngine::new(&paths);
    let source = entry_target(&paths, &root, "资料.txt");
    let dest = entry_target(&paths, &root, "归档");

    let copied = transfer_placed(
        &engine,
        &source,
        &dest,
        PasteIntent::Move,
        CollisionPolicy::AutoRename,
        None,
    );
    assert_eq!(copied.name().as_str(), "资料 (3).txt");
    assert!(
        !dir.path().join("资料.txt").exists(),
        "the move took the source away",
    );
    assert_eq!(
        fs::read_to_string(archive.join("资料 (3).txt")).expect("the moved entry exists"),
        "正文内容",
    );
}

#[test]
fn scenario_case_notifications_report_progress_and_cancel() {
    let dir = tempdir().expect("temporary directory");
    let (paths, root) = engine_with_root(dir.path());
    let source_root = dir.path().join("源夹");
    fs::create_dir(&source_root).expect("source folder is created");
    for i in 0..6 {
        fs::write(source_root.join(format!("文件{i}.txt")), "内容").expect("file written");
    }
    let engine = FileOperationsEngine::new(&paths);
    fs::create_dir(dir.path().join("目标")).expect("destination folder is created");
    let source = entry_target(&paths, &root, "源夹");
    let dest_parent = entry_target(&paths, &root, "目标");

    // Cancel fires between entries, right after the first progress snapshot.
    let recorder = CancelAfterFirstObserver::new();
    let run = TransferRun {
        allow_permanent_overwrite: false,
        observer: Some(&recorder),
        is_cancelled: &|| recorder.cancel_after_first.get(),
    };
    let error = engine
        .transfer_with(
            &source,
            &dest_parent,
            PasteIntent::Copy,
            CollisionPolicy::Refuse,
            &run,
        )
        .expect_err("the cancelled copy reports cancellation");
    assert!(
        matches!(error, OperationsError::Cancelled { .. }),
        "unexpected variant: {error:?}"
    );
    assert_eq!(error.message_key(), MessageKey::OPERATIONS_CANCELLED);
    assert!(
        !recorder.snapshots.borrow().is_empty(),
        "progress was reported before the cancel landed",
    );
    assert!(
        !dir.path().join("目标").join("源夹").exists(),
        "no half copy is left behind",
    );
    assert!(
        source_root.join("文件5.txt").is_file(),
        "the source folder is untouched",
    );

    // The same copy without cancellation completes with full progress.
    let plain = ProgressRecorder::new();
    let completed = transfer_placed(
        &engine,
        &source,
        &dest_parent,
        PasteIntent::Copy,
        CollisionPolicy::Refuse,
        Some(&plain),
    );
    assert_eq!(completed.name().as_str(), "源夹");
    let snapshots = plain.snapshots();
    let last = snapshots.last().expect("progress snapshots exist");
    assert_eq!(last.entries_total, 7, "one folder plus six files");
    assert_eq!(last.entries_done, 7);
    assert!(last.bytes_total > 0 && last.bytes_done == last.bytes_total);
    for pair in snapshots.windows(2) {
        assert!(
            pair[0].entries_done < pair[1].entries_done,
            "progress is monotonic between entries",
        );
    }
    assert!(dir.path().join("源夹").join("文件0.txt").is_file());
    assert!(
        dir.path()
            .join("目标")
            .join("源夹")
            .join("文件3.txt")
            .is_file()
    );
}

#[test]
fn scenario_case_conflict_rename_produces_predictable_name() {
    let dir = tempdir().expect("temporary directory");
    let (paths, root) = transfer_fixture(dir.path());
    let engine = FileOperationsEngine::new(&paths);
    let source = entry_target(&paths, &root, "资料.txt");
    let dest = entry_target(&paths, &root, "归档");
    fs::write(dir.path().join("归档").join("资料.txt"), "旧副本内容")
        .expect("occupant is pre-placed");

    // Repeated pastes of the same source produce a deterministic suffix
    // sequence: (2), then (3), regardless of resolution order.
    let first = transfer_placed(
        &engine,
        &source,
        &dest,
        PasteIntent::Copy,
        CollisionPolicy::AutoRename,
        None,
    );
    assert_eq!(first.name().as_str(), "资料 (2).txt");
    let second = transfer_placed(
        &engine,
        &source,
        &dest,
        PasteIntent::Copy,
        CollisionPolicy::AutoRename,
        None,
    );
    assert_eq!(second.name().as_str(), "资料 (3).txt");
    let archive = dir.path().join("归档");
    assert_eq!(
        fs::read_to_string(archive.join("资料 (2).txt")).expect("first copy exists"),
        "正文内容",
    );
    assert_eq!(
        fs::read_to_string(archive.join("资料 (3).txt")).expect("second copy exists"),
        "正文内容",
    );
    assert!(
        dir.path().join("资料.txt").is_file(),
        "the source stays in place"
    );
}

#[test]
fn create_folder_auto_picks_the_next_free_suffix_when_occupied() {
    let dir = tempdir().expect("temporary directory");
    fs::create_dir(dir.path().join("新建资料夹")).expect("occupant folder is pre-placed");
    let (paths, root) = engine_with_root(dir.path());
    let engine = FileOperationsEngine::new(&paths);
    let parent = parent_target(&paths, &root);

    let created = engine
        .create_folder_auto(&parent, "新建资料夹")
        .expect("the fallback suffix is picked");
    assert_eq!(created.name().as_str(), "新建资料夹 (2)");
    assert!(dir.path().join("新建资料夹 (2)").is_dir());
    assert!(created.into_transaction().operation() == UndoOperation::CreateFolder);
}

#[test]
fn create_file_auto_keeps_the_extension_in_the_fallback_suffix() {
    let dir = tempdir().expect("temporary directory");
    fs::write(dir.path().join("笔记.txt"), b"occupied").expect("occupant file is pre-placed");
    let (paths, root) = engine_with_root(dir.path());
    let engine = FileOperationsEngine::new(&paths);
    let parent = parent_target(&paths, &root);

    let created = engine
        .create_file_auto(&parent, "笔记.txt")
        .expect("the fallback suffix is picked");
    assert_eq!(created.name().as_str(), "笔记 (2).txt");
    assert!(dir.path().join("笔记 (2).txt").is_file());
}

#[test]
fn create_auto_variants_still_reject_invalid_names() {
    let dir = tempdir().expect("temporary directory");
    let (paths, root) = engine_with_root(dir.path());
    let engine = FileOperationsEngine::new(&paths);
    let parent = parent_target(&paths, &root);

    for name in ["CON.txt", ""] {
        let error = engine
            .create_folder_auto(&parent, name)
            .expect_err("invalid names are rejected without a fallback");
        assert!(matches!(error, OperationsError::InvalidName { .. }));
    }
    assert_eq!(
        fs::read_dir(dir.path()).expect("root is readable").count(),
        0
    );
}

#[test]
fn create_auto_uses_the_requested_name_when_it_is_free() {
    let dir = tempdir().expect("temporary directory");
    let (paths, root) = engine_with_root(dir.path());
    let engine = FileOperationsEngine::new(&paths);
    let parent = parent_target(&paths, &root);

    let created = engine
        .create_folder_auto(&parent, "唯一的名字")
        .expect("the free name is used unchanged");
    assert_eq!(created.name().as_str(), "唯一的名字");
    assert!(dir.path().join("唯一的名字").is_dir());
}

// --- Overwrite collisions and batch paste (ADR-0004) ---

/// Filesystem-backed stand-in for the host overwrite-staging capability:
/// occupants are renamed into a staging directory and restored by moving
/// back, mirroring the session area without its capacity rules.
struct TempOverwriteStage {
    stage_dir: PathBuf,
    next_token: AtomicU32,
}

impl TempOverwriteStage {
    fn new(root: &Path) -> Self {
        let stage_dir = root.join("stage");
        fs::create_dir_all(&stage_dir).expect("staging directory is created");
        Self {
            stage_dir,
            next_token: AtomicU32::new(1),
        }
    }

    fn staged_count(&self) -> usize {
        fs::read_dir(&self.stage_dir)
            .expect("staging directory is readable")
            .count()
    }

    fn staged_target(&self, staged: &StagedOverwrite) -> PathBuf {
        self.stage_dir.join(staged.token())
    }
}

impl OverwriteStageSink for TempOverwriteStage {
    fn stage(&self, occupant: &Path) -> Result<StagedOverwrite, io::Error> {
        let token = format!("ovw-{}", self.next_token.fetch_add(1, Ordering::SeqCst));
        fs::rename(occupant, self.stage_dir.join(&token))?;
        Ok(StagedOverwrite::new(token))
    }

    fn restore(&self, staged: &StagedOverwrite, target: &Path) -> Result<(), io::Error> {
        fs::rename(self.staged_target(staged), target)
    }

    fn discard(&self, staged: &StagedOverwrite) {
        let _ = fs::remove_file(self.staged_target(staged));
    }
}

/// Scope slot mirroring the host release behavior: an undone or evicted
/// transaction's staged backups are discarded so the area cannot leak. The
/// slot owns the area through an `Arc` because the scope requires `'static`.
struct StageSlot(std::sync::Arc<TempOverwriteStage>);

impl OverwriteStaging for StageSlot {
    fn release(&mut self, transaction: &Transaction) {
        for step in transaction.steps() {
            if let UndoStep::Overwrote { staged, .. } = step {
                OverwriteStageSink::discard(self.0.as_ref(), staged);
            }
        }
    }
}

/// Engine with a fixed-medium probe, a real recycle sink, and the real-I/O
/// staging sink: the replace path stages occupants for undoable overwrites.
fn overwrite_engine<'a>(
    paths: &'a PathEngine,
    probe: &'a ConstantMediumProbe,
    sink: &'a TempRecycleSink,
    stage: &'a TempOverwriteStage,
) -> FileOperationsEngine<'a> {
    FileOperationsEngine::new(paths)
        .with_media_probe(probe)
        .with_recycle_sink(sink)
        .with_overwrite_stage_sink(stage)
}

/// A batch of one occupied destination per source, all answered alike.
fn occupied_batch_fixture(
    dir: &Path,
) -> (
    PathEngine,
    RootId,
    Vec<DirTarget>,
    DirTarget,
    std::path::PathBuf,
    std::path::PathBuf,
) {
    let (paths, root) = engine_with_root(dir);
    let sources_dir = dir.join("源");
    let archive = dir.join("归档");
    fs::create_dir(&sources_dir).expect("source folder is created");
    fs::create_dir(&archive).expect("destination folder is created");
    let mut sources = Vec::new();
    for name in ["一.txt", "二.txt", "三.txt"] {
        fs::write(sources_dir.join(name), format!("{name} 的新内容")).expect("source is written");
        fs::write(archive.join(name), "旧内容").expect("occupant is written");
        sources.push(entry_target(&paths, &root, &format!("源/{name}")));
    }
    let dest = entry_target(&paths, &root, "归档");
    (paths, root, sources, dest, sources_dir, archive)
}

#[test]
fn a_replace_paste_stages_the_occupant_and_the_undo_step_restores_it() {
    let dir = tempdir().expect("temporary directory");
    let (paths, root) = transfer_fixture(dir.path());
    let probe = ConstantMediumProbe(MediaKind::Fixed);
    let sink = TempRecycleSink::new(dir.path());
    let stage = TempOverwriteStage::new(dir.path());
    let engine = overwrite_engine(&paths, &probe, &sink, &stage);
    let occupant = dir.path().join("归档").join("资料.txt");
    fs::write(&occupant, "旧内容").expect("occupant is pre-placed");
    let source = entry_target(&paths, &root, "资料.txt");
    let dest = entry_target(&paths, &root, "归档");
    let run = TransferRun {
        allow_permanent_overwrite: false,
        observer: None,
        is_cancelled: &|| false,
    };

    let placed = match engine
        .transfer_with(
            &source,
            &dest,
            PasteIntent::Copy,
            CollisionPolicy::Replace,
            &run,
        )
        .expect("the replace commits")
    {
        TransferStep::Placed(entry) => entry,
        TransferStep::Skipped(_) => unreachable!("replace never skips"),
    };

    assert_eq!(
        fs::read_to_string(&occupant).expect("incoming replaced the occupant"),
        "正文内容"
    );
    assert_eq!(stage.staged_count(), 1, "the occupant was moved aside");
    let transaction = placed.into_transaction();
    assert_eq!(
        transaction.steps().len(),
        1,
        "the overwrite is one undo step"
    );

    // The step's backup restores the occupant content; the copy product
    // itself stays at the destination (ADR-0004: the copy product is never
    // undone, only the replaced occupant comes back).
    let UndoStep::Overwrote { staged, .. } = &transaction.steps()[0] else {
        unreachable!("a replace transaction holds an overwrite step");
    };
    let restored = dir.path().join("归档").join("恢复.txt");
    stage
        .restore(staged, &restored)
        .expect("the backup restores");
    assert_eq!(
        fs::read_to_string(&restored).expect("restored occupant reads"),
        "旧内容"
    );
    assert_eq!(stage.staged_count(), 0, "restore consumes the backup");
}

#[test]
fn a_replace_without_a_staging_capability_is_refused() {
    let dir = tempdir().expect("temporary directory");
    let (paths, root) = transfer_fixture(dir.path());
    let probe = ConstantMediumProbe(MediaKind::Fixed);
    let sink = TempRecycleSink::new(dir.path());
    let engine = FileOperationsEngine::new(&paths)
        .with_media_probe(&probe)
        .with_recycle_sink(&sink);
    let occupant = dir.path().join("归档").join("资料.txt");
    fs::write(&occupant, "占位").expect("occupant is pre-placed");
    let source = entry_target(&paths, &root, "资料.txt");
    let dest = entry_target(&paths, &root, "归档");
    let run = TransferRun {
        allow_permanent_overwrite: false,
        observer: None,
        is_cancelled: &|| false,
    };

    let error = engine
        .transfer_with(
            &source,
            &dest,
            PasteIntent::Copy,
            CollisionPolicy::Replace,
            &run,
        )
        .expect_err("the replace is refused without a staging capability");
    assert!(matches!(
        error,
        OperationsError::CapabilityUnavailable { .. }
    ));
    assert_eq!(
        fs::read_to_string(&occupant).expect("occupant intact"),
        "占位",
        "the occupant is untouched"
    );
}

#[test]
fn a_skip_paste_leaves_both_sides_untouched() {
    let dir = tempdir().expect("temporary directory");
    let (paths, root) = transfer_fixture(dir.path());
    let engine = FileOperationsEngine::new(&paths);
    fs::write(dir.path().join("归档").join("资料.txt"), "占位").expect("occupant is pre-placed");
    let source = entry_target(&paths, &root, "资料.txt");
    let dest = entry_target(&paths, &root, "归档");
    let run = TransferRun {
        allow_permanent_overwrite: false,
        observer: None,
        is_cancelled: &|| false,
    };

    let step = engine
        .transfer_with(
            &source,
            &dest,
            PasteIntent::Move,
            CollisionPolicy::Skip,
            &run,
        )
        .expect("the skip resolves without an error");

    let TransferStep::Skipped(skipped) = step else {
        unreachable!("the skip policy produces a skipped step");
    };
    assert_eq!(skipped.name().as_str(), "资料.txt");
    assert_eq!(
        fs::read_to_string(dir.path().join("归档").join("资料.txt")).expect("occupant intact"),
        "占位"
    );
    assert!(
        dir.path().join("资料.txt").is_file(),
        "the source stays in place"
    );
}

#[test]
fn a_network_destination_refuses_replace_without_the_permanent_flag_and_purges_with_it() {
    let dir = tempdir().expect("temporary directory");
    let (paths, root) = transfer_fixture(dir.path());
    let probe = ConstantMediumProbe(MediaKind::Network);
    let sink = TempRecycleSink::new(dir.path());
    let engine = FileOperationsEngine::new(&paths)
        .with_media_probe(&probe)
        .with_recycle_sink(&sink);
    let occupant = dir.path().join("归档").join("资料.txt");
    fs::write(&occupant, "旧内容").expect("occupant is pre-placed");
    let source = entry_target(&paths, &root, "资料.txt");
    let dest = entry_target(&paths, &root, "归档");

    let refused_run = TransferRun {
        allow_permanent_overwrite: false,
        observer: None,
        is_cancelled: &|| false,
    };
    let error = engine
        .transfer_with(
            &source,
            &dest,
            PasteIntent::Copy,
            CollisionPolicy::Replace,
            &refused_run,
        )
        .expect_err("an irreversible overwrite needs the confirmation flag");
    assert_eq!(error.message_key(), MessageKey::OPERATIONS_IRREVERSIBLE);
    assert_eq!(
        fs::read_to_string(&occupant).expect("occupant intact"),
        "旧内容"
    );

    let confirmed_run = TransferRun {
        allow_permanent_overwrite: true,
        observer: None,
        is_cancelled: &|| false,
    };
    let placed = match engine
        .transfer_with(
            &source,
            &dest,
            PasteIntent::Copy,
            CollisionPolicy::Replace,
            &confirmed_run,
        )
        .expect("the confirmed overwrite commits")
    {
        TransferStep::Placed(entry) => entry,
        TransferStep::Skipped(_) => unreachable!("replace never skips"),
    };
    assert_eq!(
        sink.purged_paths(),
        vec![occupant.clone()],
        "the occupant was purged permanently"
    );
    assert_eq!(
        fs::read_to_string(&occupant).expect("incoming replaced the occupant"),
        "正文内容"
    );
    assert!(
        placed.into_transaction().steps().is_empty(),
        "a purged overwrite carries no undo step"
    );
}

#[test]
fn a_batch_replace_with_apply_to_remaining_answers_later_conflicts_without_asking() {
    let dir = tempdir().expect("temporary directory");
    let (paths, _root, sources, dest, _sources_dir, archive) = occupied_batch_fixture(dir.path());
    let probe = ConstantMediumProbe(MediaKind::Fixed);
    let sink = TempRecycleSink::new(dir.path());
    let stage = TempOverwriteStage::new(dir.path());
    let engine = overwrite_engine(&paths, &probe, &sink, &stage);
    let asked = Cell::new(0usize);
    let mut decide = |_info: &ConflictInfo| -> CollisionDecision {
        asked.set(asked.get() + 1);
        CollisionDecision {
            action: CollisionAnswer::Replace,
            apply_to_remaining: true,
        }
    };
    let recorder = ProgressRecorder::new();
    let run = TransferRun {
        allow_permanent_overwrite: false,
        observer: Some(&recorder),
        is_cancelled: &|| false,
    };

    let report = engine
        .transfer_batch(&sources, &dest, PasteIntent::Copy, &run, &mut decide)
        .expect("the batch commits");

    assert_eq!(
        asked.get(),
        1,
        "apply-to-remaining answers later conflicts without asking"
    );
    assert_eq!(report.transferred().len(), 3);
    assert!(report.skipped().is_empty());
    assert!(report.failures().is_empty());
    assert_eq!(report.cancelled_unprocessed(), 0);
    for name in ["一.txt", "二.txt", "三.txt"] {
        assert_eq!(
            fs::read_to_string(archive.join(name)).expect("the replaced occupant reads"),
            format!("{name} 的新内容")
        );
    }
    assert_eq!(
        stage.staged_count(),
        3,
        "every replaced occupant has a backup"
    );
    let transaction = report.into_transaction();
    assert_eq!(transaction.completion(), TransactionCompletion::Complete);
    assert_eq!(
        transaction.steps().len(),
        3,
        "one overwrite step per replaced occupant"
    );
    let snapshots = recorder.snapshots();
    let last = snapshots.last().expect("progress was reported");
    assert_eq!(
        last.entries_total, 3,
        "merged totals accumulate across sources"
    );
    assert_eq!(last.entries_done, 3);
}

#[test]
fn a_batch_keep_both_answer_renames_the_product_and_keeps_the_occupant() {
    let dir = tempdir().expect("temporary directory");
    let (paths, _root, sources, dest, _sources_dir, archive) = occupied_batch_fixture(dir.path());
    let engine = FileOperationsEngine::new(&paths);
    let asked = Cell::new(0usize);
    let mut decide = |_info: &ConflictInfo| -> CollisionDecision {
        asked.set(asked.get() + 1);
        CollisionDecision {
            action: CollisionAnswer::KeepBoth,
            apply_to_remaining: false,
        }
    };
    let run = TransferRun {
        allow_permanent_overwrite: false,
        observer: None,
        is_cancelled: &|| false,
    };

    let report = engine
        .transfer_batch(&sources, &dest, PasteIntent::Copy, &run, &mut decide)
        .expect("the batch commits");

    assert_eq!(
        asked.get(),
        3,
        "without apply-to-remaining every conflict asks"
    );
    assert_eq!(report.transferred().len(), 3);
    assert_eq!(report.transferred()[0].name().as_str(), "一 (2).txt");
    assert_eq!(report.transferred()[1].name().as_str(), "二 (2).txt");
    assert_eq!(report.transferred()[2].name().as_str(), "三 (2).txt");
    assert!(report.skipped().is_empty());
    assert!(report.failures().is_empty());
    for name in ["一.txt", "二.txt", "三.txt"] {
        assert_eq!(
            fs::read_to_string(archive.join(name)).expect("occupant intact"),
            "旧内容"
        );
    }
    let transaction = report.into_transaction();
    assert_eq!(transaction.completion(), TransactionCompletion::Complete);
    assert!(
        transaction.steps().is_empty(),
        "copy products carry no undo step"
    );
}

#[test]
fn a_batch_cancel_answer_stops_the_run_and_counts_the_unprocessed() {
    let dir = tempdir().expect("temporary directory");
    let (paths, _root, sources, dest, sources_dir, archive) = occupied_batch_fixture(dir.path());
    let engine = FileOperationsEngine::new(&paths);
    let mut decide = |_info: &ConflictInfo| -> CollisionDecision {
        CollisionDecision {
            action: CollisionAnswer::CancelRemaining,
            apply_to_remaining: false,
        }
    };
    let run = TransferRun {
        allow_permanent_overwrite: false,
        observer: None,
        is_cancelled: &|| false,
    };

    let report = engine
        .transfer_batch(&sources, &dest, PasteIntent::Copy, &run, &mut decide)
        .expect("the cancel decision returns a report");

    assert_eq!(
        report.cancelled_unprocessed(),
        3,
        "the undecided entry and the remaining ones count as cancelled"
    );
    assert!(report.transferred().is_empty());
    assert!(report.skipped().is_empty());
    assert!(report.failures().is_empty());
    let transaction = report.into_transaction();
    assert_eq!(transaction.completion(), TransactionCompletion::Partial);
    assert!(transaction.steps().is_empty());
    for name in ["一.txt", "二.txt", "三.txt"] {
        assert_eq!(
            fs::read_to_string(archive.join(name)).expect("occupant intact"),
            "旧内容"
        );
        assert!(
            sources_dir.join(name).is_file(),
            "the source stays in place"
        );
    }
}

#[test]
fn a_batch_failure_does_not_abort_the_remaining_entries() {
    let dir = tempdir().expect("temporary directory");
    let (paths, root) = engine_with_root(dir.path());
    fs::write(dir.path().join("资料.txt"), "正文内容").expect("source is written");
    fs::create_dir(dir.path().join("归档")).expect("destination folder is created");
    let engine = FileOperationsEngine::new(&paths);
    // The registered root itself is not a transferable entry and fails the
    // first batch entry; the real entry after it still runs.
    let sources = vec![
        parent_target(&paths, &root),
        entry_target(&paths, &root, "资料.txt"),
    ];
    let dest = entry_target(&paths, &root, "归档");
    let mut decide = |_info: &ConflictInfo| -> CollisionDecision {
        panic!("a free destination never asks for a decision")
    };
    let run = TransferRun {
        allow_permanent_overwrite: false,
        observer: None,
        is_cancelled: &|| false,
    };

    let report = engine
        .transfer_batch(&sources, &dest, PasteIntent::Copy, &run, &mut decide)
        .expect("the batch returns a report");

    assert_eq!(report.failures().len(), 1);
    assert_eq!(report.failures()[0].reason, MessageKey::OPERATIONS_CONFLICT);
    assert_eq!(report.transferred().len(), 1);
    assert_eq!(report.transferred()[0].name().as_str(), "资料.txt");
    assert!(report.skipped().is_empty());
    assert!(dir.path().join("归档").join("资料.txt").is_file());
    let transaction = report.into_transaction();
    assert_eq!(transaction.completion(), TransactionCompletion::Partial);
}

#[test]
fn a_batch_cancel_between_entries_aborts_the_run_with_an_error() {
    let dir = tempdir().expect("temporary directory");
    let (paths, _root, sources, dest, sources_dir, archive) = occupied_batch_fixture(dir.path());
    let engine = FileOperationsEngine::new(&paths);
    // The cancel check runs before the loop, at the first loop top, at the
    // entry transfer's own pre-copy check, and after the first copy; the
    // fifth call cancels at the second loop top, aborting the batch before
    // it starts entry 2.
    let checks = Cell::new(0usize);
    let mut decide = |_info: &ConflictInfo| -> CollisionDecision {
        CollisionDecision {
            action: CollisionAnswer::KeepBoth,
            apply_to_remaining: false,
        }
    };
    let run = TransferRun {
        allow_permanent_overwrite: false,
        observer: None,
        is_cancelled: &|| {
            checks.set(checks.get() + 1);
            checks.get() > 4
        },
    };

    let error = engine
        .transfer_batch(&sources, &dest, PasteIntent::Copy, &run, &mut decide)
        .expect_err("a cancel between entries aborts the batch");

    assert!(matches!(error, OperationsError::Cancelled { .. }));
    assert_eq!(error.message_key(), MessageKey::OPERATIONS_CANCELLED);
    // The first entry landed before the cancel and no report is produced;
    // the second entry never started, leaving its occupant untouched.
    assert!(archive.join("一 (2).txt").is_file());
    assert!(!archive.join("二 (2).txt").exists());
    assert_eq!(
        fs::read_to_string(archive.join("二.txt")).expect("occupant intact"),
        "旧内容"
    );
    assert!(sources_dir.join("二.txt").is_file());
}

#[test]
fn an_undone_batch_move_overwrite_restores_occupants_and_discards_the_backups() {
    let dir = tempdir().expect("temporary directory");
    let (paths, _root, sources, dest, sources_dir, archive) = occupied_batch_fixture(dir.path());
    let probe = ConstantMediumProbe(MediaKind::Fixed);
    let sink = TempRecycleSink::new(dir.path());
    let stage = std::sync::Arc::new(TempOverwriteStage::new(dir.path()));
    let engine = FileOperationsEngine::new(&paths)
        .with_media_probe(&probe)
        .with_recycle_sink(&sink)
        .with_overwrite_stage_sink(stage.as_ref());
    let mut decide = |_info: &ConflictInfo| -> CollisionDecision {
        CollisionDecision {
            action: CollisionAnswer::Replace,
            apply_to_remaining: true,
        }
    };
    let run = TransferRun {
        allow_permanent_overwrite: false,
        observer: None,
        is_cancelled: &|| false,
    };

    let report = engine
        .transfer_batch(&sources, &dest, PasteIntent::Move, &run, &mut decide)
        .expect("the batch commits");
    assert_eq!(report.transferred().len(), 3);

    let template = locale_template("zh-CN");
    let mut scope = UndoScope::new();
    scope.set_overwrite_staging(Box::new(StageSlot(std::sync::Arc::clone(&stage))));
    scope.push(report.into_transaction());
    let context = UndoContext::new(&sink, &template)
        .with_no_replace_rename(&TempNoReplaceRename)
        .with_overwrite_stage(stage.as_ref());
    let outcome = scope.undo(&context).expect("undo runs");

    assert!(outcome.skipped().is_empty());
    assert!(
        outcome.conflict_renames().is_empty(),
        "the freed targets restore cleanly"
    );
    // Each entry contributes an overwrite step (the occupant) and a move
    // step (the product), so the rollback reports all six entry ids.
    assert_eq!(outcome.rolled_back().len(), 6);
    for name in ["一.txt", "二.txt", "三.txt"] {
        assert_eq!(
            fs::read_to_string(archive.join(name)).expect("the occupant is back"),
            "旧内容"
        );
        assert_eq!(
            fs::read_to_string(sources_dir.join(name)).expect("the product moved back"),
            format!("{name} 的新内容")
        );
    }
    assert_eq!(stage.staged_count(), 0, "the backups were discarded");
    assert_eq!(scope.depth(), 0);
}

#[test]
fn a_popped_overwrite_keeps_its_backup_until_the_rollback_reports() {
    let dir = tempdir().expect("temporary directory");
    let (paths, root) = transfer_fixture(dir.path());
    let probe = ConstantMediumProbe(MediaKind::Fixed);
    let sink = TempRecycleSink::new(dir.path());
    let stage = std::sync::Arc::new(TempOverwriteStage::new(dir.path()));
    let engine = FileOperationsEngine::new(&paths)
        .with_media_probe(&probe)
        .with_recycle_sink(&sink)
        .with_overwrite_stage_sink(stage.as_ref());
    let occupant = dir.path().join("归档").join("资料.txt");
    fs::write(&occupant, "旧内容").expect("occupant is pre-placed");
    let source = entry_target(&paths, &root, "资料.txt");
    let dest = entry_target(&paths, &root, "归档");
    let run = TransferRun {
        allow_permanent_overwrite: false,
        observer: None,
        is_cancelled: &|| false,
    };
    let placed = match engine
        .transfer_with(
            &source,
            &dest,
            PasteIntent::Copy,
            CollisionPolicy::Replace,
            &run,
        )
        .expect("the replace commits")
    {
        TransferStep::Placed(entry) => entry,
        TransferStep::Skipped(_) => unreachable!("replace never skips"),
    };

    // Production undo chain (ADR-0007): the use case pops the transaction
    // before the port rolls it back on the background executor, so the popped
    // backup must stay staged until the rollback has reported. Releasing at
    // pop time would delete the backup the restore still needs.
    let template = locale_template("zh-CN");
    let mut scope = UndoScope::new();
    scope.set_overwrite_staging(Box::new(StageSlot(std::sync::Arc::clone(&stage))));
    scope.push(placed.into_transaction());
    let popped = scope.pop_undo().expect("the transaction pops");
    assert_eq!(
        stage.staged_count(),
        1,
        "the popped transaction keeps its backup staged"
    );
    let context = UndoContext::new(&sink, &template)
        .with_no_replace_rename(&TempNoReplaceRename)
        .with_overwrite_stage(stage.as_ref());
    let outcome = winds_core::undo::roll_back_transaction(&popped, &context);
    assert!(outcome.skipped().is_empty(), "the occupant restores");
    assert_eq!(outcome.conflict_renames().len(), 1);
    assert_eq!(
        outcome.conflict_renames()[0].name.as_str(),
        "资料 (冲突恢复).txt"
    );
    assert_eq!(
        fs::read_to_string(&occupant).expect("the copy product stays"),
        "正文内容"
    );
    assert_eq!(
        fs::read_to_string(dir.path().join("归档").join("资料 (冲突恢复).txt"))
            .expect("the occupant comes back under the recovery name"),
        "旧内容"
    );
    scope.release_staging(&popped);
    assert_eq!(stage.staged_count(), 0, "the release leaves no backup");
}

#[test]
fn a_folder_occupant_is_refused_on_every_medium_even_with_the_permanent_flag() {
    let dir = tempdir().expect("temporary directory");
    let (paths, root) = transfer_fixture(dir.path());
    let probe = ConstantMediumProbe(MediaKind::Fixed);
    let sink = TempRecycleSink::new(dir.path());
    let stage = TempOverwriteStage::new(dir.path());
    let engine = overwrite_engine(&paths, &probe, &sink, &stage);
    let occupant = dir.path().join("归档").join("资料.txt");
    fs::create_dir_all(&occupant).expect("folder occupant is created");
    fs::write(occupant.join("内部.txt"), "内部内容").expect("nested file is written");
    let source = entry_target(&paths, &root, "资料.txt");
    let dest = entry_target(&paths, &root, "归档");
    let run = TransferRun {
        allow_permanent_overwrite: false,
        observer: None,
        is_cancelled: &|| false,
    };

    let error = engine
        .transfer_with(
            &source,
            &dest,
            PasteIntent::Copy,
            CollisionPolicy::Replace,
            &run,
        )
        .expect_err("a folder occupant is not replaced");
    assert!(matches!(error, OperationsError::Conflict { .. }));
    assert_eq!(
        fs::read_to_string(occupant.join("内部.txt")).expect("folder occupant intact"),
        "内部内容"
    );

    // The network medium purges behind the permanent flag, so the folder
    // refusal must hold there too: a silent recursive purge would destroy
    // the whole tree (ADR-0004).
    let other = tempdir().expect("temporary directory");
    let (network_paths, network_root) = transfer_fixture(other.path());
    let network = ConstantMediumProbe(MediaKind::Network);
    let network_bin = TempRecycleSink::new(other.path());
    let network_engine = FileOperationsEngine::new(&network_paths)
        .with_media_probe(&network)
        .with_recycle_sink(&network_bin);
    let network_occupant = other.path().join("归档").join("资料.txt");
    fs::create_dir_all(&network_occupant).expect("folder occupant is created");
    fs::write(network_occupant.join("内部.txt"), "内部内容").expect("nested file is written");
    let network_source = entry_target(&network_paths, &network_root, "资料.txt");
    let network_dest = entry_target(&network_paths, &network_root, "归档");
    let confirmed = TransferRun {
        allow_permanent_overwrite: true,
        observer: None,
        is_cancelled: &|| false,
    };

    let error = network_engine
        .transfer_with(
            &network_source,
            &network_dest,
            PasteIntent::Copy,
            CollisionPolicy::Replace,
            &confirmed,
        )
        .expect_err("a folder occupant is never purged");
    assert!(matches!(error, OperationsError::Conflict { .. }));
    assert!(
        network_bin.purged_paths().is_empty(),
        "the folder occupant is not purged"
    );
    assert!(network_occupant.is_dir());
}

#[test]
fn a_failed_transfer_compensates_the_staged_occupant_back_to_its_destination() {
    let dir = tempdir().expect("temporary directory");
    let (paths, root) = transfer_fixture(dir.path());
    let probe = ConstantMediumProbe(MediaKind::Fixed);
    let sink = TempRecycleSink::new(dir.path());
    let stage = TempOverwriteStage::new(dir.path());
    let engine = overwrite_engine(&paths, &probe, &sink, &stage);
    let occupant = dir.path().join("归档").join("资料.txt");
    fs::write(&occupant, "旧内容").expect("occupant is pre-placed");
    let source = entry_target(&paths, &root, "资料.txt");
    let dest = entry_target(&paths, &root, "归档");

    // Cancel fires after the single-file copy completed: the paste fails and
    // the product is removed, so the staged occupant must be back at its
    // destination instead of being stranded in the session area.
    let fired = std::cell::Cell::new(false);
    let run = TransferRun {
        allow_permanent_overwrite: false,
        observer: None,
        is_cancelled: &|| {
            if !fired.get() {
                fired.set(true);
                return false;
            }
            true
        },
    };

    let error = engine
        .transfer_with(
            &source,
            &dest,
            PasteIntent::Copy,
            CollisionPolicy::Replace,
            &run,
        )
        .expect_err("the cancelled paste fails");
    assert!(matches!(error, OperationsError::Cancelled { .. }));
    assert_eq!(
        fs::read_to_string(&occupant).expect("the occupant is compensated back"),
        "旧内容"
    );
    assert_eq!(stage.staged_count(), 0, "the backup was consumed");
}
