//! Per-window undo scope, rollback execution, and host capability contracts.

use std::collections::VecDeque;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use crate::contract::{EntryId, EntryName};
use crate::diagnostics::MessageKey;

use super::UndoError;
use super::naming::ConflictNameTemplate;
use super::transaction::{
    RecycleEntry, Transaction, TransactionCompletion, UndoOperation, UndoStep,
};

/// Number of transactions one window's undo scope keeps (ADR-0004).
pub const UNDO_SCOPE_DEPTH: usize = 20;

/// Host capability that restores entries previously sent to the recycle bin.
///
/// Windows implementations live in the host platform layer and are injected at
/// startup (ADR-0009). The engine only calls it while rolling back a delete.
pub trait RecycleBin {
    /// Restores `entry` from the recycle bin to `target`.
    ///
    /// Returns [`UndoError::EntryUnavailable`] when the recycle-bin item no
    /// longer exists and [`UndoError::RollbackFailed`] for other restore errors.
    fn restore(&self, entry: &RecycleEntry, target: &Path) -> Result<(), UndoError>;
}

/// Interface slot for the per-step undo budget (ADR-0004「单步上限」).
///
/// Estimating a step against the 4 MiB / 20000-entry limits and the
/// `undoDegraded` outcome land with the operations ticket. The scope asks this
/// slot before a transaction enters the stack; without an installed slot every
/// transaction is admitted.
pub trait UndoStepBudget {
    /// Returns whether `transaction` fits within the per-step budget.
    fn admits(&self, transaction: &Transaction) -> bool;
}

/// Interface slot for the overwrite backup staging area (ADR-0004「覆盖暂存区」).
///
/// Capacity, expiry, FIFO eviction, and restore-from-staging behavior land with
/// the overwrite ticket. The scope notifies the slot when a transaction's
/// backups are no longer reachable: when its step is evicted from the stack or
/// when the step is undone.
pub trait OverwriteStaging {
    /// Releases the backups staged for `transaction`.
    fn release(&mut self, transaction: &Transaction);
}

/// Host inputs consumed while rolling back a transaction.
pub struct UndoContext<'a> {
    recycle_bin: &'a dyn RecycleBin,
    conflict_names: &'a ConflictNameTemplate,
}

impl<'a> UndoContext<'a> {
    /// Creates a rollback context from the recycle-bin capability and the
    /// locale-resolved conflict-recovery name template.
    pub fn new(recycle_bin: &'a dyn RecycleBin, conflict_names: &'a ConflictNameTemplate) -> Self {
        Self {
            recycle_bin,
            conflict_names,
        }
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
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UndoSkipped {
    /// Logical identifier of the skipped entry.
    pub entry_id: EntryId,
    /// Redacted reason for the skip, mapped to a locale key.
    pub reason: MessageKey,
}

/// Path-free result of rolling back the newest transaction in a scope.
#[derive(Clone, Debug, PartialEq, Eq)]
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

    /// Returns the entries skipped during rollback with their redacted reasons.
    pub fn skipped(&self) -> &[UndoSkipped] {
        &self.skipped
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
    /// budget rejects it, nothing enters the stack and existing steps are kept.
    /// When the stack is full, the oldest step is evicted before recording.
    pub fn push(&mut self, transaction: Transaction) -> RecordOutcome {
        if transaction.is_empty() {
            return RecordOutcome::Empty;
        }
        if let Some(budget) = &self.step_budget
            && !budget.admits(&transaction)
        {
            return RecordOutcome::Degraded;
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
}

impl Default for UndoScope {
    fn default() -> Self {
        Self::new()
    }
}

fn roll_back(transaction: &Transaction, context: &UndoContext<'_>) -> UndoOutcome {
    let mut builder = OutcomeBuilder::new(transaction.operation(), transaction.completion());
    for step in transaction.steps().iter().rev() {
        match step {
            UndoStep::CreatedFolder { entry_id, path } => {
                remove_created_folder(entry_id, path, &mut builder);
            }
            UndoStep::Renamed { entry_id, from, to } | UndoStep::Moved { entry_id, from, to } => {
                move_back(entry_id, from, to, context, &mut builder);
            }
            UndoStep::Deleted {
                entry_id,
                original,
                recycle,
            } => {
                restore_deleted(entry_id, original, recycle, context, &mut builder);
            }
        }
    }
    builder.finish()
}

/// Where a restored entry may land; an occupied desired path falls back to the
/// conflict-recovery name in the same parent directory.
enum RestoreTarget {
    Place(PathBuf),
    Conflict { path: PathBuf, name: EntryName },
}

fn choose_target(desired: &Path, template: &ConflictNameTemplate) -> Option<RestoreTarget> {
    if !path_exists(desired) {
        return Some(RestoreTarget::Place(desired.to_path_buf()));
    }
    let parent = desired.parent()?;
    let original_name = EntryName::new(desired.file_name()?.to_string_lossy())?;
    let recovered = template.recover_name(&original_name)?;
    let conflict_path = parent.join(recovered.as_str());
    if path_exists(&conflict_path) {
        return None;
    }
    Some(RestoreTarget::Conflict {
        path: conflict_path,
        name: recovered,
    })
}

fn path_exists(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok()
}

fn move_back(
    entry_id: &EntryId,
    from: &Path,
    to: &Path,
    context: &UndoContext<'_>,
    builder: &mut OutcomeBuilder,
) {
    if !path_exists(to) {
        builder.skipped(entry_id, MessageKey::UNDO_ENTRY_UNAVAILABLE);
        return;
    }
    let (target_path, conflict_name) = match choose_target(from, context.conflict_names) {
        Some(RestoreTarget::Place(path)) => (path, None),
        Some(RestoreTarget::Conflict { path, name }) => (path, Some(name)),
        None => {
            builder.skipped(entry_id, MessageKey::UNDO_FAILED);
            return;
        }
    };
    match fs::rename(to, &target_path) {
        Ok(()) => builder.restored(entry_id, conflict_name),
        Err(_) => builder.skipped(entry_id, MessageKey::UNDO_FAILED),
    }
}

fn restore_deleted(
    entry_id: &EntryId,
    original: &Path,
    recycle: &RecycleEntry,
    context: &UndoContext<'_>,
    builder: &mut OutcomeBuilder,
) {
    let (target_path, conflict_name) = match choose_target(original, context.conflict_names) {
        Some(RestoreTarget::Place(path)) => (path, None),
        Some(RestoreTarget::Conflict { path, name }) => (path, Some(name)),
        None => {
            builder.skipped(entry_id, MessageKey::UNDO_FAILED);
            return;
        }
    };
    match context.recycle_bin.restore(recycle, &target_path) {
        Ok(()) => builder.restored(entry_id, conflict_name),
        Err(UndoError::EntryUnavailable { .. }) => {
            builder.skipped(entry_id, MessageKey::UNDO_ENTRY_UNAVAILABLE);
        }
        Err(_) => builder.skipped(entry_id, MessageKey::UNDO_FAILED),
    }
}

fn remove_created_folder(entry_id: &EntryId, path: &Path, builder: &mut OutcomeBuilder) {
    match fs::symlink_metadata(path) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            builder.skipped(entry_id, MessageKey::UNDO_ENTRY_UNAVAILABLE);
        }
        Err(_) => builder.skipped(entry_id, MessageKey::UNDO_FAILED),
        // The path now holds something the user placed there; never delete it.
        Ok(metadata) if !metadata.is_dir() => {
            builder.skipped(entry_id, MessageKey::UNDO_FAILED);
        }
        // A non-empty folder is kept as well: rollback removes only empty folders.
        Ok(_) => match fs::remove_dir(path) {
            Ok(()) => builder.restored(entry_id, None),
            Err(_) => builder.skipped(entry_id, MessageKey::UNDO_FAILED),
        },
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

    fn skipped(&mut self, entry_id: &EntryId, reason: MessageKey) {
        self.skipped.push(UndoSkipped {
            entry_id: entry_id.clone(),
            reason,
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
