//! Transaction data recorded for undo: operation kind, steps, and completion.

use std::fmt;
use std::path::{Path, PathBuf};

use crate::contract::EntryId;

/// Kinds of user-visible operations that leave an undoable transaction (ADR-0004).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum UndoOperation {
    /// Deleting entries to the recycle bin.
    Delete,
    /// Moving entries to another location.
    Move,
    /// Renaming an entry in place.
    Rename,
    /// Creating folders.
    CreateFolder,
    /// Creating empty files.
    CreateFile,
    /// Copying entries. Undo of copy products is deferred (ADR-0004): the
    /// engine records an empty transaction as a tag only, never pushed onto
    /// an undo scope.
    Copy,
}

/// Whether every item of the operation completed when the transaction was recorded.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum TransactionCompletion {
    /// Every item of the operation succeeded.
    Complete,
    /// Some items were skipped or failed; the successful part still rolls back as one unit.
    Partial,
}

/// Opaque handle of an entry sitting in the recycle bin.
///
/// Issued by the host recycle-bin capability when a delete succeeds and handed
/// back to [`RecycleBin::restore`](super::RecycleBin::restore) during rollback.
/// The token is redacted from `Debug` output so it cannot leak into logs.
#[derive(Clone, PartialEq, Eq, Hash)]
pub struct RecycleEntry {
    token: String,
}

impl fmt::Debug for RecycleEntry {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("RecycleEntry(..)")
    }
}

impl RecycleEntry {
    /// Wraps the capability-issued token identifying the recycle-bin item.
    pub fn new(token: impl Into<String>) -> Self {
        Self {
            token: token.into(),
        }
    }

    /// Returns the capability-issued token for the host recycle-bin implementation.
    pub fn token(&self) -> &str {
        &self.token
    }
}

/// Opaque handle of an entry backed up in the session overwrite staging area
/// (ADR-0004「覆盖暂存区」).
///
/// Issued by the host overwrite-staging capability when an overwrite stages
/// the replaced occupant aside, and handed back to restore the occupant
/// during rollback or to discard it when its transaction leaves the undo
/// stack. The token is redacted from `Debug` output so it cannot leak into
/// logs.
#[derive(Clone, PartialEq, Eq, Hash)]
pub struct StagedOverwrite {
    token: String,
}

impl fmt::Debug for StagedOverwrite {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("StagedOverwrite(..)")
    }
}

impl StagedOverwrite {
    /// Wraps the capability-issued token identifying the staged backup.
    pub fn new(token: impl Into<String>) -> Self {
        Self {
            token: token.into(),
        }
    }

    /// Returns the capability-issued token for the host staging implementation.
    pub fn token(&self) -> &str {
        &self.token
    }
}

/// One successfully applied item and the information needed to reverse it.
///
/// Paths and recycle-bin tokens are excluded from `Debug` output so a
/// diagnostic dump cannot leak them into logs or telemetry.
#[derive(Clone, PartialEq, Eq)]
pub enum UndoStep {
    /// A folder that was created; rollback removes it only while it stays empty.
    CreatedFolder {
        /// Logical identifier of the created folder.
        entry_id: EntryId,
        /// Absolute path of the created folder.
        path: PathBuf,
    },
    /// A file that was created; rollback removes it only while it stays empty.
    CreatedFile {
        /// Logical identifier of the created file.
        entry_id: EntryId,
        /// Absolute path of the created file.
        path: PathBuf,
    },
    /// A rename in place; rollback renames `to` back to `from`.
    Renamed {
        /// Logical identifier of the renamed entry.
        entry_id: EntryId,
        /// Path before the rename.
        from: PathBuf,
        /// Path after the rename.
        to: PathBuf,
    },
    /// A move to another location; rollback moves `to` back to `from`.
    Moved {
        /// Logical identifier of the moved entry.
        entry_id: EntryId,
        /// Path before the move.
        from: PathBuf,
        /// Path after the move.
        to: PathBuf,
    },
    /// A delete sent to the recycle bin; rollback restores it from the bin.
    Deleted {
        /// Logical identifier of the deleted entry.
        entry_id: EntryId,
        /// Path the entry occupied before deletion.
        original: PathBuf,
        /// Recycle-bin handle returned by the host delete capability.
        recycle: RecycleEntry,
    },
    /// An occupant that an overwrite staged aside; rollback restores it to
    /// `target` — under the conflict-recovery name when the overwrite product
    /// still occupies the path (ADR-0004「覆盖暂存区」).
    Overwrote {
        /// Logical identifier of the staged occupant.
        entry_id: EntryId,
        /// Path the occupant occupied before the overwrite replaced it.
        target: PathBuf,
        /// Overwrite-staging handle returned by the host staging capability.
        staged: StagedOverwrite,
    },
}

impl UndoStep {
    /// Records a created folder.
    pub fn created_folder(entry_id: EntryId, path: impl Into<PathBuf>) -> Self {
        Self::CreatedFolder {
            entry_id,
            path: path.into(),
        }
    }

    /// Records a created file.
    pub fn created_file(entry_id: EntryId, path: impl Into<PathBuf>) -> Self {
        Self::CreatedFile {
            entry_id,
            path: path.into(),
        }
    }

    /// Records a rename from `from` to `to`.
    pub fn renamed(entry_id: EntryId, from: impl Into<PathBuf>, to: impl Into<PathBuf>) -> Self {
        Self::Renamed {
            entry_id,
            from: from.into(),
            to: to.into(),
        }
    }

    /// Records a move from `from` to `to`.
    pub fn moved(entry_id: EntryId, from: impl Into<PathBuf>, to: impl Into<PathBuf>) -> Self {
        Self::Moved {
            entry_id,
            from: from.into(),
            to: to.into(),
        }
    }

    /// Records a delete sent to the recycle bin with its restore handle.
    pub fn deleted(entry_id: EntryId, original: impl Into<PathBuf>, recycle: RecycleEntry) -> Self {
        Self::Deleted {
            entry_id,
            original: original.into(),
            recycle,
        }
    }

    /// Records an overwrite whose occupant was staged aside with its handle.
    pub fn overwrote(
        entry_id: EntryId,
        target: impl Into<PathBuf>,
        staged: StagedOverwrite,
    ) -> Self {
        Self::Overwrote {
            entry_id,
            target: target.into(),
            staged,
        }
    }

    /// Returns the logical identifier of the affected entry.
    pub fn entry_id(&self) -> &EntryId {
        match self {
            Self::CreatedFolder { entry_id, .. }
            | Self::CreatedFile { entry_id, .. }
            | Self::Renamed { entry_id, .. }
            | Self::Moved { entry_id, .. }
            | Self::Deleted { entry_id, .. }
            | Self::Overwrote { entry_id, .. } => entry_id,
        }
    }

    /// Returns the path and handle bytes the step holds, the estimate the
    /// single-step undo budget is computed from (ADR-0004「单步上限」).
    pub(crate) fn held_bytes(&self) -> usize {
        fn path_bytes(path: &Path) -> usize {
            path.as_os_str().len()
        }
        match self {
            Self::CreatedFolder { path, .. } | Self::CreatedFile { path, .. } => path_bytes(path),
            Self::Renamed { from, to, .. } | Self::Moved { from, to, .. } => {
                path_bytes(from) + path_bytes(to)
            }
            Self::Deleted {
                original, recycle, ..
            } => path_bytes(original) + recycle.token.len(),
            Self::Overwrote { target, staged, .. } => path_bytes(target) + staged.token.len(),
        }
    }
}

impl fmt::Debug for UndoStep {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::CreatedFolder { entry_id, .. } => f
                .debug_struct("UndoStep::CreatedFolder")
                .field("entry_id", entry_id)
                .finish_non_exhaustive(),
            Self::CreatedFile { entry_id, .. } => f
                .debug_struct("UndoStep::CreatedFile")
                .field("entry_id", entry_id)
                .finish_non_exhaustive(),
            Self::Renamed { entry_id, .. } => f
                .debug_struct("UndoStep::Renamed")
                .field("entry_id", entry_id)
                .finish_non_exhaustive(),
            Self::Moved { entry_id, .. } => f
                .debug_struct("UndoStep::Moved")
                .field("entry_id", entry_id)
                .finish_non_exhaustive(),
            Self::Deleted { entry_id, .. } => f
                .debug_struct("UndoStep::Deleted")
                .field("entry_id", entry_id)
                .finish_non_exhaustive(),
            Self::Overwrote { entry_id, .. } => f
                .debug_struct("UndoStep::Overwrote")
                .field("entry_id", entry_id)
                .finish_non_exhaustive(),
        }
    }
}

/// One undoable unit: the successful steps of one user-visible operation.
///
/// Only the operation, completion, and step count appear in `Debug` output;
/// the recorded paths stay excluded.
#[derive(Clone, PartialEq, Eq)]
pub struct Transaction {
    operation: UndoOperation,
    completion: TransactionCompletion,
    steps: Vec<UndoStep>,
}

impl Transaction {
    /// Creates a transaction whose operation completed without skipped or failed items.
    pub fn complete(operation: UndoOperation, steps: Vec<UndoStep>) -> Self {
        Self {
            operation,
            completion: TransactionCompletion::Complete,
            steps,
        }
    }

    /// Creates a transaction whose operation skipped or failed some items.
    ///
    /// `steps` holds only the successful items; they still roll back as one unit.
    pub fn partial(operation: UndoOperation, steps: Vec<UndoStep>) -> Self {
        Self {
            operation,
            completion: TransactionCompletion::Partial,
            steps,
        }
    }

    /// Returns the operation kind this transaction belongs to.
    pub const fn operation(&self) -> UndoOperation {
        self.operation
    }

    /// Returns whether the operation completed fully or partially.
    pub const fn completion(&self) -> TransactionCompletion {
        self.completion
    }

    /// Returns the recorded successful steps in application order.
    pub fn steps(&self) -> &[UndoStep] {
        &self.steps
    }

    /// Returns whether the transaction holds no successful step.
    pub fn is_empty(&self) -> bool {
        self.steps.is_empty()
    }
}

impl fmt::Debug for Transaction {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Transaction")
            .field("operation", &self.operation)
            .field("completion", &self.completion)
            .field("steps", &self.steps.len())
            .finish()
    }
}
