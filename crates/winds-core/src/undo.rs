//! Undo transaction engine: transactions, per-window undo scopes, and rollback.
//!
//! `Transaction` is the smallest rollback unit and belongs to one operation; an
//! `UndoScope` holds the transactions of one window for the session only
//! (ADR-0004). Rolling back restores the state from before the transaction,
//! applies the conflict-recovery name when the original position is occupied,
//! and summarizes skipped entries instead of aborting.

mod budget;
mod naming;
mod scope;
mod transaction;

use std::io;

use thiserror::Error;

use crate::diagnostics::{DiagnosedError, DiagnosticContext, MessageKey, UserFacingError};

pub use budget::{StaticStepBudget, UNDO_STEP_BYTE_LIMIT, UNDO_STEP_ENTRY_LIMIT};
pub use naming::ConflictNameTemplate;
pub use scope::{
    ConflictRename, NoReplaceRename, OverwriteStageSink, OverwriteStaging, RecordOutcome,
    RecycleBin, UNDO_SCOPE_DEPTH, UndoContext, UndoOutcome, UndoScope, UndoSkipped, UndoStepBudget,
    roll_back_transaction,
};
pub use transaction::{
    RecycleEntry, StagedOverwrite, Transaction, TransactionCompletion, UndoOperation, UndoStep,
};

/// Errors produced while creating or rolling back an undo transaction.
#[derive(Debug, Error)]
pub enum UndoError {
    /// Rolling back a transaction failed.
    #[error("undo rollback failed")]
    RollbackFailed {
        /// Internal diagnosis context.
        context: DiagnosticContext,
        /// Underlying IO error.
        #[source]
        source: io::Error,
    },
    /// The undo step exceeded its memory or entry budget.
    #[error("undo step exceeds the allowed budget")]
    OverBudget {
        /// Internal diagnosis context.
        context: DiagnosticContext,
    },
    /// An entry required for undo is no longer available.
    #[error("undo entry is no longer available")]
    EntryUnavailable {
        /// Internal diagnosis context.
        context: DiagnosticContext,
    },
    /// The restore target or its conflict-recovery name is occupied.
    #[error("undo rollback target conflicts with an existing entry")]
    Conflict {
        /// Internal diagnosis context.
        context: DiagnosticContext,
    },
    /// A created directory is no longer empty and was kept intact.
    #[error("undo rollback target directory is not empty")]
    DirectoryNotEmpty {
        /// Internal diagnosis context.
        context: DiagnosticContext,
        /// Underlying IO error.
        #[source]
        source: io::Error,
    },
    /// A required rollback capability was not injected by the host.
    #[error("undo rollback capability is unavailable")]
    CapabilityUnavailable {
        /// Internal diagnosis context.
        context: DiagnosticContext,
    },
}

impl UserFacingError for UndoError {
    fn message_key(&self) -> MessageKey {
        match self {
            Self::DirectoryNotEmpty { .. } => MessageKey::UNDO_DIRECTORY_NOT_EMPTY,
            Self::Conflict { .. } => MessageKey::UNDO_TARGET_OCCUPIED,
            Self::EntryUnavailable { .. } => MessageKey::UNDO_ENTRY_UNAVAILABLE,
            Self::RollbackFailed { .. } | Self::CapabilityUnavailable { .. } => {
                MessageKey::UNDO_FAILED
            }
            Self::OverBudget { .. } => MessageKey::UNDO_DEGRADED,
        }
    }
}

impl DiagnosedError for UndoError {
    fn diagnostic_context(&self) -> &DiagnosticContext {
        match self {
            Self::RollbackFailed { context, .. }
            | Self::DirectoryNotEmpty { context, .. }
            | Self::OverBudget { context }
            | Self::EntryUnavailable { context }
            | Self::Conflict { context }
            | Self::CapabilityUnavailable { context } => context,
        }
    }
}
