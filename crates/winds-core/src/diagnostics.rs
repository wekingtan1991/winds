//! Diagnostic context and redacted user-facing summaries.
//!
//! Domain errors retain the involved path for local diagnosis. Only a locale
//! key crosses the view boundary, so no path can leak into user-visible text,
//! logs, or telemetry.

use std::fmt;
use std::path::PathBuf;

/// Locale key identifying a user-visible error or summary message.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct MessageKey(&'static str);

impl MessageKey {
    /// Every declared key, used by catalog completeness checks.
    pub const ALL: &'static [Self] = &[
        Self::LISTING_ENUMERATION_FAILED,
        Self::LISTING_PAGE_OUT_OF_RANGE,
        Self::LISTING_PAGE_TOO_LARGE,
        Self::LISTING_CANCELLED,
        Self::WATCH_UNAVAILABLE,
        Self::WATCH_FAILED,
        Self::OPERATIONS_CREATE_FAILED,
        Self::OPERATIONS_RENAME_FAILED,
        Self::OPERATIONS_COPY_FAILED,
        Self::OPERATIONS_MOVE_FAILED,
        Self::OPERATIONS_DELETE_FAILED,
        Self::OPERATIONS_PERMISSION_DENIED,
        Self::OPERATIONS_CONFLICT,
        Self::OPERATIONS_INVALID_TARGET,
        Self::OPERATIONS_IRREVERSIBLE,
        Self::OPERATIONS_CAPABILITY_UNAVAILABLE,
        Self::OPERATIONS_CANCELLED,
        Self::OPERATIONS_FOLDER_CROSS_VOLUME,
        Self::UNDO_FAILED,
        Self::UNDO_DEGRADED,
        Self::UNDO_ENTRY_UNAVAILABLE,
        Self::UNDO_DIRECTORY_NOT_EMPTY,
        Self::UNDO_TARGET_OCCUPIED,
        Self::PATHS_OUT_OF_BOUNDS,
        Self::PATHS_INVALID_DRIVE,
        Self::PATHS_INVALID_UNC,
        Self::PATHS_REPARSE_POINT,
        Self::PATHS_UNKNOWN_ROOT,
        Self::PATHS_INVALID_ENTRY_ID,
        Self::PATHS_INVALID_ADDRESS,
        Self::PATHS_INVALID_ENTRY_NAME,
        Self::BATCH_COMPLETED,
        Self::BATCH_PARTIAL,
        Self::BATCH_NONE,
        Self::SHELL_FAILED,
        Self::SHELL_CANCELLED,
        Self::DIALOG_FAILED,
        Self::DIALOG_CANCELLED,
        Self::UPDATE_FAILED,
        Self::SETTINGS_LOAD_FAILED,
        Self::SETTINGS_SAVE_FAILED,
    ];

    /// Locale key for a failed directory enumeration.
    pub const LISTING_ENUMERATION_FAILED: Self = Self("error.listing.enumeration_failed");
    /// Locale key for a page outside the enumerated range.
    pub const LISTING_PAGE_OUT_OF_RANGE: Self = Self("error.listing.page_out_of_range");
    /// Locale key for a page larger than the single-page limit.
    pub const LISTING_PAGE_TOO_LARGE: Self = Self("error.listing.page_too_large");
    /// Locale key for a directory enumeration cancelled by navigation.
    pub const LISTING_CANCELLED: Self = Self("error.listing.cancelled");
    /// Locale key for a directory watch when no platform backend was injected.
    pub const WATCH_UNAVAILABLE: Self = Self("error.watch.unavailable");
    /// Locale key for a directory watch that could not start or resolve its target.
    pub const WATCH_FAILED: Self = Self("error.watch.failed");

    /// Locale key for a failed entry creation.
    pub const OPERATIONS_CREATE_FAILED: Self = Self("error.operations.create_failed");
    /// Locale key for a failed rename.
    pub const OPERATIONS_RENAME_FAILED: Self = Self("error.operations.rename_failed");
    /// Locale key for a failed copy.
    pub const OPERATIONS_COPY_FAILED: Self = Self("error.operations.copy_failed");
    /// Locale key for a failed move.
    pub const OPERATIONS_MOVE_FAILED: Self = Self("error.operations.move_failed");
    /// Locale key for a failed delete.
    pub const OPERATIONS_DELETE_FAILED: Self = Self("error.operations.delete_failed");
    /// Locale key for insufficient permissions.
    pub const OPERATIONS_PERMISSION_DENIED: Self = Self("error.operations.permission_denied");
    /// Locale key for a conflicting destination.
    pub const OPERATIONS_CONFLICT: Self = Self("error.operations.conflict");
    /// Locale key for a logical target that cannot be resolved to a path.
    pub const OPERATIONS_INVALID_TARGET: Self = Self("error.operations.invalid_target");
    /// Locale key for a target whose medium forbids the undoable operation.
    pub const OPERATIONS_IRREVERSIBLE: Self = Self("error.operations.irreversible");
    /// Locale key for a platform capability the host has not injected.
    pub const OPERATIONS_CAPABILITY_UNAVAILABLE: Self =
        Self("error.operations.capability_unavailable");
    /// Locale key for an operation cancelled by the user or navigation.
    pub const OPERATIONS_CANCELLED: Self = Self("error.operations.cancelled");
    /// Locale key for a cross-volume folder move refused until a recursive
    /// rollback lands.
    pub const OPERATIONS_FOLDER_CROSS_VOLUME: Self = Self("error.operations.folder_cross_volume");

    /// Locale key for a failed undo rollback.
    pub const UNDO_FAILED: Self = Self("error.undo.failed");
    /// Locale key for an undo step that exceeded its budget.
    pub const UNDO_DEGRADED: Self = Self("error.undo.degraded");
    /// Locale key for an undo step whose entry is no longer available.
    pub const UNDO_ENTRY_UNAVAILABLE: Self = Self("error.undo.entry_unavailable");
    /// Locale key for a created directory kept because it is no longer empty.
    pub const UNDO_DIRECTORY_NOT_EMPTY: Self = Self("error.undo.directory_not_empty");
    /// Locale key for a restore target occupied by an entry the user placed there.
    pub const UNDO_TARGET_OCCUPIED: Self = Self("error.undo.target_occupied");

    /// Locale key for a path escaping its root.
    pub const PATHS_OUT_OF_BOUNDS: Self = Self("error.paths.out_of_bounds");
    /// Locale key for an invalid drive letter.
    pub const PATHS_INVALID_DRIVE: Self = Self("error.paths.invalid_drive");
    /// Locale key for a malformed UNC path.
    pub const PATHS_INVALID_UNC: Self = Self("error.paths.invalid_unc");
    /// Locale key for a disallowed placeholder or reparse point.
    pub const PATHS_REPARSE_POINT: Self = Self("error.paths.reparse_point");
    /// Locale key for an unregistered logical root identifier.
    pub const PATHS_UNKNOWN_ROOT: Self = Self("error.paths.unknown_root");
    /// Locale key for a malformed logical entry identifier.
    pub const PATHS_INVALID_ENTRY_ID: Self = Self("error.paths.invalid_entry_id");
    /// Locale key for address-bar input that is not an absolute path.
    pub const PATHS_INVALID_ADDRESS: Self = Self("error.paths.invalid_address");
    /// Locale key for an entry name that violates the Windows naming rules.
    pub const PATHS_INVALID_ENTRY_NAME: Self = Self("error.paths.invalid_entry_name");

    /// Locale key for a fully completed batch.
    pub const BATCH_COMPLETED: Self = Self("error.batch.completed");
    /// Locale key for a partially completed batch.
    pub const BATCH_PARTIAL: Self = Self("error.batch.partial");
    /// Locale key for a batch with no processed items.
    pub const BATCH_NONE: Self = Self("error.batch.none");

    /// Locale key for a failed shell port action.
    pub const SHELL_FAILED: Self = Self("error.shell.failed");
    /// Locale key for a cancelled shell port action.
    pub const SHELL_CANCELLED: Self = Self("error.shell.cancelled");
    /// Locale key for a failed dialog port action.
    pub const DIALOG_FAILED: Self = Self("error.dialog.failed");
    /// Locale key for a cancelled dialog port action.
    pub const DIALOG_CANCELLED: Self = Self("error.dialog.cancelled");
    /// Locale key for a failed update port action.
    pub const UPDATE_FAILED: Self = Self("error.update.failed");
    /// Locale key for a failed settings load.
    pub const SETTINGS_LOAD_FAILED: Self = Self("error.settings.load_failed");
    /// Locale key for a failed settings save.
    pub const SETTINGS_SAVE_FAILED: Self = Self("error.settings.save_failed");

    /// Returns the flat locale catalog key.
    pub const fn as_str(self) -> &'static str {
        self.0
    }
}

/// Internal diagnosis context attached to domain errors.
///
/// The path is retained for local diagnosis only and is never rendered by
/// [`UserFacingSummary`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DiagnosticContext {
    /// Name of the operation that failed, such as `"rename_entry"`.
    pub operation: &'static str,
    /// Path involved in the failure, retained for local diagnosis only.
    pub path: Option<PathBuf>,
}

impl DiagnosticContext {
    /// Creates a context without a path.
    pub fn new(operation: &'static str) -> Self {
        Self {
            operation,
            path: None,
        }
    }

    /// Creates a context retaining an internal path for local diagnosis.
    pub fn with_path(operation: &'static str, path: impl Into<PathBuf>) -> Self {
        Self {
            operation,
            path: Some(path.into()),
        }
    }
}

/// Redacted summary safe to pass to the view layer.
///
/// Only a locale key is carried; paths, raw errors, and command lines are
/// structurally excluded.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct UserFacingSummary {
    key: MessageKey,
}

impl UserFacingSummary {
    /// Creates a summary for the given locale key.
    pub const fn new(key: MessageKey) -> Self {
        Self { key }
    }

    /// Returns the locale key used to render the message.
    pub const fn key(&self) -> MessageKey {
        self.key
    }
}

/// Contract for errors that expose a redacted, translatable summary.
pub trait UserFacingError {
    /// Returns the locale key for the user-visible message.
    fn message_key(&self) -> MessageKey;

    /// Returns a redacted summary containing no path or raw error text.
    fn user_summary(&self) -> UserFacingSummary {
        UserFacingSummary::new(self.message_key())
    }
}

/// Contract for internal errors that also retain local diagnosis context.
pub trait DiagnosedError: UserFacingError + fmt::Debug + fmt::Display {
    /// Returns the internal diagnostic context.
    fn diagnostic_context(&self) -> &DiagnosticContext;
}
