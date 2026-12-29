//! Settings persistence port and its dedicated error enum.

use thiserror::Error;

use winds_core::diagnostics::{MessageKey, UserFacingError};

/// Persistence port for application settings.
pub trait SettingsStore {}

/// Errors produced by [`SettingsStore`].
///
/// This enum is owned by the settings port and is never reused by another port.
#[derive(Debug, Error)]
pub enum SettingsError {
    /// Loading settings failed.
    #[error("settings load failed")]
    LoadFailed,
    /// Saving settings failed.
    #[error("settings save failed")]
    SaveFailed,
}

impl UserFacingError for SettingsError {
    fn message_key(&self) -> MessageKey {
        match self {
            Self::LoadFailed => MessageKey::SETTINGS_LOAD_FAILED,
            Self::SaveFailed => MessageKey::SETTINGS_SAVE_FAILED,
        }
    }
}
