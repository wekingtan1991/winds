//! Native dialog side-effect port and its dedicated error enum.

use thiserror::Error;

use winds_core::diagnostics::{MessageKey, UserFacingError};

/// Side-effect port for native dialogs.
pub trait DialogPort {}

/// Errors produced by [`DialogPort`].
///
/// This enum is owned by the dialog port and is never reused by another port.
#[derive(Debug, Error)]
pub enum DialogError {
    /// The dialog could not be displayed.
    #[error("dialog presentation failed")]
    ShowFailed,
    /// The dialog was dismissed without a selection.
    #[error("dialog cancelled")]
    Cancelled,
}

impl UserFacingError for DialogError {
    fn message_key(&self) -> MessageKey {
        match self {
            Self::ShowFailed => MessageKey::DIALOG_FAILED,
            Self::Cancelled => MessageKey::DIALOG_CANCELLED,
        }
    }
}
