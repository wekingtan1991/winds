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
//! explicit confirmation flag. Copy and cut/paste land with the following
//! operations tickets.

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
/// fixed medium.
pub trait MediaProbe {
    /// Classifies the medium that backs `path`.
    fn classify(&self, path: &Path) -> Result<MediaKind, PathsError>;
}

/// Interface slot for the host recycle-bin capability, delete direction
/// (ADR-0009). The restore direction lives in [`crate::undo::RecycleBin`].
///
/// Tokens returned by [`RecycleBinSink::recycle`] are opaque handles handed
/// back to [`crate::undo::RecycleBin::restore`] during undo rollback; the
/// pair of capabilities must agree on them.
pub trait RecycleBinSink {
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
            | Self::CapabilityUnavailable { context } => context,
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

fn conflict(operation: &'static str, path: &Path) -> OperationsError {
    OperationsError::Conflict {
        context: DiagnosticContext::with_path(operation, path),
    }
}

fn io_entry_exists(path: &Path) -> bool {
    fs::symlink_metadata(extended_io_path(path)).is_ok()
}
