//! File-operations side-effect port and its dedicated error enum.
//!
//! The port carries the transfer use case (paste) and the entry-mutation use
//! case (inline create and rename): the host adapter runs the synchronous
//! `winds-core` engine on a background executor (ADR-0007) and forwards
//! progress snapshots while honouring the cancel token. The `undo_degraded`
//! field of [`TransferOutcome`] is the ADR-0004 terminal hook: it stays
//! `false` until the single-step budget judgment lands and marks a transfer
//! whose undo was refused as not undoable.

use thiserror::Error;

use winds_core::contract::{DirTarget, EntryId, EntryName};
use winds_core::diagnostics::{MessageKey, UserFacingError};
use winds_core::operations::{CollisionPolicy, OperationsError, PasteIntent, TransferProgress};
use winds_core::undo::Transaction;

use crate::cancellation::CancelToken;

/// One paste-transfer request for [`OperationsPort::transfer`].
#[derive(Clone, Debug)]
pub struct TransferRequest {
    /// Logical target of the entry to transfer.
    pub source: DirTarget,
    /// Logical target of the destination folder.
    pub dest_parent: DirTarget,
    /// Whether the paste copies or moves the entry.
    pub intent: PasteIntent,
    /// How an occupied destination name is resolved.
    pub collision: CollisionPolicy,
}

/// Result of one completed transfer.
#[derive(Clone, Debug)]
pub struct TransferOutcome {
    /// Logical identifier of the entry at its destination.
    pub entry_id: EntryId,
    /// Entry name kept at the destination (possibly auto-renamed).
    pub name: EntryName,
    /// ADR-0004 hook: `true` marks a transfer whose undo was refused by the
    /// single-step budget, so the interface must present it as not undoable.
    /// Stays `false` until the budget judgment lands (WND-33 interface slot).
    pub undo_degraded: bool,
}

/// Which entry kind a create makes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NewEntryKind {
    /// Create an empty folder.
    Folder,
    /// Create an empty file.
    File,
}

/// One create-entry request for [`OperationsPort::create_entry`].
#[derive(Clone, Debug)]
pub struct CreateEntryRequest {
    /// Logical target of the folder that receives the new entry.
    pub parent: DirTarget,
    /// Requested name; an occupied name resolves to a free suffix.
    pub name: String,
    /// Whether the new entry is a folder or a file.
    pub kind: NewEntryKind,
}

/// Result of one completed create or rename.
#[derive(Clone, Debug)]
pub struct EntryMutationOutcome {
    /// Logical identifier of the entry after the mutation.
    pub entry_id: EntryId,
    /// Entry name after the mutation (the fallback suffix on create).
    pub name: EntryName,
    /// Undo transaction for the use case's scope; empty for a no-op rename.
    pub transaction: Transaction,
}

/// Side-effect port for file operations: paste transfers and entry mutations.
///
/// Implementations run the synchronous engine off the caller thread and check
/// `cancel` at the engine's cancellation points; a cancelled transfer leaves
/// no partial output behind (the engine removes what it created).
#[allow(async_fn_in_trait)]
pub trait OperationsPort {
    /// Transfers one entry for a paste, reporting progress snapshots.
    ///
    /// `on_progress` is invoked from the engine's entry boundaries; the host
    /// adapter decides how those callbacks reach the interface thread.
    async fn transfer<P>(
        &self,
        request: TransferRequest,
        cancel: CancelToken,
        on_progress: P,
    ) -> Result<TransferOutcome, OperationsPortError>
    where
        P: Fn(TransferProgress) + Send + 'static;

    /// Creates one empty entry under `parent`.
    ///
    /// An occupied name resolves to the smallest free `{stem} ({n}){ext}`
    /// suffix (the paste `CollisionPolicy::AutoRename`), so the default name
    /// of a new entry never blocks creation; invalid names are rejected.
    async fn create_entry(
        &self,
        request: CreateEntryRequest,
    ) -> Result<EntryMutationOutcome, OperationsPortError>;

    /// Renames one entry in place under its current parent.
    ///
    /// The entry is addressed by its parent target and its current name, so
    /// the adapter can bridge to a path-derived entry target; snapshot-issued
    /// entry identifiers are not resolved by the path engine. Renaming to the
    /// identical name succeeds as a no-op; an occupied target name is
    /// rejected so an entry is never replaced.
    async fn rename_entry(
        &self,
        parent: DirTarget,
        old_name: String,
        new_name: String,
    ) -> Result<EntryMutationOutcome, OperationsPortError>;
}

/// Errors produced by [`OperationsPort`].
///
/// This enum is owned by the operations port and is never reused by another
/// port.
#[derive(Debug, Error)]
pub enum OperationsPortError {
    /// The underlying core transfer failed or was cancelled through the
    /// engine (the core error carries the redacted locale key).
    #[error(transparent)]
    Core(#[from] OperationsError),
    /// The cancel token was signalled before the transfer started.
    #[error("transfer cancelled before it started")]
    CancelledBeforeStart,
}

impl UserFacingError for OperationsPortError {
    fn message_key(&self) -> MessageKey {
        match self {
            Self::Core(error) => error.message_key(),
            Self::CancelledBeforeStart => MessageKey::OPERATIONS_CANCELLED,
        }
    }
}

#[cfg(test)]
mod tests {
    use winds_core::diagnostics::{DiagnosticContext, MessageKey, UserFacingError};
    use winds_core::operations::OperationsError;

    use super::OperationsPortError;

    #[test]
    fn operations_port_error_maps_to_redacted_summaries() {
        let cancelled = OperationsPortError::CancelledBeforeStart;
        assert_eq!(cancelled.message_key(), MessageKey::OPERATIONS_CANCELLED);

        let core = OperationsPortError::Core(OperationsError::Cancelled {
            context: DiagnosticContext::with_path("test", std::path::Path::new("隐藏")),
        });
        assert_eq!(core.message_key(), MessageKey::OPERATIONS_CANCELLED);
    }
}
