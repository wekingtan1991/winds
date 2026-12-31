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

use std::collections::VecDeque;
use std::ffi::OsStr;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use thiserror::Error;

use crate::contract::{DirTarget, EntryId, EntryName, RootId};
use crate::diagnostics::{DiagnosedError, DiagnosticContext, MessageKey, UserFacingError};
use crate::paths::{PathEngine, PathIntent, PathsError, extended_io_path, validate_new_entry_name};
use crate::undo::{RecycleEntry, Transaction, UndoOperation, UndoStep};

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
    /// suffix is locale-independent so results stay predictable.
    AutoRename,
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

/// Result of one paste transfer: the logical identity at the destination, the
/// entry name, and the transaction for the window's undo scope.
///
/// Copy intents carry an empty transaction and must not be pushed onto the
/// undo scope; move intents carry one moved step.
#[derive(Clone, Debug)]
pub struct TransferredEntry {
    entry_id: EntryId,
    name: EntryName,
    transaction: Transaction,
}

impl TransferredEntry {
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
/// never replace an occupant, and degrade a cross-volume move to copy plus
/// delete without pretending to be atomic; folder copies and cross-volume
/// folder moves are refused until the progress/cancellation ticket lands.
pub struct FileOperationsEngine<'a> {
    paths: &'a PathEngine,
    media: Option<&'a dyn MediaProbe>,
    recycle_sink: Option<&'a dyn RecycleBinSink>,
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
    /// a cross-volume move degrades to copy plus delete without pretending
    /// to be atomic (ADR-0004). Copy products record an empty transaction
    /// and must not be pushed onto the undo scope.
    pub fn transfer(
        &self,
        source: &DirTarget,
        dest_parent: &DirTarget,
        intent: PasteIntent,
    ) -> Result<TransferredEntry, OperationsError> {
        self.transfer_with(
            source,
            dest_parent,
            intent,
            CollisionPolicy::Refuse,
            None,
            &|| false,
        )
    }

    /// [`Self::transfer`] with a collision policy, progress reporting, and
    /// cooperative cancellation.
    ///
    /// [`CollisionPolicy::AutoRename`] resolves an occupied destination by
    /// picking the smallest free `{stem} ({n}){ext}` suffix; copying an entry
    /// onto its own path stays a collision under both policies. Cancellation
    /// is checked before each produced entry and once after the last one; a
    /// cancelled folder copy removes the entries it created (best effort) and
    /// fails with [`OperationsError::Cancelled`]. A single `fs::copy` call
    /// cannot be interrupted mid-file, so one large file delays cancellation
    /// until it completes. Progress is reported after each entry; a single
    /// file reports one entry pair.
    pub fn transfer_with(
        &self,
        source: &DirTarget,
        dest_parent: &DirTarget,
        intent: PasteIntent,
        collision: CollisionPolicy,
        observer: Option<&dyn TransferObserver>,
        is_cancelled: &dyn Fn() -> bool,
    ) -> Result<TransferredEntry, OperationsError> {
        const OPERATION: &str = "transfer";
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
        if to_absolute == from_absolute {
            if intent == PasteIntent::Copy {
                return Err(conflict(OPERATION, &to_absolute));
            }
            let entry_id = self
                .paths
                .make_entry_id(source.root_id(), source.relative())?;
            return Ok(TransferredEntry {
                entry_id,
                name: final_name,
                transaction: Transaction::complete(UndoOperation::Move, Vec::new()),
            });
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
            }
        }
        let new_relative = dest
            .relative
            .join(to_absolute.file_name().expect("candidate has a file name"));
        match intent {
            PasteIntent::Copy => {
                let transaction = if is_directory {
                    self.copy_tree(
                        &from_absolute,
                        &to_absolute,
                        observer,
                        is_cancelled,
                        OPERATION,
                    )?;
                    Transaction::complete(UndoOperation::Copy, Vec::new())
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
                    // ADR-0004: undo of copy products is deferred; the empty
                    // transaction is a tag only and never enters the stack.
                    Transaction::complete(UndoOperation::Copy, Vec::new())
                };
                let entry_id = self.paths.make_entry_id(&dest.root_id, &new_relative)?;
                Ok(TransferredEntry {
                    entry_id,
                    name: final_name,
                    transaction,
                })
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
                let transaction = Transaction::complete(
                    UndoOperation::Move,
                    vec![UndoStep::moved(
                        entry_id.clone(),
                        from_absolute,
                        to_absolute,
                    )],
                );
                Ok(TransferredEntry {
                    entry_id,
                    name: final_name,
                    transaction,
                })
            }
        }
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
