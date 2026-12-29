//! Application update side-effect port and its dedicated error enum.

use thiserror::Error;

use winds_core::diagnostics::{MessageKey, UserFacingError};

/// Side-effect port for application updates.
pub trait UpdatePort {}

/// Errors produced by [`UpdatePort`].
///
/// This enum is owned by the update port and is never reused by another port.
#[derive(Debug, Error)]
pub enum UpdateError {
    /// Checking for an update failed.
    #[error("update check failed")]
    CheckFailed,
    /// Installing an update failed.
    #[error("update installation failed")]
    InstallFailed,
}

impl UserFacingError for UpdateError {
    fn message_key(&self) -> MessageKey {
        match self {
            Self::CheckFailed | Self::InstallFailed => MessageKey::UPDATE_FAILED,
        }
    }
}
