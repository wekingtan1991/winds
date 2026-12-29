//! Paginated directory enumeration errors, real enumeration, and sort-key snapshots.

mod engine;
mod identity;
mod sort;

use std::io;

use thiserror::Error;

use crate::diagnostics::{DiagnosedError, DiagnosticContext, MessageKey, UserFacingError};

pub use engine::{DEFAULT_SORT, ListingEngine, RefreshReport};

/// Errors produced by paginated enumeration.
#[derive(Debug, Error)]
pub enum ListingError {
    /// Reading the directory failed.
    #[error("directory enumeration failed")]
    EnumerationFailed {
        /// Internal diagnosis context.
        context: DiagnosticContext,
        /// Underlying IO error.
        #[source]
        source: io::Error,
    },
    /// The requested page is outside the enumerated range.
    #[error("requested page is out of range")]
    PageOutOfRange {
        /// Internal diagnosis context.
        context: DiagnosticContext,
    },
    /// The requested page size exceeds the single-page limit.
    #[error("page size exceeds the allowed maximum")]
    PageTooLarge {
        /// Internal diagnosis context.
        context: DiagnosticContext,
    },
}

impl UserFacingError for ListingError {
    fn message_key(&self) -> MessageKey {
        match self {
            Self::EnumerationFailed { .. } => MessageKey::LISTING_ENUMERATION_FAILED,
            Self::PageOutOfRange { .. } => MessageKey::LISTING_PAGE_OUT_OF_RANGE,
            Self::PageTooLarge { .. } => MessageKey::LISTING_PAGE_TOO_LARGE,
        }
    }
}

impl DiagnosedError for ListingError {
    fn diagnostic_context(&self) -> &DiagnosticContext {
        match self {
            Self::EnumerationFailed { context, .. }
            | Self::PageOutOfRange { context }
            | Self::PageTooLarge { context } => context,
        }
    }
}
