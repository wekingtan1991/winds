//! File operation errors owned by this module.

use std::io;

use thiserror::Error;

use crate::diagnostics::{DiagnosedError, DiagnosticContext, MessageKey, UserFacingError};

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
            | Self::Conflict { context } => context,
        }
    }
}
