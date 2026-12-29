//! Undo transaction errors owned by this module.

use std::io;

use thiserror::Error;

use crate::diagnostics::{DiagnosedError, DiagnosticContext, MessageKey, UserFacingError};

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
}

impl UserFacingError for UndoError {
    fn message_key(&self) -> MessageKey {
        match self {
            Self::RollbackFailed { .. } | Self::EntryUnavailable { .. } => MessageKey::UNDO_FAILED,
            Self::OverBudget { .. } => MessageKey::UNDO_DEGRADED,
        }
    }
}

impl DiagnosedError for UndoError {
    fn diagnostic_context(&self) -> &DiagnosticContext {
        match self {
            Self::RollbackFailed { context, .. }
            | Self::OverBudget { context }
            | Self::EntryUnavailable { context } => context,
        }
    }
}
