//! Directory enumeration side-effect port and its dedicated error enum.

use thiserror::Error;

use winds_core::contract::{PageRequest, PageResponse};
use winds_core::diagnostics::{MessageKey, UserFacingError};
use winds_core::listing::ListingError;

use crate::cancellation::CancelToken;

/// Side-effect port for paginated directory enumeration.
///
/// Host implementations are responsible for running the synchronous
/// `winds-core` enumerator on a background executor. Once `cancel` is
/// signalled, the call must return [`DirectoryError::Cancelled`] without
/// producing a page.
#[allow(async_fn_in_trait)]
pub trait DirectoryPort {
    /// Returns one bounded page for `request`.
    ///
    /// Implementations check `cancel` before producing the page and return
    /// [`DirectoryError::Cancelled`] when the navigation has moved on.
    async fn list_page(
        &self,
        request: PageRequest,
        cancel: CancelToken,
    ) -> Result<PageResponse, DirectoryError>;
}

/// Errors produced by [`DirectoryPort`].
///
/// This enum is owned by the directory port and is never reused by another port.
#[derive(Debug, Error)]
pub enum DirectoryError {
    /// The underlying core enumeration failed.
    #[error(transparent)]
    Listing(#[from] ListingError),
    /// The request was cancelled before a page was produced.
    #[error("directory enumeration cancelled")]
    Cancelled,
}

impl UserFacingError for DirectoryError {
    fn message_key(&self) -> MessageKey {
        match self {
            Self::Listing(error) => error.message_key(),
            Self::Cancelled => MessageKey::LISTING_CANCELLED,
        }
    }
}

#[cfg(test)]
mod tests {
    use winds_core::diagnostics::{DiagnosticContext, MessageKey, UserFacingError};
    use winds_core::listing::ListingError;

    use super::DirectoryError;

    #[test]
    fn directory_error_maps_to_dedicated_redacted_summaries() {
        assert_eq!(
            DirectoryError::Cancelled.user_summary().key(),
            MessageKey::LISTING_CANCELLED
        );

        let listing = DirectoryError::from(ListingError::PageTooLarge {
            context: DiagnosticContext::new("test"),
        });
        assert_eq!(
            listing.user_summary().key(),
            MessageKey::LISTING_PAGE_TOO_LARGE
        );
    }
}
