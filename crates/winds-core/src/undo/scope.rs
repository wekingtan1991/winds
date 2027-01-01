//! Per-window undo scope, rollback execution, and host capability contracts.

use std::collections::VecDeque;
use std::fmt;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use crate::contract::{EntryId, EntryName};
use crate::diagnostics::{DiagnosticContext, MessageKey, UserFacingError};
use crate::paths::extended_io_path;

use super::UndoError;
use super::naming::ConflictNameTemplate;
use super::transaction::{
    RecycleEntry, StagedOverwrite, Transaction, TransactionCompletion, UndoOperation, UndoStep,
};

/// Number of transactions one window's undo scope keeps (ADR-0004).
pub const UNDO_SCOPE_DEPTH: usize = 20;

/// Host capability that restores entries previously sent to the recycle bin.
///
/// Windows implementations live in the host platform layer and are injected at
/// startup (ADR-0009). The engine only calls it while rolling back a delete.
///
/// Rollback is real blocking I/O that the host schedules on a background
/// executor (ADR-0007), so capability objects must be transferable and
/// shareable across threads.
pub trait RecycleBin: Send + Sync {
    /// Restores `entry` from the recycle bin to `target` without replacing an
    /// existing entry.
    ///
    /// The restore must be non-replacing so an occupant that landed after the
    /// engine's target pre-check is never overwritten: return
    /// [`UndoError::Conflict`] when `target` is occupied,
    /// [`UndoError::EntryUnavailable`] when the recycle-bin item no longer
    /// exists, and [`UndoError::RollbackFailed`] for other restore errors.
    /// These variants map to distinct [`MessageKey`] skip reasons.
    fn restore(&self, entry: &RecycleEntry, target: &Path) -> Result<(), UndoError>;
}

/// Host capability for atomic, non-replacing moves during undo rollback.
///
/// Windows implements this with `SetFileInformationByHandle(FileRenameInfoEx)`
/// and flags that omit `FILE_RENAME_FLAG_REPLACE_IF_EXISTS`, so an occupant
/// that lands after the engine's target pre-check yields
/// [`io::ErrorKind::AlreadyExists`] instead of being overwritten. A
/// cross-volume move degrades to copy plus delete with an exclusive create,
/// never replacing a late occupant. The interface lives in core while the
/// Windows implementation lives in the host platform layer (ADR-0009).
///
/// Rollback runs on the host's background executor (ADR-0007), so capability
/// objects must be transferable and shareable across threads.
pub trait NoReplaceRename: Send + Sync {
    /// Moves `from` to `to` only while `to` stays free.
    ///
    /// Returns [`io::ErrorKind::AlreadyExists`] when `to` is occupied. On
    /// Windows, paths that differ only by case resolve to the same entry, so
    /// a case-only rename of `from` onto itself must be allowed rather than
    /// treated as an occupant conflict.
    fn rename_no_replace(&self, from: &Path, to: &Path) -> io::Result<()>;
}

/// Interface slot for the per-step undo budget (ADR-0004「单步上限」).
///
/// Estimating a step against the 4 MiB / 20000-entry limits and the
/// `undoDegraded` outcome land with the operations ticket. The scope asks this
/// slot before a transaction enters the stack; without an installed slot every
/// transaction is admitted. The slot object must be transferable across
/// threads because the scope may live on the host's background executor
/// (ADR-0007).
pub trait UndoStepBudget: Send + Sync {
    /// Returns whether `transaction` fits within the per-step budget.
    fn admits(&self, transaction: &Transaction) -> bool;
}

/// Host capability for the session overwrite staging area (ADR-0004「覆盖暂存区」).
///
/// When a paste replaces an occupied destination, the host moves the replaced
/// occupant aside through [`Self::stage`] so the overwrite stays undoable for
/// the session. The rollback restores a staged backup through [`Self::restore`]
/// and the undo scope releases unreachable backups through the notification
/// slot, which discards them via [`Self::discard`].
///
/// Windows implementations live in the host platform layer and are injected at
/// startup (ADR-0009). Staging and rollback are real blocking I/O that the
/// host schedules on a background executor (ADR-0007), so capability objects
/// must be transferable and shareable across threads.
pub trait OverwriteStageSink: Send + Sync {
    /// Moves the occupant at `path` aside into the staging area, returning the
    /// handle that identifies the staged backup.
    fn stage(&self, occupant: &Path) -> Result<StagedOverwrite, io::Error>;

    /// Restores the staged backup to `target` without replacing an existing
    /// entry: return an error whose kind is [`io::ErrorKind::AlreadyExists`]
    /// when `target` is occupied and [`io::ErrorKind::NotFound`] when the
    /// staged backup no longer exists.
    fn restore(&self, staged: &StagedOverwrite, target: &Path) -> Result<(), io::Error>;

    /// Drops the staged backup; the session cannot restore it anymore.
    fn discard(&self, staged: &StagedOverwrite);
}

/// Interface slot for the overwrite backup staging area (ADR-0004「覆盖暂存区」).
///
/// Capacity, expiry, FIFO eviction, and restore-from-staging behavior land with
/// the overwrite ticket. The scope notifies the slot when a transaction's
/// backups become unreachable: when its step is evicted from the stack, when
/// the step is undone or popped for a caller-scheduled rollback, or when the
/// budget rejects the transaction before it ever enters the stack. A
/// transaction popped and pushed back can be released again on its later undo,
/// so a repeated release must be a no-op. The slot object must be transferable
/// across threads because the scope may live on the host's background executor
/// (ADR-0007).
pub trait OverwriteStaging: Send + Sync {
    /// Releases the backups staged for `transaction`.
    fn release(&mut self, transaction: &Transaction);
}

/// Host inputs consumed while rolling back a transaction.
pub struct UndoContext<'a> {
    recycle_bin: &'a dyn RecycleBin,
    conflict_names: &'a ConflictNameTemplate,
    no_replace_rename: Option<&'a dyn NoReplaceRename>,
    overwrite_stage: Option<&'a dyn OverwriteStageSink>,
}

impl<'a> UndoContext<'a> {
    /// Creates a rollback context from the recycle-bin capability and the
    /// locale-resolved conflict-recovery name template.
    ///
    /// Without [`Self::with_no_replace_rename`], move and rename rollbacks are
    /// conservatively skipped rather than risking an overwriting rename.
    /// Without [`Self::with_overwrite_stage`], overwrite rollbacks are
    /// conservatively skipped as well.
    pub fn new(recycle_bin: &'a dyn RecycleBin, conflict_names: &'a ConflictNameTemplate) -> Self {
        Self {
            recycle_bin,
            conflict_names,
            no_replace_rename: None,
            overwrite_stage: None,
        }
    }

    /// Attaches the host atomic no-replace rename capability (ADR-0009).
    pub fn with_no_replace_rename(mut self, renamer: &'a dyn NoReplaceRename) -> Self {
        self.no_replace_rename = Some(renamer);
        self
    }

    /// Attaches the host overwrite staging capability (ADR-0004, ADR-0009).
    pub fn with_overwrite_stage(mut self, sink: &'a dyn OverwriteStageSink) -> Self {
        self.overwrite_stage = Some(sink);
        self
    }
}

/// Result of offering a transaction to an undo scope.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RecordOutcome {
    /// The transaction is now the newest undo step.
    Recorded,
    /// The transaction held no successful step and was not recorded.
    Empty,
    /// The per-step budget rejected the transaction, so it is not undoable.
    Degraded,
}

/// A restored entry that had to take the conflict-recovery name.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConflictRename {
    /// Logical identifier of the restored entry.
    pub entry_id: EntryId,
    /// Display name assigned to the restored entry.
    pub name: EntryName,
}

/// An entry that could not be rolled back and was skipped.
///
/// The domain error keeps the operation, path, and source for local diagnosis;
/// only [`reason`](Self::reason) is safe to show to users. `Debug` omits that
/// domain error so paths cannot leak through diagnostic dumps.
pub struct UndoSkipped {
    /// Logical identifier of the skipped entry.
    pub entry_id: EntryId,
    error: UndoError,
}

impl fmt::Debug for UndoSkipped {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("UndoSkipped")
            .field("entry_id", &self.entry_id)
            .field("reason", &self.reason())
            .finish_non_exhaustive()
    }
}

impl UndoSkipped {
    /// Returns the redacted reason for the skip, mapped to a locale key.
    pub fn reason(&self) -> MessageKey {
        self.error.message_key()
    }

    /// Returns the retained domain error for local diagnosis.
    pub fn error(&self) -> &UndoError {
        &self.error
    }
}

/// Result of rolling back the newest transaction in a scope.
///
/// Entries are identified with logical identifiers and display names, and only
/// [`conflict_renames`](Self::conflict_renames) and the redacted
/// [`UndoSkipped::reason`] keys are meant for the view layer. Skipped entries
/// keep their domain error, including the internal path, for local diagnosis
/// only; `Debug` renders only the redacted fields.
pub struct UndoOutcome {
    operation: UndoOperation,
    source_completion: TransactionCompletion,
    rolled_back: Vec<EntryId>,
    conflict_renames: Vec<ConflictRename>,
    skipped: Vec<UndoSkipped>,
}

impl UndoOutcome {
    /// Returns the operation kind of the undone transaction.
    pub fn operation(&self) -> UndoOperation {
        self.operation
    }

    /// Returns whether the undone transaction was complete or partial when recorded.
    pub fn source_completion(&self) -> TransactionCompletion {
        self.source_completion
    }

    /// Returns the entries whose rollback succeeded, in rollback order.
    pub fn rolled_back(&self) -> &[EntryId] {
        &self.rolled_back
    }

    /// Returns the restored entries that took the conflict-recovery name.
    pub fn conflict_renames(&self) -> &[ConflictRename] {
        &self.conflict_renames
    }

    /// Returns the entries skipped during rollback; read each reason through
    /// [`UndoSkipped::reason`].
    pub fn skipped(&self) -> &[UndoSkipped] {
        &self.skipped
    }
}

impl fmt::Debug for UndoOutcome {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("UndoOutcome")
            .field("operation", &self.operation)
            .field("source_completion", &self.source_completion)
            .field("rolled_back", &self.rolled_back)
            .field("conflict_renames", &self.conflict_renames)
            .field("skipped", &self.skipped)
            .finish()
    }
}

/// Per-window undo scope: a bounded stack of transactions for the session only.
///
/// Each window owns one scope shared by its tabs; the stack never persists, so
/// closing the window drops it (ADR-0004). A full scope evicts the oldest step.
pub struct UndoScope {
    transactions: VecDeque<Transaction>,
    step_budget: Option<Box<dyn UndoStepBudget>>,
    staging: Option<Box<dyn OverwriteStaging>>,
}

impl UndoScope {
    /// Creates an empty scope holding up to [`UNDO_SCOPE_DEPTH`] transactions.
    pub fn new() -> Self {
        Self {
            transactions: VecDeque::new(),
            step_budget: None,
            staging: None,
        }
    }

    /// Returns the number of transactions currently on the stack.
    pub fn depth(&self) -> usize {
        self.transactions.len()
    }

    /// Returns whether no transaction is available to undo.
    pub fn is_empty(&self) -> bool {
        self.transactions.is_empty()
    }

    /// Installs the per-step budget slot (ADR-0004「单步上限」).
    pub fn set_step_budget(&mut self, budget: Box<dyn UndoStepBudget>) {
        self.step_budget = Some(budget);
    }

    /// Installs the overwrite backup staging slot (ADR-0004「覆盖暂存区」).
    pub fn set_overwrite_staging(&mut self, staging: Box<dyn OverwriteStaging>) {
        self.staging = Some(staging);
    }

    /// Offers `transaction` as the newest undo step.
    ///
    /// A transaction without successful steps is ignored. When the per-step
    /// budget rejects it, nothing enters the stack, existing steps are kept,
    /// and any backups staged for it are released. When the stack is full, the
    /// oldest step is evicted before recording.
    pub fn push(&mut self, transaction: Transaction) -> RecordOutcome {
        if transaction.is_empty() {
            return RecordOutcome::Empty;
        }
        let admitted = self
            .step_budget
            .as_ref()
            .is_none_or(|budget| budget.admits(&transaction));
        if !admitted {
            return self.reject_transaction(transaction);
        }
        self.transactions.push_back(transaction);
        if self.transactions.len() > UNDO_SCOPE_DEPTH {
            let evicted = self.transactions.pop_front();
            if let Some(evicted) = &evicted
                && let Some(staging) = &mut self.staging
            {
                staging.release(evicted);
            }
        }
        RecordOutcome::Recorded
    }

    /// Rolls back the newest transaction and removes it from the stack.
    ///
    /// Returns `None` when the stack is empty. The popped step is never
    /// re-pushed, so there is no redo. Steps roll back in reverse order; entries
    /// that cannot be rolled back are skipped, and occupied targets receive the
    /// conflict-recovery name instead of overwriting existing entries.
    pub fn undo(&mut self, context: &UndoContext<'_>) -> Option<UndoOutcome> {
        let transaction = self.transactions.pop_back()?;
        let outcome = roll_back(&transaction, context);
        if let Some(staging) = &mut self.staging {
            staging.release(&transaction);
        }
        Some(outcome)
    }

    /// Removes the newest transaction from the stack without rolling it back.
    ///
    /// The rollback itself is blocking filesystem IO, so the host hands the
    /// popped transaction to a port that schedules the rollback on a
    /// background executor (ADR-0007). Its staged backups are kept until the
    /// rollback reports: releasing here would destroy the occupant backups
    /// the rollback still needs, so the use case calls
    /// [`Self::release_staging`] once the port returned. A transaction
    /// returned here stays the caller's responsibility: pushing it back
    /// restores the stack in its original position (newest) with the staged
    /// backups intact, which is how the use case puts it back when the
    /// rollback could not be scheduled.
    pub fn pop_undo(&mut self) -> Option<Transaction> {
        self.transactions.pop_back()
    }

    /// Releases the staged backups of `transaction` through the installed
    /// staging slot.
    ///
    /// The use case calls this after a popped transaction's rollback finished
    /// (or after it gave up on scheduling one without pushing the transaction
    /// back), so the session area cannot leak the backups of steps that left
    /// the stack. A repeated release is a no-op.
    pub fn release_staging(&mut self, transaction: &Transaction) {
        if let Some(staging) = &mut self.staging {
            staging.release(transaction);
        }
    }

    fn reject_transaction(&mut self, transaction: Transaction) -> RecordOutcome {
        if let Some(staging) = &mut self.staging {
            staging.release(&transaction);
        }
        RecordOutcome::Degraded
    }
}

impl Default for UndoScope {
    fn default() -> Self {
        Self::new()
    }
}

/// Rolls `transaction` back without an owning scope.
///
/// The host schedules this rollback on a background executor (ADR-0007) after
/// the use case popped the transaction with [`UndoScope::pop_undo`]; the
/// outcome matches what [`UndoScope::undo`] would have produced.
pub fn roll_back_transaction(transaction: &Transaction, context: &UndoContext<'_>) -> UndoOutcome {
    roll_back(transaction, context)
}

fn roll_back(transaction: &Transaction, context: &UndoContext<'_>) -> UndoOutcome {
    let mut builder = OutcomeBuilder::new(transaction.operation(), transaction.completion());
    for step in transaction.steps().iter().rev() {
        let result = match step {
            UndoStep::CreatedFolder { path, .. } => remove_created_folder(path),
            UndoStep::CreatedFile { path, .. } => remove_created_file(path),
            UndoStep::Renamed { from, to, .. } => move_back("undo_rename", from, to, context),
            UndoStep::Moved { from, to, .. } => move_back("undo_move", from, to, context),
            UndoStep::Deleted {
                original, recycle, ..
            } => restore_deleted("undo_delete", original, recycle, context),
            UndoStep::Overwrote { target, staged, .. } => {
                restore_staged_overwrite("undo_overwrite", target, staged, context)
            }
        };
        match result {
            Ok(conflict_name) => builder.restored(step.entry_id(), conflict_name),
            Err(error) => builder.skipped(step.entry_id(), error),
        }
    }
    builder.finish()
}

fn path_exists(path: &Path) -> bool {
    fs::symlink_metadata(extended_io_path(path)).is_ok()
}

fn conflict_error(operation: &'static str, path: &Path) -> UndoError {
    UndoError::Conflict {
        context: DiagnosticContext::with_path(operation, path),
    }
}

/// Computes the conflict-recovery path next to `desired`.
fn conflict_target(
    desired: &Path,
    template: &ConflictNameTemplate,
    operation: &'static str,
) -> Result<(PathBuf, EntryName), UndoError> {
    let parent = desired
        .parent()
        .ok_or_else(|| conflict_error(operation, desired))?;
    let file_name = desired
        .file_name()
        .ok_or_else(|| conflict_error(operation, desired))?;
    let original_name = EntryName::new(file_name.to_string_lossy())
        .ok_or_else(|| conflict_error(operation, desired))?;
    let recovered = template
        .recover_name(&original_name)
        .ok_or_else(|| conflict_error(operation, desired))?;
    Ok((parent.join(recovered.as_str()), recovered))
}

/// Hints where a restored entry lands: the desired path when it looks free,
/// otherwise the conflict-recovery name in the same parent directory. This
/// pre-check is only a hint; the underlying move or restore must be
/// non-replacing so an occupant landing afterwards is never overwritten.
fn resolve_target(
    desired: &Path,
    template: &ConflictNameTemplate,
    operation: &'static str,
) -> Result<(PathBuf, Option<EntryName>), UndoError> {
    if !path_exists(desired) {
        return Ok((desired.to_path_buf(), None));
    }
    let (conflict_path, recovered) = conflict_target(desired, template, operation)?;
    if path_exists(&conflict_path) {
        return Err(conflict_error(operation, &conflict_path));
    }
    Ok((conflict_path, Some(recovered)))
}

fn rename_rollback_error(operation: &'static str, target: &Path, source: io::Error) -> UndoError {
    if source.kind() == io::ErrorKind::AlreadyExists {
        conflict_error(operation, target)
    } else {
        UndoError::RollbackFailed {
            context: DiagnosticContext::with_path(operation, target),
            source,
        }
    }
}

fn move_back(
    operation: &'static str,
    from: &Path,
    to: &Path,
    context: &UndoContext<'_>,
) -> Result<Option<EntryName>, UndoError> {
    if !path_exists(to) {
        return Err(UndoError::EntryUnavailable {
            context: DiagnosticContext::with_path(operation, to),
        });
    }
    let renamer = context
        .no_replace_rename
        .ok_or_else(|| UndoError::CapabilityUnavailable {
            context: DiagnosticContext::with_path(operation, from),
        })?;
    // A case-only rename undoes onto the same entry: Windows resolves paths
    // case-insensitively, so the desired target always "exists" as the entry
    // itself and conflict recovery would invent a spurious recovery name.
    if to.as_os_str().eq_ignore_ascii_case(from.as_os_str()) {
        renamer
            .rename_no_replace(to, from)
            .map_err(|source| rename_rollback_error(operation, from, source))?;
        return Ok(None);
    }
    let (target_path, conflict_name) = resolve_target(from, context.conflict_names, operation)?;
    match renamer.rename_no_replace(to, &target_path) {
        Ok(()) => Ok(conflict_name),
        Err(source) if source.kind() == io::ErrorKind::AlreadyExists && conflict_name.is_none() => {
            // The desired path was taken after the pre-check; fall back to the
            // conflict-recovery name without ever replacing the late occupant.
            let (recovered_path, recovered_name) =
                conflict_target(from, context.conflict_names, operation)?;
            renamer
                .rename_no_replace(to, &recovered_path)
                .map_err(|source| rename_rollback_error(operation, &recovered_path, source))?;
            Ok(Some(recovered_name))
        }
        Err(source) if source.kind() == io::ErrorKind::AlreadyExists => {
            Err(conflict_error(operation, &target_path))
        }
        Err(source) => Err(UndoError::RollbackFailed {
            context: DiagnosticContext::with_path(operation, &target_path),
            source,
        }),
    }
}

fn restore_deleted(
    operation: &'static str,
    original: &Path,
    recycle: &RecycleEntry,
    context: &UndoContext<'_>,
) -> Result<Option<EntryName>, UndoError> {
    restore_with_conflict_recovery(operation, original, context, &|target_path| {
        context.recycle_bin.restore(recycle, target_path)
    })
}

/// Restores an overwrite-staged occupant to its original path (ADR-0004).
///
/// The overwrite product usually still occupies the desired path when the
/// rollback reaches this step (the earlier move-back step freed it for a move
/// overwrite; a copy overwrite leaves the product in place), so the occupant
/// comes back under the conflict-recovery name in that case and the product
/// stays untouched.
fn restore_staged_overwrite(
    operation: &'static str,
    target: &Path,
    staged: &StagedOverwrite,
    context: &UndoContext<'_>,
) -> Result<Option<EntryName>, UndoError> {
    let sink = context
        .overwrite_stage
        .ok_or_else(|| UndoError::CapabilityUnavailable {
            context: DiagnosticContext::with_path(operation, target),
        })?;
    restore_with_conflict_recovery(operation, target, context, &|target_path| {
        sink.restore(staged, target_path).map_err(|source| {
            if source.kind() == io::ErrorKind::AlreadyExists {
                conflict_error(operation, target_path)
            } else if source.kind() == io::ErrorKind::NotFound {
                UndoError::EntryUnavailable {
                    context: DiagnosticContext::with_path(operation, target_path),
                }
            } else {
                UndoError::RollbackFailed {
                    context: DiagnosticContext::with_path(operation, target_path),
                    source,
                }
            }
        })
    })
}

/// Shared restore body for the recycle bin and the overwrite staging area:
/// a non-replacing restore at the desired path, retried under the
/// conflict-recovery name when an occupant lands after the pre-check.
fn restore_with_conflict_recovery(
    operation: &'static str,
    original: &Path,
    context: &UndoContext<'_>,
    restore: &dyn Fn(&Path) -> Result<(), UndoError>,
) -> Result<Option<EntryName>, UndoError> {
    let (target_path, conflict_name) = resolve_target(original, context.conflict_names, operation)?;
    match restore(&target_path) {
        Ok(()) => Ok(conflict_name),
        Err(UndoError::Conflict { .. }) if conflict_name.is_none() => {
            // The desired path was taken after the pre-check; the restore
            // capability is contractually non-replacing, so retry under the
            // conflict-recovery name instead of overwriting the occupant.
            let (recovered_path, recovered_name) =
                conflict_target(original, context.conflict_names, operation)?;
            restore(&recovered_path)?;
            Ok(Some(recovered_name))
        }
        Err(error) => Err(error),
    }
}

fn remove_created_folder(path: &Path) -> Result<Option<EntryName>, UndoError> {
    let context = || DiagnosticContext::with_path("undo_create_folder", path);
    match fs::symlink_metadata(extended_io_path(path)) {
        Ok(metadata) if metadata.is_dir() => {
            // A non-empty folder fails here and is kept: rollback removes only empty folders.
            fs::remove_dir(extended_io_path(path)).map_err(|source| {
                if source.kind() == io::ErrorKind::DirectoryNotEmpty {
                    UndoError::DirectoryNotEmpty {
                        context: context(),
                        source,
                    }
                } else {
                    UndoError::RollbackFailed {
                        context: context(),
                        source,
                    }
                }
            })?;
            Ok(None)
        }
        // The path now holds something the user placed there; never delete it.
        Ok(_) => Err(UndoError::Conflict { context: context() }),
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            Err(UndoError::EntryUnavailable { context: context() })
        }
        Err(source) => Err(UndoError::RollbackFailed {
            context: context(),
            source,
        }),
    }
}

fn remove_created_file(path: &Path) -> Result<Option<EntryName>, UndoError> {
    let context = || DiagnosticContext::with_path("undo_create_file", path);
    match fs::symlink_metadata(extended_io_path(path)) {
        // A file that gained content belongs to the user; rollback removes
        // only the empty file this operation created.
        Ok(metadata) if metadata.is_file() && metadata.len() == 0 => {
            fs::remove_file(extended_io_path(path)).map_err(|source| {
                UndoError::RollbackFailed {
                    context: context(),
                    source,
                }
            })?;
            Ok(None)
        }
        // The path now holds something the user placed there; never delete it.
        Ok(_) => Err(UndoError::Conflict { context: context() }),
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            Err(UndoError::EntryUnavailable { context: context() })
        }
        Err(source) => Err(UndoError::RollbackFailed {
            context: context(),
            source,
        }),
    }
}

struct OutcomeBuilder {
    operation: UndoOperation,
    source_completion: TransactionCompletion,
    rolled_back: Vec<EntryId>,
    conflict_renames: Vec<ConflictRename>,
    skipped: Vec<UndoSkipped>,
}

impl OutcomeBuilder {
    fn new(operation: UndoOperation, source_completion: TransactionCompletion) -> Self {
        Self {
            operation,
            source_completion,
            rolled_back: Vec::new(),
            conflict_renames: Vec::new(),
            skipped: Vec::new(),
        }
    }

    fn restored(&mut self, entry_id: &EntryId, conflict_name: Option<EntryName>) {
        self.rolled_back.push(entry_id.clone());
        if let Some(name) = conflict_name {
            self.conflict_renames.push(ConflictRename {
                entry_id: entry_id.clone(),
                name,
            });
        }
    }

    fn skipped(&mut self, entry_id: &EntryId, error: UndoError) {
        self.skipped.push(UndoSkipped {
            entry_id: entry_id.clone(),
            error,
        });
    }

    fn finish(self) -> UndoOutcome {
        UndoOutcome {
            operation: self.operation,
            source_completion: self.source_completion,
            rolled_back: self.rolled_back,
            conflict_renames: self.conflict_renames,
            skipped: self.skipped,
        }
    }
}
