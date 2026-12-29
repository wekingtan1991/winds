//! Directory enumeration side-effect port and its dedicated error enum.

use thiserror::Error;

use winds_core::contract::{PageRequest, PageResponse};
use winds_core::diagnostics::{MessageKey, UserFacingError};
use winds_core::listing::ListingError;
use winds_core::paths::{AddressLocation, PathsError};

use crate::cancellation::CancelToken;

/// Side-effect port for directory navigation: address-bar resolution and
/// paginated enumeration.
///
/// Host implementations are responsible for running the synchronous
/// `winds-core` enumerator on a background executor. Once `cancel` is
/// signalled, the call must return [`DirectoryError::Cancelled`] without
/// producing a page.
#[allow(async_fn_in_trait)]
pub trait DirectoryPort {
    /// Resolves address-bar text into a navigable location.
    ///
    /// Resolution is pure path logic in the host adapter; `input` is the raw
    /// text typed into the address bar and no path string leaves this port.
    fn resolve_address(&self, input: &str) -> Result<AddressLocation, DirectoryError>;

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
    /// Address-bar input could not be resolved to an absolute directory path.
    #[error(transparent)]
    Paths(#[from] PathsError),
    /// The request was cancelled before a page was produced.
    #[error("directory enumeration cancelled")]
    Cancelled,
}

impl UserFacingError for DirectoryError {
    fn message_key(&self) -> MessageKey {
        match self {
            Self::Listing(error) => error.message_key(),
            Self::Paths(error) => error.message_key(),
            Self::Cancelled => MessageKey::LISTING_CANCELLED,
        }
    }
}

#[cfg(test)]
mod tests {
    use winds_core::diagnostics::{DiagnosticContext, MessageKey, UserFacingError};
    use winds_core::listing::ListingError;
    use winds_core::paths::PathsError;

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

        let address = DirectoryError::from(PathsError::InvalidAddress {
            context: DiagnosticContext::new("test"),
        });
        assert_eq!(
            address.user_summary().key(),
            MessageKey::PATHS_INVALID_ADDRESS
        );
    }
}
