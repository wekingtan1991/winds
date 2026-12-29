//! Shell side-effect port and its dedicated error enum.

use thiserror::Error;

use winds_core::diagnostics::{MessageKey, UserFacingError};

/// Side-effect port for shell interactions.
pub trait ShellPort {}

/// Errors produced by [`ShellPort`].
///
/// This enum is owned by the shell port and is never reused by another port.
#[derive(Debug, Error)]
pub enum ShellError {
    /// The shell action could not be launched or completed.
    #[error("shell action failed")]
    LaunchFailed,
    /// The shell action was cancelled.
    #[error("shell action cancelled")]
    Cancelled,
}

impl UserFacingError for ShellError {
    fn message_key(&self) -> MessageKey {
        match self {
            Self::LaunchFailed => MessageKey::SHELL_FAILED,
            Self::Cancelled => MessageKey::SHELL_CANCELLED,
        }
    }
}
