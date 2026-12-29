//! Path parsing and validation errors owned by this module.

use thiserror::Error;

use crate::diagnostics::{DiagnosedError, DiagnosticContext, MessageKey, UserFacingError};

/// Errors produced while resolving or validating a path.
#[derive(Debug, Error)]
pub enum PathsError {
    /// The path escapes its root or contains a forbidden traversal segment.
    #[error("path escapes its root")]
    OutOfBounds {
        /// Internal diagnosis context.
        context: DiagnosticContext,
    },
    /// The drive letter is invalid.
    #[error("invalid drive letter")]
    InvalidDrive {
        /// Internal diagnosis context.
        context: DiagnosticContext,
    },
    /// The UNC path is malformed.
    #[error("invalid UNC path")]
    InvalidUnc {
        /// Internal diagnosis context.
        context: DiagnosticContext,
    },
    /// The path refers to a placeholder or reparse point that is not permitted.
    #[error("placeholder or reparse point is not permitted")]
    ReparsePoint {
        /// Internal diagnosis context.
        context: DiagnosticContext,
    },
}

impl UserFacingError for PathsError {
    fn message_key(&self) -> MessageKey {
        match self {
            Self::OutOfBounds { .. } => MessageKey::PATHS_OUT_OF_BOUNDS,
            Self::InvalidDrive { .. } => MessageKey::PATHS_INVALID_DRIVE,
            Self::InvalidUnc { .. } => MessageKey::PATHS_INVALID_UNC,
            Self::ReparsePoint { .. } => MessageKey::PATHS_REPARSE_POINT,
        }
    }
}

impl DiagnosedError for PathsError {
    fn diagnostic_context(&self) -> &DiagnosticContext {
        match self {
            Self::OutOfBounds { context }
            | Self::InvalidDrive { context }
            | Self::InvalidUnc { context }
            | Self::ReparsePoint { context } => context,
        }
    }
}
