//! File operations engine and the errors it produces.
//!
//! Create and rename run inside `winds-core`: callers supply a logical parent
//! or entry target plus an intent, the engine validates the entry name against
//! the Windows naming rules, performs the filesystem work through the
//! extended-length IO form, and returns the undo transaction to offer to the
//! window's undo scope (ADR-0004). Delete follows the medium policy of
//! ADR-0004 and ADR-0009: fixed-medium entries move to the injected
//! recycle-bin capability and stay undoable, while removable, network, and
//! unknown media take the irreversible permanent-delete path behind an
//! explicit confirmation flag. Paste transfers follow the same rules: a move
//! within one volume is a rename, a cross-volume move degrades to copy plus
//! delete without pretending to be atomic, and copy products stay outside
//! the undo stack (ADR-0004).

use std::cell::RefCell;
use std::collections::VecDeque;
use std::ffi::OsStr;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use thiserror::Error;

use crate::contract::{DirTarget, EntryId, EntryName, RootId};
use crate::diagnostics::{DiagnosedError, DiagnosticContext, MessageKey, UserFacingError};
use crate::paths::{PathEngine, PathIntent, PathsError, extended_io_path, validate_new_entry_name};
use crate::undo::{OverwriteStageSink, RecycleEntry, Transaction, UndoOperation, UndoStep};

/// Errors produced by file operations.
#[derive(Debug, Error)]
pub enum OperationsError {
    /// Creating a file or folder failed.
    #[error("creating the entry failed")]
    CreateFailed {
        /// Internal diagnosis context.
        context: DiagnosticContext,
        /// Underlying IO error.
        #[source]
        source: io::Error,
    },
    /// Renaming an entry failed.
    #[error("renaming the entry failed")]
    RenameFailed {
        /// Internal diagnosis context.
        context: DiagnosticContext,
        /// Underlying IO error.
        #[source]
        source: io::Error,
    },
    /// Copying an entry failed.
    #[error("copying the entry failed")]
    CopyFailed {
        /// Internal diagnosis context.
        context: DiagnosticContext,
        /// Underlying IO error.
        #[source]
        source: io::Error,
    },
    /// Moving an entry failed.
    #[error("moving the entry failed")]
    MoveFailed {
        /// Internal diagnosis context.
        context: DiagnosticContext,
        /// Underlying IO error.
        #[source]
        source: io::Error,
    },
    /// Deleting an entry failed.
    #[error("deleting the entry failed")]
    DeleteFailed {
        /// Internal diagnosis context.
        context: DiagnosticContext,
        /// Underlying IO error.
        #[source]
        source: io::Error,
    },
    /// The operating system denied the requested access.
    #[error("permission denied")]
    PermissionDenied {
        /// Internal diagnosis context.
        context: DiagnosticContext,
        /// Underlying IO error.
        #[source]
        source: io::Error,
    },
    /// The destination conflicts with an existing entry.
    #[error("destination conflicts with an existing entry")]
    Conflict {
        /// Internal diagnosis context.
        context: DiagnosticContext,
    },
    /// The requested entry name violates the Windows naming rules.
    #[error("entry name violates Windows naming rules")]
    InvalidName {
        /// Internal diagnosis context.
        context: DiagnosticContext,
    },
    /// The logical target cannot be resolved to a filesystem path.
    #[error("entry target cannot be resolved")]
    InvalidTarget {
        /// Internal diagnosis context.
        context: DiagnosticContext,
    },
    /// The operation target has no recycle-bin semantics, so it was refused
    /// without the explicit irreversible confirmation.
    #[error("operation at this location is irreversible")]
    Irreversible {
        /// Internal diagnosis context.
        context: DiagnosticContext,
    },
    /// A required platform capability has not been injected by the host.
    #[error("required platform capability is unavailable")]
    CapabilityUnavailable {
        /// Internal diagnosis context.
        context: DiagnosticContext,
    },
    /// The transfer was cancelled; output produced so far has been removed.
    #[error("the operation was cancelled")]
    Cancelled {
        /// Internal diagnosis context.
        context: DiagnosticContext,
    },
    /// Moving a folder across volumes needs a recursive rollback that lands
    /// with the recursive-transfer ticket and is refused meanwhile.
    #[error("moving a folder across volumes is not supported yet")]
    FolderCrossVolume {
        /// Internal diagnosis context.
        context: DiagnosticContext,
    },
}

impl From<PathsError> for OperationsError {
    fn from(error: PathsError) -> Self {
        let original = error.diagnostic_context();
        let mut context = DiagnosticContext::new("resolve_target");
        context.path = original.path.clone();
        OperationsError::InvalidTarget { context }
    }
}

/// Storage medium classification consumed by operation policies (ADR-0009).
///
/// `winds-core` only consumes the category; the host classifies the medium
/// behind a path, for example through `GetDriveTypeW`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MediaKind {
    /// Local fixed drive: recycle-bin semantics are available.
    Fixed,
    /// Removable media: no recycle-bin semantics, permanent delete only.
    Removable,
    /// Network location: no recycle-bin semantics, permanent delete only.
    Network,
    /// Unclassified medium: treated like removable media (conservative).
    Unknown,
}

/// Interface slot for the host medium probe (ADR-0009), the same injection
/// pattern as [`crate::paths::PlaceholderProbe`].
///
/// An error from [`MediaProbe::classify`] is treated as
/// [`MediaKind::Unknown`] by the engine, which routes the entry through the
/// irreversible confirmation path; the conservative default never guesses a
/// fixed medium. The host schedules engine calls on a background executor
/// (ADR-0007), so the probe object must be transferable across threads.
pub trait MediaProbe: Send + Sync {
    /// Classifies the medium that backs `path`.
    fn classify(&self, path: &Path) -> Result<MediaKind, PathsError>;
}

/// Interface slot for the host recycle-bin capability, delete direction
/// (ADR-0009). The restore direction lives in [`crate::undo::RecycleBin`].
///
/// Tokens returned by [`RecycleBinSink::recycle`] are opaque handles handed
/// back to [`crate::undo::RecycleBin::restore`] during undo rollback; the
/// pair of capabilities must agree on them. The host schedules engine calls
/// on a background executor (ADR-0007), so the sink object must be
/// transferable across threads.
pub trait RecycleBinSink: Send + Sync {
    /// Moves the entry at `path` into the recycle bin, returning its token.
    fn recycle(&self, path: &Path) -> Result<RecycleEntry, io::Error>;
    /// Deletes the entry at `path` permanently without recycling it.
    fn purge(&self, path: &Path) -> Result<(), io::Error>;
}

impl UserFacingError for OperationsError {
    fn message_key(&self) -> MessageKey {
        match self {
            Self::CreateFailed { .. } => MessageKey::OPERATIONS_CREATE_FAILED,
            Self::RenameFailed { .. } => MessageKey::OPERATIONS_RENAME_FAILED,
            Self::CopyFailed { .. } => MessageKey::OPERATIONS_COPY_FAILED,
            Self::MoveFailed { .. } => MessageKey::OPERATIONS_MOVE_FAILED,
            Self::DeleteFailed { .. } => MessageKey::OPERATIONS_DELETE_FAILED,
            Self::PermissionDenied { .. } => MessageKey::OPERATIONS_PERMISSION_DENIED,
            Self::Conflict { .. } => MessageKey::OPERATIONS_CONFLICT,
            Self::InvalidName { .. } => MessageKey::PATHS_INVALID_ENTRY_NAME,
            Self::InvalidTarget { .. } => MessageKey::OPERATIONS_INVALID_TARGET,
            Self::Irreversible { .. } => MessageKey::OPERATIONS_IRREVERSIBLE,
            Self::CapabilityUnavailable { .. } => MessageKey::OPERATIONS_CAPABILITY_UNAVAILABLE,
            Self::Cancelled { .. } => MessageKey::OPERATIONS_CANCELLED,
            Self::FolderCrossVolume { .. } => MessageKey::OPERATIONS_FOLDER_CROSS_VOLUME,
        }
    }
}

impl DiagnosedError for OperationsError {
    fn diagnostic_context(&self) -> &DiagnosticContext {
        match self {
            Self::CreateFailed { context, .. }
            | Self::RenameFailed { context, .. }
            | Self::CopyFailed { context, .. }
            | Self::MoveFailed { context, .. }
            | Self::DeleteFailed { context, .. }
            | Self::PermissionDenied { context, .. }
            | Self::Conflict { context }
            | Self::InvalidName { context }
            | Self::InvalidTarget { context }
            | Self::Irreversible { context }
            | Self::CapabilityUnavailable { context }
            | Self::Cancelled { context }
            | Self::FolderCrossVolume { context } => context,
        }
    }
}

/// Result of one create operation: the new logical identity, its display name,
/// and the undo transaction to offer to the window's undo scope.
#[derive(Clone, Debug)]
pub struct CreatedEntry {
    entry_id: EntryId,
    name: EntryName,
    transaction: Transaction,
}

impl CreatedEntry {
    /// Returns the logical identifier of the created entry.
    pub fn entry_id(&self) -> &EntryId {
        &self.entry_id
    }

    /// Returns the display name of the created entry.
    pub fn name(&self) -> &EntryName {
        &self.name
    }

    /// Consumes the outcome and returns the undo transaction for the scope.
    pub fn into_transaction(self) -> Transaction {
        self.transaction
    }
}

/// Result of one rename operation: the logical identity at the new path, the
/// new display name, and the undo transaction to offer to the undo scope.
#[derive(Clone, Debug)]
pub struct RenamedEntry {
    entry_id: EntryId,
    name: EntryName,
    transaction: Transaction,
}

impl RenamedEntry {
    /// Returns the logical identifier of the renamed entry at its new path.
    pub fn entry_id(&self) -> &EntryId {
        &self.entry_id
    }

    /// Returns the new display name of the entry.
    pub fn name(&self) -> &EntryName {
        &self.name
    }

    /// Consumes the outcome and returns the undo transaction for the scope.
    pub fn into_transaction(self) -> Transaction {
        self.transaction
    }
}

/// Whether a paste transfers the entry as a copy or as a cut move.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PasteIntent {
    /// Copy the entry; the source stays in place and the product is not
    /// undoable (ADR-0004).
    Copy,
    /// Move the entry (the paste of a cut); undoable through the moved step.
    Move,
}

/// How a paste resolves an occupied destination name.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CollisionPolicy {
    /// Fail with [`OperationsError::Conflict`] when the name is taken.
    Refuse,
    /// Pick the smallest free `{stem} ({n}){ext}` suffix starting at 2. The
    /// suffix is locale-independent so results stay predictable. Keeping both
    /// entries (保留两者) uses this rule.
    AutoRename,
    /// Replace the occupant at the destination (ADR-0004「覆盖暂存区」): a
    /// local destination stages the occupant aside so the overwrite stays
    /// undoable for the session, while a network or unknown destination
    /// deletes the occupant behind the irreversible confirmation flag.
    Replace,
    /// Skip the pasted entry; the destination and the source stay untouched.
    Skip,
}

/// Progress snapshot of a running transfer.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TransferProgress {
    /// Entries (files and folders) the transfer will produce in total.
    pub entries_total: u64,
    /// Entries produced so far.
    pub entries_done: u64,
    /// File bytes the transfer will copy in total.
    pub bytes_total: u64,
    /// File bytes copied so far.
    pub bytes_done: u64,
}

/// Receives progress snapshots during a transfer.
pub trait TransferObserver {
    /// Called after each produced entry with the cumulative snapshot.
    fn on_progress(&self, progress: TransferProgress);
}

/// Runtime knobs shared by the transfer entry points: the irreversible
/// overwrite confirmation, progress reporting, and cooperative cancellation.
/// Grouped so a single borrowed value carries them through the calls.
pub struct TransferRun<'a> {
    /// Whether a network or unknown-medium destination may delete its
    /// occupant permanently behind the strong confirmation (ADR-0004).
    pub allow_permanent_overwrite: bool,
    /// Progress sink for the whole run.
    pub observer: Option<&'a dyn TransferObserver>,
    /// Cooperative cancellation check, consulted between entries and steps.
    pub is_cancelled: &'a dyn Fn() -> bool,
}

/// Result of one paste transfer: the logical identity at the destination, the
/// entry name, and the transaction for the window's undo scope.
///
/// Move intents carry one moved step plus one overwrite step when the paste
/// replaced a staged occupant. Copy intents stay outside the undo stack
/// except for a staged overwrite: the copy product itself is never undone,
/// but the overwrite step restores the replaced occupant (ADR-0004).
#[derive(Clone, Debug)]
pub struct TransferredEntry {
    entry_id: EntryId,
    name: EntryName,
    transaction: Transaction,
}

impl TransferredEntry {
    /// Assembles a placed outcome from its parts; port adapters and tests
    /// build canned outcomes with it.
    pub fn new(entry_id: EntryId, name: EntryName, transaction: Transaction) -> Self {
        Self {
            entry_id,
            name,
            transaction,
        }
    }

    /// Returns the logical identifier of the entry at its destination.
    pub fn entry_id(&self) -> &EntryId {
        &self.entry_id
    }

    /// Returns the entry name kept at the destination.
    pub fn name(&self) -> &EntryName {
        &self.name
    }

    /// Consumes the outcome and returns the transaction for the scope.
    pub fn into_transaction(self) -> Transaction {
        self.transaction
    }
}

/// One entry the collision policy skipped: destination and source stay
/// untouched, nothing is undoable and nothing failed.
#[derive(Clone, Debug)]
pub struct SkippedEntry {
    entry_id: EntryId,
    name: EntryName,
}

impl SkippedEntry {
    /// Assembles a skipped outcome from its parts; port adapters and tests
    /// build canned outcomes with it.
    pub fn new(entry_id: EntryId, name: EntryName) -> Self {
        Self { entry_id, name }
    }

    /// Returns the logical identifier of the source entry.
    pub fn entry_id(&self) -> &EntryId {
        &self.entry_id
    }

    /// Returns the destination name the entry would have taken.
    pub fn name(&self) -> &EntryName {
        &self.name
    }
}

/// Outcome of one paste transfer step: the entry landed, or the collision
/// policy skipped it.
#[derive(Clone, Debug)]
pub enum TransferStep {
    /// The entry was transferred to the destination.
    Placed(TransferredEntry),
    /// The entry was skipped by the collision policy.
    Skipped(SkippedEntry),
}

/// Metadata of one side of a destination-name conflict, for the comparison
/// the interface presents (WND-140).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ConflictSide {
    /// Entry size in bytes; `None` when the metadata cannot be read.
    pub size: Option<u64>,
    /// Last modification time as Unix seconds; `None` when unreadable.
    pub modified_unix: Option<i64>,
}

/// The conflict the engine asks the caller to decide during a batch paste.
///
/// The info carries logical identity and comparable metadata only; paths
/// never cross to the caller.
#[derive(Clone, Debug)]
pub struct ConflictInfo {
    /// The conflicting destination name.
    pub name: EntryName,
    /// Metadata of the occupant currently holding the destination name.
    pub occupant: ConflictSide,
    /// Metadata of the entry being pasted onto that name.
    pub incoming: ConflictSide,
    /// Whether replacing the occupant keeps it restorable through the
    /// overwrite staging area (ADR-0004): `false` marks a network or unknown
    /// destination whose overwrite is irreversible behind the confirm flag.
    pub overwrite_undoable: bool,
}

/// The action a caller answers with for one destination-name conflict.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CollisionAnswer {
    /// Replace the occupant at the destination.
    Replace,
    /// Keep both entries; the pasted entry takes the incremental suffix.
    KeepBoth,
    /// Skip the pasted entry; the destination stays untouched.
    Skip,
    /// Cancel the remaining batch: the undecided entry and every remaining
    /// entry do not run and count as cancelled, not failed or skipped.
    CancelRemaining,
}

/// One conflict decision, with the apply-to-remaining flag that reuses the
/// answer for every later conflict of the same batch.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CollisionDecision {
    /// The action to take for this conflict.
    pub action: CollisionAnswer,
    /// Whether the same action applies to every later conflict without
    /// asking again.
    pub apply_to_remaining: bool,
}

/// One failed entry of a batch paste, redacted to a locale key.
#[derive(Clone, Debug)]
pub struct BatchPasteFailure {
    /// Logical identifier of the source entry that failed.
    pub source: EntryId,
    /// Redacted reason mapped to a locale key.
    pub reason: MessageKey,
}

/// Result of one batch paste run: per-entry outcomes plus the merged undo
/// transaction of the whole run (ADR-0004: one operation, one undo step,
/// including a partially completed batch).
///
/// The transaction holds the move and overwrite steps of the run; copy
/// products contribute nothing unless they replaced a staged occupant. The
/// completion is partial when any entry was skipped or failed.
#[derive(Clone, Debug)]
pub struct BatchPasteReport {
    transferred: Vec<TransferredEntry>,
    skipped: Vec<SkippedEntry>,
    failures: Vec<BatchPasteFailure>,
    cancelled_unprocessed: usize,
    transaction: Transaction,
}

impl BatchPasteReport {
    /// Assembles a report from its parts; port adapters and tests build
    /// canned reports with it.
    pub fn new(
        transferred: Vec<TransferredEntry>,
        skipped: Vec<SkippedEntry>,
        failures: Vec<BatchPasteFailure>,
        cancelled_unprocessed: usize,
        transaction: Transaction,
    ) -> Self {
        Self {
            transferred,
            skipped,
            failures,
            cancelled_unprocessed,
            transaction,
        }
    }

    /// Returns the placed outcomes in source order.
    pub fn transferred(&self) -> &[TransferredEntry] {
        &self.transferred
    }

    /// Returns the entries the collision policy skipped, in source order.
    pub fn skipped(&self) -> &[SkippedEntry] {
        &self.skipped
    }

    /// Returns the failed entries with their redacted reasons.
    pub fn failures(&self) -> &[BatchPasteFailure] {
        &self.failures
    }

    /// Returns how many entries did not run after a cancel decision; these
    /// count neither as failures nor as skips (ADR-0004).
    pub fn cancelled_unprocessed(&self) -> usize {
        self.cancelled_unprocessed
    }

    /// Consumes the report and returns the merged transaction for the scope.
    pub fn into_transaction(self) -> Transaction {
        self.transaction
    }
}

/// Result of one delete operation: the logical identity of the removed entry
/// and the transaction for the window's undo scope.
///
/// Recycle-bin deletes carry one undo step; permanent deletes carry none and
/// are never undoable (ADR-0004).
#[derive(Clone, Debug)]
pub struct DeletedEntry {
    entry_id: EntryId,
    transaction: Transaction,
}

impl DeletedEntry {
    /// Returns the logical identifier of the deleted entry.
    pub fn entry_id(&self) -> &EntryId {
        &self.entry_id
    }

    /// Consumes the outcome and returns the transaction for the scope.
    ///
    /// An empty transaction marks an irreversible permanent delete; callers
    /// must not push it onto the undo scope.
    pub fn into_transaction(self) -> Transaction {
        self.transaction
    }
}

/// Creates, renames, and deletes entries under logical targets owned by
/// `winds-core`.
///
/// The engine never overwrites an existing entry: creates fail with
/// [`OperationsError::Conflict`] when the name is taken, and a rename onto an
/// occupied target is rejected before the filesystem call. A rename to the
/// identical name (including case) is a no-op that yields an empty
/// transaction.
///
/// Deletes follow the medium policy of ADR-0004 and ADR-0009: fixed-medium
/// entries go to the injected recycle-bin capability and stay undoable, while
/// removable, network, and unknown media require the irreversible
/// confirmation flag and are deleted permanently without an undo step.
///
/// Paste transfers ([`FileOperationsEngine::transfer`]) keep the entry name,
/// never replace an occupant unless the collision policy says so, and degrade
/// a cross-volume move to copy plus delete without pretending to be atomic;
/// folder copies and cross-volume folder moves are refused until the
/// progress/cancellation ticket lands. A replace on a local destination
/// stages the replaced occupant through the injected overwrite-staging
/// capability so the overwrite stays undoable (ADR-0004); a network or
/// unknown destination deletes the occupant behind the irreversible
/// confirmation flag.
pub struct FileOperationsEngine<'a> {
    paths: &'a PathEngine,
    media: Option<&'a dyn MediaProbe>,
    recycle_sink: Option<&'a dyn RecycleBinSink>,
    overwrite_stage: Option<&'a dyn OverwriteStageSink>,
}

struct ParentTarget {
    root_id: RootId,
    relative: PathBuf,
    absolute: PathBuf,
}

impl<'a> FileOperationsEngine<'a> {
    /// Binds the engine to the registered-root authority.
    ///
    /// Without further builders every medium is unknown and deletes are
    /// refused with [`OperationsError::CapabilityUnavailable`].
    pub fn new(paths: &'a PathEngine) -> Self {
        Self {
            paths,
            media: None,
            recycle_sink: None,
            overwrite_stage: None,
        }
    }

    /// Attaches the host medium probe; without it every medium is unknown.
    pub fn with_media_probe(mut self, probe: &'a dyn MediaProbe) -> Self {
        self.media = Some(probe);
        self
    }

    /// Attaches the host recycle-bin sink; without it deletes are refused.
    pub fn with_recycle_sink(mut self, sink: &'a dyn RecycleBinSink) -> Self {
        self.recycle_sink = Some(sink);
        self
    }

    /// Attaches the host overwrite-staging capability; without it a replace
    /// on a local destination is refused with
    /// [`OperationsError::CapabilityUnavailable`] (ADR-0009).
    pub fn with_overwrite_stage_sink(mut self, sink: &'a dyn OverwriteStageSink) -> Self {
        self.overwrite_stage = Some(sink);
        self
    }

    /// Creates an empty folder under `parent`.
    ///
    /// The name must pass [`validate_new_entry_name`]; the folder is created
    /// through the extended-length IO form and the returned transaction rolls
    /// back by removing the folder while it stays empty.
    pub fn create_folder(
        &self,
        parent: &DirTarget,
        name: &str,
    ) -> Result<CreatedEntry, OperationsError> {
        const OPERATION: &str = "create_folder";
        let parent = self.resolve_parent(parent)?;
        let entry_name = validated_entry_name(name, OPERATION)?;
        let new_absolute = parent.absolute.join(entry_name.as_str());
        fs::create_dir(extended_io_path(&new_absolute))
            .map_err(|source| create_error(OPERATION, &new_absolute, source))?;
        let new_relative = parent.relative.join(entry_name.as_str());
        let entry_id = self.paths.make_entry_id(&parent.root_id, &new_relative)?;
        let transaction = Transaction::complete(
            UndoOperation::CreateFolder,
            vec![UndoStep::created_folder(entry_id.clone(), new_absolute)],
        );
        Ok(CreatedEntry {
            entry_id,
            name: entry_name,
            transaction,
        })
    }

    /// Creates an empty file under `parent`.
    ///
    /// The name must pass [`validate_new_entry_name`]; the file is created
    /// with an exclusive create so an existing entry is never replaced. The
    /// returned transaction rolls back by removing the file while it stays
    /// empty.
    pub fn create_file(
        &self,
        parent: &DirTarget,
        name: &str,
    ) -> Result<CreatedEntry, OperationsError> {
        const OPERATION: &str = "create_file";
        let parent = self.resolve_parent(parent)?;
        let entry_name = validated_entry_name(name, OPERATION)?;
        let new_absolute = parent.absolute.join(entry_name.as_str());
        fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(extended_io_path(&new_absolute))
            .map_err(|source| create_error(OPERATION, &new_absolute, source))?;
        let new_relative = parent.relative.join(entry_name.as_str());
        let entry_id = self.paths.make_entry_id(&parent.root_id, &new_relative)?;
        let transaction = Transaction::complete(
            UndoOperation::CreateFile,
            vec![UndoStep::created_file(entry_id.clone(), new_absolute)],
        );
        Ok(CreatedEntry {
            entry_id,
            name: entry_name,
            transaction,
        })
    }

    /// Creates an empty folder under `parent`, falling back to the smallest
    /// free `{stem} ({n}){ext}` suffix when the requested name is occupied.
    ///
    /// The fallback mirrors the paste `CollisionPolicy::AutoRename` so the
    /// default name of a new entry never blocks creation; other failures
    /// (including invalid names) propagate unchanged.
    pub fn create_folder_auto(
        &self,
        parent: &DirTarget,
        name: &str,
    ) -> Result<CreatedEntry, OperationsError> {
        self.create_entry_auto(parent, name, true)
    }

    /// Creates an empty file under `parent`, falling back to the smallest
    /// free `{stem} ({n}){ext}` suffix when the requested name is occupied.
    ///
    /// The fallback mirrors [`Self::create_folder_auto`]; the exclusive
    /// create is kept so an existing entry is never replaced.
    pub fn create_file_auto(
        &self,
        parent: &DirTarget,
        name: &str,
    ) -> Result<CreatedEntry, OperationsError> {
        self.create_entry_auto(parent, name, false)
    }

    /// Shared create-with-fallback body for [`Self::create_folder_auto`] and
    /// [`Self::create_file_auto`].
    fn create_entry_auto(
        &self,
        parent: &DirTarget,
        name: &str,
        folder: bool,
    ) -> Result<CreatedEntry, OperationsError> {
        let plain = if folder {
            self.create_folder(parent, name)
        } else {
            self.create_file(parent, name)
        };
        match plain {
            Ok(created) => Ok(created),
            Err(OperationsError::Conflict { .. }) => {
                let parent = self.resolve_parent(parent)?;
                let (new_absolute, entry_name) =
                    auto_rename_candidate(&parent.absolute, OsStr::new(name), "create_entry")?;
                let new_relative = parent.relative.join(entry_name.as_str());
                let entry_id = self.paths.make_entry_id(&parent.root_id, &new_relative)?;
                let (operation, step) = if folder {
                    const OPERATION: &str = "create_folder";
                    fs::create_dir(extended_io_path(&new_absolute))
                        .map_err(|source| create_error(OPERATION, &new_absolute, source))?;
                    (
                        UndoOperation::CreateFolder,
                        UndoStep::created_folder(entry_id.clone(), new_absolute),
                    )
                } else {
                    const OPERATION: &str = "create_file";
                    fs::OpenOptions::new()
                        .write(true)
                        .create_new(true)
                        .open(extended_io_path(&new_absolute))
                        .map_err(|source| create_error(OPERATION, &new_absolute, source))?;
                    (
                        UndoOperation::CreateFile,
                        UndoStep::created_file(entry_id.clone(), new_absolute),
                    )
                };
                Ok(CreatedEntry {
                    entry_id,
                    name: entry_name,
                    transaction: Transaction::complete(operation, vec![step]),
                })
            }
            Err(error) => Err(error),
        }
    }

    /// Renames an entry in place under its current parent.
    ///
    /// The new name must pass [`validate_new_entry_name`]; an occupied target
    /// is rejected with [`OperationsError::Conflict`] and the entry is never
    /// replaced. Renaming to the identical name is a no-op whose transaction
    /// holds no step, so pushing it leaves the undo scope unchanged.
    pub fn rename(
        &self,
        target: &DirTarget,
        new_name: &str,
    ) -> Result<RenamedEntry, OperationsError> {
        const OPERATION: &str = "rename";
        let resolved = self
            .paths
            .resolve_dir_target(target, PathIntent::ModifyEntry)?;
        let entry_name = validated_entry_name(new_name, OPERATION)?;
        let from_absolute = resolved.absolute().to_path_buf();
        let parent = resolved
            .absolute()
            .parent()
            .ok_or_else(|| conflict(OPERATION, resolved.absolute()))?;
        let to_absolute = parent.join(entry_name.as_str());
        if resolved.relative().as_os_str().is_empty() {
            // The registered root itself is not a renameable entry.
            return Err(conflict(OPERATION, &from_absolute));
        }
        if to_absolute == from_absolute {
            let entry_id = self
                .paths
                .make_entry_id(resolved.root_id(), resolved.relative())?;
            return Ok(RenamedEntry {
                entry_id,
                name: entry_name,
                transaction: Transaction::complete(UndoOperation::Rename, Vec::new()),
            });
        }
        // The existence pre-check must not treat the renamed entry itself as
        // an occupant: Windows resolves paths case-insensitively, so a
        // case-only rename (notes.txt to NOTES.txt) hits the source path.
        let renames_within_itself = to_absolute
            .as_os_str()
            .eq_ignore_ascii_case(from_absolute.as_os_str());
        if !renames_within_itself && io_entry_exists(&to_absolute) {
            return Err(conflict(OPERATION, &to_absolute));
        }
        fs::rename(
            extended_io_path(&from_absolute),
            extended_io_path(&to_absolute),
        )
        .map_err(|source| rename_error(OPERATION, &to_absolute, source))?;
        let parent_relative = resolved.relative().parent().unwrap_or(Path::new(""));
        let new_relative = parent_relative.join(entry_name.as_str());
        let entry_id = self.paths.make_entry_id(resolved.root_id(), new_relative)?;
        let transaction = Transaction::complete(
            UndoOperation::Rename,
            vec![UndoStep::renamed(
                entry_id.clone(),
                from_absolute,
                to_absolute,
            )],
        );
        Ok(RenamedEntry {
            entry_id,
            name: entry_name,
            transaction,
        })
    }

    /// Deletes the entry at `target`.
    ///
    /// Fixed-medium entries move to the injected recycle-bin sink and return
    /// a transaction with one undo step. Removable, network, and unknown
    /// media have no recycle-bin semantics: without `allow_permanent` the
    /// call fails with [`OperationsError::Irreversible`], with the flag the
    /// entry is purged permanently and the returned transaction holds no
    /// step, so it must not be pushed onto the undo scope (ADR-0004).
    pub fn delete(
        &self,
        target: &DirTarget,
        allow_permanent: bool,
    ) -> Result<DeletedEntry, OperationsError> {
        const OPERATION: &str = "delete";
        let resolved = self
            .paths
            .resolve_dir_target(target, PathIntent::ModifyEntry)?;
        let entry_path = resolved.absolute().to_path_buf();
        if resolved.relative().as_os_str().is_empty() {
            // The registered root itself is not a deletable entry.
            return Err(conflict(OPERATION, &entry_path));
        }
        let sink = self
            .recycle_sink
            .ok_or_else(|| OperationsError::CapabilityUnavailable {
                context: DiagnosticContext::with_path(OPERATION, &entry_path),
            })?;
        let medium = match self.media {
            Some(probe) => probe.classify(&entry_path).unwrap_or(MediaKind::Unknown),
            None => MediaKind::Unknown,
        };
        let entry_id = self
            .paths
            .make_entry_id(resolved.root_id(), resolved.relative())?;
        match medium {
            MediaKind::Fixed => {
                let recycle = sink
                    .recycle(&entry_path)
                    .map_err(|source| delete_error(OPERATION, &entry_path, source))?;
                let transaction = Transaction::complete(
                    UndoOperation::Delete,
                    vec![UndoStep::deleted(entry_id.clone(), entry_path, recycle)],
                );
                Ok(DeletedEntry {
                    entry_id,
                    transaction,
                })
            }
            MediaKind::Removable | MediaKind::Network | MediaKind::Unknown => {
                if !allow_permanent {
                    return Err(OperationsError::Irreversible {
                        context: DiagnosticContext::with_path(OPERATION, &entry_path),
                    });
                }
                sink.purge(&entry_path)
                    .map_err(|source| delete_error(OPERATION, &entry_path, source))?;
                // ADR-0004: permanent deletes never enter the undo stack.
                let transaction = Transaction::complete(UndoOperation::Delete, Vec::new());
                Ok(DeletedEntry {
                    entry_id,
                    transaction,
                })
            }
        }
    }

    /// Transfers the entry at `source` into `dest_parent` for a paste.
    ///
    /// The entry keeps its name. An occupied destination is rejected with
    /// [`OperationsError::Conflict`] and never replaced; moving onto the
    /// entry's own path is a no-op whose transaction holds no step, while
    /// copying onto it is a collision. A move within one volume is a rename;
    /// a cross-volume move degrades to copy plus delete without pretending to
    /// be atomic (ADR-0004). Copy products record an empty transaction
    /// and must not be pushed onto the undo scope.
    pub fn transfer(
        &self,
        source: &DirTarget,
        dest_parent: &DirTarget,
        intent: PasteIntent,
    ) -> Result<TransferredEntry, OperationsError> {
        let run = TransferRun {
            allow_permanent_overwrite: false,
            observer: None,
            is_cancelled: &|| false,
        };
        match self.transfer_with(source, dest_parent, intent, CollisionPolicy::Refuse, &run)? {
            TransferStep::Placed(entry) => Ok(entry),
            // Refuse never skips: the arm only keeps the match exhaustive.
            TransferStep::Skipped(_) => {
                unreachable!("CollisionPolicy::Refuse cannot produce a skipped step")
            }
        }
    }

    /// Transfers several entries into `dest_parent` as one batch paste
    /// operation (ADR-0004: one operation, one undo step).
    ///
    /// Each source goes through [`Self::transfer_with`] with the requested
    /// intent; when a destination name is occupied the engine asks `decide`
    /// with the comparable metadata and applies the answer: replace, keep
    /// both, skip, or cancel the remaining entries. `apply_to_remaining`
    /// reuses the first answer for every later conflict without asking
    /// again. A failed entry does not abort the batch; the successful part
    /// merges into one transaction, and a cancel answer counts its undecided
    /// and remaining entries as neither failures nor skips. Entries without
    /// a conflict fall back to keep-both (`CollisionPolicy::AutoRename`).
    ///
    /// Progress merges across the whole run: each source reports from a zero
    /// baseline, so the merged stream accumulates totals and done counters
    /// across sources. Cancellation between entries stops the run with
    /// [`OperationsError::Cancelled`]; per-source failures surface in the
    /// report instead of the error.
    pub fn transfer_batch(
        &self,
        sources: &[DirTarget],
        dest_parent: &DirTarget,
        intent: PasteIntent,
        run: &TransferRun<'_>,
        decide: &mut dyn FnMut(&ConflictInfo) -> CollisionDecision,
    ) -> Result<BatchPasteReport, OperationsError> {
        const OPERATION: &str = "transfer_batch";
        let TransferRun {
            observer,
            is_cancelled,
            ..
        } = *run;
        let dest = self.resolve_parent(dest_parent)?;
        if (is_cancelled)() {
            return Err(cancelled_error(OPERATION, &dest.absolute));
        }
        let progress = BatchProgress::new(observer);
        let mut placed: Vec<TransferredEntry> = Vec::new();
        let mut skipped: Vec<SkippedEntry> = Vec::new();
        let mut failures: Vec<BatchPasteFailure> = Vec::new();
        let mut merged_steps: Vec<UndoStep> = Vec::new();
        let mut remembered: Option<CollisionAnswer> = None;
        for (index, source) in sources.iter().enumerate() {
            if (is_cancelled)() {
                return Err(cancelled_error(OPERATION, &dest.absolute));
            }
            progress.begin_source();
            let answer = match remembered {
                Some(answer) => Some(answer),
                None => match self.conflict_info(source, &dest) {
                    Some(info) => {
                        let decision = decide(&info);
                        if decision.apply_to_remaining {
                            remembered = Some(decision.action);
                        }
                        Some(decision.action)
                    }
                    // The destination name is free: the transfer runs under
                    // the batch default and asks nothing.
                    None => None,
                },
            };
            if answer == Some(CollisionAnswer::CancelRemaining) {
                // The undecided entry and every remaining one do not run and
                // count neither as failures nor as skips (ADR-0004).
                return Ok(BatchPasteReport {
                    cancelled_unprocessed: sources.len() - index,
                    transaction: Transaction::partial(batch_operation(intent), merged_steps),
                    transferred: placed,
                    skipped,
                    failures,
                });
            }
            // The batch-wide progress wrapper reports from a per-source zero
            // baseline; everything else comes from the shared run knobs.
            let source_run = TransferRun {
                observer: Some(&progress),
                ..*run
            };
            match self.run_batch_step(source, dest_parent, intent, answer, &source_run) {
                Ok(TransferStep::Placed(entry)) => {
                    merged_steps.extend(entry.transaction.steps().iter().cloned());
                    placed.push(entry);
                }
                Ok(TransferStep::Skipped(entry)) => {
                    // The skip keeps the source identity so the interface can
                    // locate the untouched entry in the list.
                    skipped.push(entry);
                }
                Err(OperationsError::Cancelled { .. }) => {
                    return Err(cancelled_error(OPERATION, &dest.absolute));
                }
                Err(error) => {
                    // The failure record carries the target's own logical id:
                    // re-resolving a vanished source could abort the whole
                    // batch just for bookkeeping.
                    failures.push(BatchPasteFailure {
                        source: source.entry_id().clone(),
                        reason: error.message_key(),
                    });
                }
            }
        }
        let transaction = if skipped.is_empty() && failures.is_empty() {
            Transaction::complete(batch_operation(intent), merged_steps)
        } else {
            Transaction::partial(batch_operation(intent), merged_steps)
        };
        Ok(BatchPasteReport {
            transferred: placed,
            skipped,
            failures,
            cancelled_unprocessed: 0,
            transaction,
        })
    }

    /// Runs one batch entry: an answered conflict maps to the collision
    /// policy the answer implies, and a conflict without an answer falls
    /// back to keep-both so the batch default never destroys data.
    fn run_batch_step(
        &self,
        source: &DirTarget,
        dest_parent: &DirTarget,
        intent: PasteIntent,
        answer: Option<CollisionAnswer>,
        run: &TransferRun<'_>,
    ) -> Result<TransferStep, OperationsError> {
        let collision = match answer {
            Some(CollisionAnswer::Replace) => CollisionPolicy::Replace,
            Some(CollisionAnswer::KeepBoth) | None => CollisionPolicy::AutoRename,
            Some(CollisionAnswer::Skip) => CollisionPolicy::Skip,
            // A cancel answer never reaches here: the batch loop stops first.
            Some(CollisionAnswer::CancelRemaining) => CollisionPolicy::Skip,
        };
        self.transfer_with(source, dest_parent, intent, collision, run)
    }

    /// Builds the conflict metadata for a source whose destination name is
    /// taken, or `None` when the destination name is free.
    fn conflict_info(&self, source: &DirTarget, dest: &ParentTarget) -> Option<ConflictInfo> {
        let resolved = self
            .paths
            .resolve_dir_target(source, PathIntent::ModifyEntry)
            .ok()?;
        let entry_os_name = resolved.relative().file_name()?.to_owned();
        let occupant_absolute = dest.absolute.join(&entry_os_name);
        if !io_entry_exists(&occupant_absolute) {
            return None;
        }
        let source_absolute = resolved.absolute().to_path_buf();
        let overwrite_undoable = !matches!(
            self.classify_medium(&dest.absolute),
            MediaKind::Network | MediaKind::Unknown
        );
        Some(ConflictInfo {
            name: EntryName::new(entry_os_name.to_string_lossy().as_ref())?,
            occupant: entry_metadata(&occupant_absolute),
            incoming: entry_metadata(&source_absolute),
            overwrite_undoable,
        })
    }

    /// Classifies the medium behind a path; unknown without a probe or when
    /// the probe refuses the path.
    fn classify_medium(&self, path: &Path) -> MediaKind {
        match self.media {
            Some(probe) => probe.classify(path).unwrap_or(MediaKind::Unknown),
            None => MediaKind::Unknown,
        }
    }

    /// [`Self::transfer`] with a collision policy, progress reporting, and
    /// cooperative cancellation.
    ///
    /// [`CollisionPolicy::AutoRename`] resolves an occupied destination by
    /// picking the smallest free `{stem} ({n}){ext}` suffix;
    /// [`CollisionPolicy::Replace`] stages or purges the occupant per the
    /// destination medium (ADR-0004); [`CollisionPolicy::Skip`] leaves
    /// destination and source untouched and reports a skipped entry; copying
    /// an entry onto its own path stays a collision under the other policies.
    /// Cancellation is checked before each produced entry and once after the
    /// last one; a cancelled folder copy removes the entries it created (best
    /// effort) and fails with [`OperationsError::Cancelled`]. A single
    /// `fs::copy` call cannot be interrupted mid-file, so one large file
    /// delays cancellation until it completes. Progress is reported after
    /// each entry; a single file reports one entry pair.
    pub fn transfer_with(
        &self,
        source: &DirTarget,
        dest_parent: &DirTarget,
        intent: PasteIntent,
        collision: CollisionPolicy,
        run: &TransferRun<'_>,
    ) -> Result<TransferStep, OperationsError> {
        const OPERATION: &str = "transfer";
        let TransferRun {
            allow_permanent_overwrite,
            observer,
            is_cancelled,
        } = *run;
        let source = self
            .paths
            .resolve_dir_target(source, PathIntent::ModifyEntry)?;
        let dest = self.resolve_parent(dest_parent)?;
        if (is_cancelled)() {
            return Err(cancelled_error(OPERATION, source.absolute()));
        }
        if source.relative().as_os_str().is_empty() {
            // The registered root itself is not a transferable entry.
            return Err(conflict(OPERATION, source.absolute()));
        }
        let entry_os_name = source
            .relative()
            .file_name()
            .ok_or_else(|| conflict(OPERATION, source.absolute()))?
            .to_owned();
        let mut final_name = EntryName::new(entry_os_name.to_string_lossy().as_ref())
            .ok_or_else(|| conflict(OPERATION, source.absolute()))?;
        let from_absolute = source.absolute().to_path_buf();
        let mut to_absolute = dest.absolute.join(&entry_os_name);
        let is_directory = match fs::symlink_metadata(extended_io_path(&from_absolute)) {
            Ok(metadata) => metadata.is_dir(),
            Err(_) => {
                return Err(OperationsError::InvalidTarget {
                    context: DiagnosticContext::with_path(OPERATION, &from_absolute),
                });
            }
        };
        let mut overwrite_step: Option<UndoStep> = None;
        if to_absolute == from_absolute {
            if intent == PasteIntent::Copy {
                return Err(conflict(OPERATION, &to_absolute));
            }
            let entry_id = self
                .paths
                .make_entry_id(source.root_id(), source.relative())?;
            return Ok(TransferStep::Placed(TransferredEntry {
                entry_id,
                name: final_name,
                transaction: Transaction::complete(UndoOperation::Move, Vec::new()),
            }));
        }
        if io_entry_exists(&to_absolute) {
            match collision {
                CollisionPolicy::Refuse => return Err(conflict(OPERATION, &to_absolute)),
                CollisionPolicy::AutoRename => {
                    let (candidate_path, candidate_name) =
                        auto_rename_candidate(&dest.absolute, &entry_os_name, OPERATION)?;
                    to_absolute = candidate_path;
                    final_name = candidate_name;
                }
                CollisionPolicy::Skip => {
                    let entry_id = self
                        .paths
                        .make_entry_id(source.root_id(), source.relative())?;
                    return Ok(TransferStep::Skipped(SkippedEntry {
                        entry_id,
                        name: final_name,
                    }));
                }
                CollisionPolicy::Replace => {
                    overwrite_step = self.resolve_overwrite(
                        OPERATION,
                        &dest,
                        &entry_os_name,
                        &to_absolute,
                        allow_permanent_overwrite,
                    )?;
                }
            }
        }
        // A staged occupant must return to its destination when the transfer
        // fails or is cancelled: without the compensation the replaced file
        // would be stranded in the session area with no transaction holding
        // its backup (ADR-0004).
        let staged_occupant = match &overwrite_step {
            Some(UndoStep::Overwrote { target, staged, .. }) => {
                Some((target.clone(), staged.clone()))
            }
            _ => None,
        };
        let outcome: Result<TransferStep, OperationsError> = (|| {
            let new_relative = dest
                .relative
                .join(to_absolute.file_name().expect("candidate has a file name"));
            match intent {
                PasteIntent::Copy => {
                    let steps: Vec<UndoStep> = overwrite_step.into_iter().collect();
                    if is_directory {
                        self.copy_tree(
                            &from_absolute,
                            &to_absolute,
                            observer,
                            is_cancelled,
                            OPERATION,
                        )?;
                    } else {
                        let bytes_total = fs::symlink_metadata(extended_io_path(&from_absolute))
                            .map(|metadata| metadata.len())
                            .unwrap_or(0);
                        report_progress(
                            observer,
                            TransferProgress {
                                entries_total: 1,
                                entries_done: 0,
                                bytes_total,
                                bytes_done: 0,
                            },
                        );
                        let copied = fs::copy(
                            extended_io_path(&from_absolute),
                            extended_io_path(&to_absolute),
                        )
                        .map_err(|err| copy_error(OPERATION, &to_absolute, err))?;
                        if (is_cancelled)() {
                            let _ = fs::remove_file(extended_io_path(&to_absolute));
                            return Err(cancelled_error(OPERATION, &to_absolute));
                        }
                        report_progress(
                            observer,
                            TransferProgress {
                                entries_total: 1,
                                entries_done: 1,
                                bytes_total,
                                bytes_done: copied,
                            },
                        );
                    }
                    let entry_id = self.paths.make_entry_id(&dest.root_id, &new_relative)?;
                    // ADR-0004: the copy product itself is never undone; only a
                    // staged overwrite makes the transaction undoable, restoring
                    // the replaced occupant while the product stays.
                    let transaction = Transaction::complete(UndoOperation::Copy, steps);
                    Ok(TransferStep::Placed(TransferredEntry {
                        entry_id,
                        name: final_name,
                        transaction,
                    }))
                }
                PasteIntent::Move => {
                    if is_directory {
                        // Folder renames within one volume commit directly; a
                        // cross-volume folder move needs a recursive rollback and
                        // is refused until that ticket lands.
                        fs::rename(
                            extended_io_path(&from_absolute),
                            extended_io_path(&to_absolute),
                        )
                        .map_err(|err| {
                            if err.raw_os_error() == Some(ERROR_NOT_SAME_DEVICE) {
                                OperationsError::FolderCrossVolume {
                                    context: DiagnosticContext::with_path(OPERATION, &to_absolute),
                                }
                            } else {
                                move_error(OPERATION, &to_absolute, err)
                            }
                        })?;
                    } else {
                        rename_or_transfer(&from_absolute, &to_absolute)
                            .map_err(|err| move_error(OPERATION, &to_absolute, err))?;
                    }
                    let entry_id = self.paths.make_entry_id(&dest.root_id, &new_relative)?;
                    // Steps in application order: the staged occupant, then the
                    // moved product. The rollback walks them in reverse, so a
                    // move-with-overwrite first frees the destination (moving the
                    // product back to the source) and then restores the staged
                    // occupant into it (ADR-0004「移动加覆盖」).
                    let mut steps: Vec<UndoStep> = overwrite_step.into_iter().collect();
                    steps.push(UndoStep::moved(
                        entry_id.clone(),
                        from_absolute,
                        to_absolute,
                    ));
                    let transaction = Transaction::complete(UndoOperation::Move, steps);
                    Ok(TransferStep::Placed(TransferredEntry {
                        entry_id,
                        name: final_name,
                        transaction,
                    }))
                }
            }
        })();
        match outcome {
            Ok(step) => Ok(step),
            Err(error) => {
                if let Some((target, staged)) = staged_occupant
                    && let Some(sink) = self.overwrite_stage
                {
                    // Best effort: a failed restore leaves the backup in the
                    // session area instead of destroying the occupant.
                    let _ = sink.restore(&staged, &target);
                }
                Err(error)
            }
        }
    }

    /// Resolves a `Replace` collision at `to_absolute` per the destination
    /// medium: a local destination stages the occupant through the injected
    /// capability and yields the undoable overwrite step, while a network or
    /// unknown destination deletes the occupant behind
    /// `allow_permanent_overwrite` and yields no step (ADR-0004).
    ///
    /// A folder occupant is refused with a conflict on every medium:
    /// replacing a folder has merge semantics this engine does not take on,
    /// and a silent recursive purge would destroy the whole tree.
    fn resolve_overwrite(
        &self,
        operation: &'static str,
        dest: &ParentTarget,
        occupant_name: &OsStr,
        occupant_absolute: &Path,
        allow_permanent_overwrite: bool,
    ) -> Result<Option<UndoStep>, OperationsError> {
        let metadata = fs::symlink_metadata(extended_io_path(occupant_absolute))
            .map_err(|_| conflict(operation, occupant_absolute))?;
        if metadata.is_dir() {
            return Err(conflict(operation, occupant_absolute));
        }
        if matches!(
            self.classify_medium(&dest.absolute),
            MediaKind::Network | MediaKind::Unknown
        ) {
            if !allow_permanent_overwrite {
                return Err(OperationsError::Irreversible {
                    context: DiagnosticContext::with_path(operation, occupant_absolute),
                });
            }
            let sink = self
                .recycle_sink
                .ok_or_else(|| OperationsError::CapabilityUnavailable {
                    context: DiagnosticContext::with_path(operation, occupant_absolute),
                })?;
            sink.purge(occupant_absolute)
                .map_err(|source| delete_error(operation, occupant_absolute, source))?;
            return Ok(None);
        }
        let sink = self
            .overwrite_stage
            .ok_or_else(|| OperationsError::CapabilityUnavailable {
                context: DiagnosticContext::with_path(operation, occupant_absolute),
            })?;
        let staged = sink
            .stage(occupant_absolute)
            .map_err(|source| stage_error(operation, occupant_absolute, source))?;
        let occupant_relative = dest.relative.join(occupant_name);
        let occupant_entry_id = self
            .paths
            .make_entry_id(&dest.root_id, &occupant_relative)?;
        Ok(Some(UndoStep::overwrote(
            occupant_entry_id,
            occupant_absolute.to_path_buf(),
            staged,
        )))
    }

    /// Recursively copies the folder at `source` to the fresh folder at
    /// `dest`, reporting entry-granular progress and honouring cancellation
    /// between entries. A cancelled copy removes what it created.
    fn copy_tree(
        &self,
        source: &Path,
        dest: &Path,
        observer: Option<&dyn TransferObserver>,
        is_cancelled: &dyn Fn() -> bool,
        operation: &'static str,
    ) -> Result<(), OperationsError> {
        let plan = plan_copy_tree(source, dest, operation)?;
        let mut progress = TransferProgress {
            entries_total: plan.len() as u64,
            entries_done: 0,
            bytes_total: plan.iter().map(|entry| entry.size).sum(),
            bytes_done: 0,
        };
        let mut created: Vec<(PathBuf, bool)> = Vec::new();
        if (is_cancelled)() {
            return Err(cancelled_error(operation, dest));
        }
        for planned in &plan {
            if (is_cancelled)() {
                remove_created(&created);
                return Err(cancelled_error(operation, dest));
            }
            if planned.is_dir {
                fs::create_dir(extended_io_path(&planned.dest))
                    .map_err(|err| copy_error(operation, &planned.dest, err))?;
                created.push((planned.dest.clone(), true));
            } else {
                let copied = fs::copy(
                    extended_io_path(&planned.source),
                    extended_io_path(&planned.dest),
                )
                .map_err(|err| copy_error(operation, &planned.dest, err))?;
                created.push((planned.dest.clone(), false));
                progress.bytes_done += copied;
            }
            progress.entries_done += 1;
            report_progress(observer, progress);
        }
        if (is_cancelled)() {
            remove_created(&created);
            return Err(cancelled_error(operation, dest));
        }
        Ok(())
    }

    fn resolve_parent(&self, parent: &DirTarget) -> Result<ParentTarget, OperationsError> {
        let resolved = self
            .paths
            .resolve_dir_target(parent, PathIntent::LocateDirectory)?;
        Ok(ParentTarget {
            root_id: resolved.root_id().clone(),
            relative: resolved.relative().to_path_buf(),
            absolute: resolved.absolute().to_path_buf(),
        })
    }
}

fn validated_entry_name(name: &str, operation: &'static str) -> Result<EntryName, OperationsError> {
    let invalid = || OperationsError::InvalidName {
        context: DiagnosticContext::with_path(operation, Path::new(name)),
    };
    validate_new_entry_name(OsStr::new(name)).map_err(|_| invalid())?;
    EntryName::new(name).ok_or_else(invalid)
}

fn create_error(operation: &'static str, path: &Path, source: io::Error) -> OperationsError {
    let context = DiagnosticContext::with_path(operation, path);
    match source.kind() {
        io::ErrorKind::AlreadyExists => OperationsError::Conflict { context },
        io::ErrorKind::PermissionDenied => OperationsError::PermissionDenied { context, source },
        _ => OperationsError::CreateFailed { context, source },
    }
}

fn rename_error(operation: &'static str, path: &Path, source: io::Error) -> OperationsError {
    let context = DiagnosticContext::with_path(operation, path);
    match source.kind() {
        io::ErrorKind::PermissionDenied => OperationsError::PermissionDenied { context, source },
        _ => OperationsError::RenameFailed { context, source },
    }
}

fn delete_error(operation: &'static str, path: &Path, source: io::Error) -> OperationsError {
    let context = DiagnosticContext::with_path(operation, path);
    match source.kind() {
        io::ErrorKind::PermissionDenied => OperationsError::PermissionDenied { context, source },
        _ => OperationsError::DeleteFailed { context, source },
    }
}

fn copy_error(operation: &'static str, path: &Path, source: io::Error) -> OperationsError {
    let context = DiagnosticContext::with_path(operation, path);
    match source.kind() {
        io::ErrorKind::PermissionDenied => OperationsError::PermissionDenied { context, source },
        _ => OperationsError::CopyFailed { context, source },
    }
}

fn move_error(operation: &'static str, path: &Path, source: io::Error) -> OperationsError {
    let context = DiagnosticContext::with_path(operation, path);
    match source.kind() {
        io::ErrorKind::PermissionDenied => OperationsError::PermissionDenied { context, source },
        _ => OperationsError::MoveFailed { context, source },
    }
}

/// Moves `from` to `to`, degrading a cross-volume move to copy plus delete
/// (Windows reports OS error 17 when a rename crosses file systems). The
/// degradation is not atomic by design (ADR-0004); the engine and the undo
/// rollback share this helper so both directions degrade the same way.
pub(crate) fn rename_or_transfer(from: &Path, to: &Path) -> io::Result<()> {
    match fs::rename(extended_io_path(from), extended_io_path(to)) {
        Ok(()) => Ok(()),
        Err(error) if error.raw_os_error() == Some(ERROR_NOT_SAME_DEVICE) => {
            fs::copy(extended_io_path(from), extended_io_path(to))?;
            fs::remove_file(extended_io_path(from))?;
            Ok(())
        }
        Err(error) => Err(error),
    }
}

const ERROR_NOT_SAME_DEVICE: i32 = 17;

fn conflict(operation: &'static str, path: &Path) -> OperationsError {
    OperationsError::Conflict {
        context: DiagnosticContext::with_path(operation, path),
    }
}

fn io_entry_exists(path: &Path) -> bool {
    fs::symlink_metadata(extended_io_path(path)).is_ok()
}

fn cancelled_error(operation: &'static str, path: &Path) -> OperationsError {
    OperationsError::Cancelled {
        context: DiagnosticContext::with_path(operation, path),
    }
}

fn report_progress(observer: Option<&dyn TransferObserver>, progress: TransferProgress) {
    if let Some(observer) = observer {
        observer.on_progress(progress);
    }
}

/// The undo operation kind of a batch paste run.
fn batch_operation(intent: PasteIntent) -> UndoOperation {
    match intent {
        PasteIntent::Copy => UndoOperation::Copy,
        PasteIntent::Move => UndoOperation::Move,
    }
}

/// Reads the comparable metadata of one conflict side; unreadable fields
/// stay `None` instead of failing the conflict decision.
fn entry_metadata(path: &Path) -> ConflictSide {
    match fs::symlink_metadata(extended_io_path(path)) {
        Ok(metadata) => ConflictSide {
            size: Some(metadata.len()),
            modified_unix: metadata
                .modified()
                .ok()
                .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
                .map(|duration| duration.as_secs() as i64),
        },
        Err(_) => ConflictSide::default(),
    }
}

fn stage_error(operation: &'static str, path: &Path, source: io::Error) -> OperationsError {
    // Staging moves the replaced occupant aside, so the failure surfaces
    // through the move-failure summary without a new locale key.
    move_error(operation, path, source)
}

/// Merges per-source transfer snapshots into one batch stream. Every source
/// reports from a zero baseline, so resetting the baseline before each
/// source lets the merged totals accumulate across sources; a folder source
/// adds its planned totals with its first snapshot.
struct BatchProgress<'a> {
    sink: Option<&'a dyn TransferObserver>,
    state: RefCell<BatchProgressState>,
}

struct BatchProgressState {
    total: TransferProgress,
    last: TransferProgress,
}

impl<'a> BatchProgress<'a> {
    fn new(sink: Option<&'a dyn TransferObserver>) -> Self {
        Self {
            sink,
            state: RefCell::new(BatchProgressState {
                total: TransferProgress::default(),
                last: TransferProgress::default(),
            }),
        }
    }

    /// Resets the per-source baseline so the next source's snapshots
    /// accumulate from zero into the merged totals.
    fn begin_source(&self) {
        self.state.borrow_mut().last = TransferProgress::default();
    }
}

impl TransferObserver for BatchProgress<'_> {
    fn on_progress(&self, snapshot: TransferProgress) {
        let mut state = self.state.borrow_mut();
        state.total.entries_total += snapshot
            .entries_total
            .saturating_sub(state.last.entries_total);
        state.total.entries_done += snapshot
            .entries_done
            .saturating_sub(state.last.entries_done);
        state.total.bytes_total += snapshot.bytes_total.saturating_sub(state.last.bytes_total);
        state.total.bytes_done += snapshot.bytes_done.saturating_sub(state.last.bytes_done);
        state.last = snapshot;
        if let Some(sink) = self.sink {
            sink.on_progress(state.total);
        }
    }
}

/// One planned entry of a folder copy, parents before children so a reverse
/// pass removes the tree bottom-up.
struct PlannedEntry {
    source: PathBuf,
    dest: PathBuf,
    size: u64,
    is_dir: bool,
}

/// Plans the copy of `source` into the fresh folder `dest` breadth-first.
///
/// The destination is a fresh folder, so planned names never collide among
/// themselves; unreadable or vanished inner entries fail the copy.
fn plan_copy_tree(
    source: &Path,
    dest: &Path,
    operation: &'static str,
) -> Result<Vec<PlannedEntry>, OperationsError> {
    let mut plan = Vec::new();
    let mut queue = VecDeque::new();
    let root_metadata = fs::symlink_metadata(extended_io_path(source))
        .map_err(|err| copy_error(operation, source, err))?;
    plan.push(PlannedEntry {
        source: source.to_path_buf(),
        dest: dest.to_path_buf(),
        size: 0,
        is_dir: root_metadata.is_dir(),
    });
    queue.push_back((source.to_path_buf(), dest.to_path_buf()));
    while let Some((src_dir, dst_dir)) = queue.pop_front() {
        let reader = fs::read_dir(extended_io_path(&src_dir))
            .map_err(|err| copy_error(operation, &src_dir, err))?;
        for item in reader {
            let item = item.map_err(|err| copy_error(operation, &src_dir, err))?;
            let metadata = item
                .metadata()
                .map_err(|err| copy_error(operation, &src_dir, err))?;
            let child_source = item.path();
            let child_name = item.file_name();
            let child_dest = dst_dir.join(&child_name);
            let is_dir = metadata.is_dir();
            plan.push(PlannedEntry {
                source: child_source.clone(),
                dest: child_dest.clone(),
                size: if is_dir { 0 } else { metadata.len() },
                is_dir,
            });
            if is_dir {
                queue.push_back((child_source, child_dest));
            }
        }
    }
    Ok(plan)
}

/// Removes entries this transfer created, children before parents; failures
/// are ignored (best effort on entries an external process may hold open).
fn remove_created(created: &[(PathBuf, bool)]) {
    for (path, is_dir) in created.iter().rev() {
        let result = if *is_dir {
            fs::remove_dir(extended_io_path(path))
        } else {
            fs::remove_file(extended_io_path(path))
        };
        let _ = result;
    }
}

/// Picks the smallest free `{stem} ({n}){ext}` name next to an occupied one,
/// starting at 2 and bounded so the search stays predictable. The stem keeps
/// everything before the last dot; a leading-dot name is treated as one stem
/// without an extension.
fn auto_rename_candidate(
    dest_dir: &Path,
    original: &OsStr,
    operation: &'static str,
) -> Result<(PathBuf, EntryName), OperationsError> {
    let text = original.to_string_lossy();
    let (stem, extension) = match text.rsplit_once('.') {
        Some((stem, extension)) if !stem.is_empty() => (stem, Some(extension)),
        _ => (text.as_ref(), None),
    };
    for n in 2..=10_000u32 {
        let candidate = match extension {
            Some(extension) => format!("{stem} ({n}).{extension}"),
            None => format!("{stem} ({n})"),
        };
        let candidate_path = dest_dir.join(OsStr::new(&candidate));
        if io_entry_exists(&candidate_path) {
            continue;
        }
        if validate_new_entry_name(OsStr::new(&candidate)).is_err() {
            continue;
        }
        let name = EntryName::new(&candidate).expect("a validated candidate satisfies EntryName");
        return Ok((candidate_path, name));
    }
    Err(conflict(operation, dest_dir))
}
