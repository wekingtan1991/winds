//! Directory enumeration side-effect port and its dedicated error enum.

use std::sync::Arc;

use thiserror::Error;

use winds_core::contract::{DirTarget, PageRequest, PageResponse};
use winds_core::diagnostics::{MessageKey, UserFacingError};
use winds_core::listing::ListingError;
use winds_core::paths::{AddressLocation, PathsError};
use winds_core::watch::{WatchError, WatchSink};

use crate::cancellation::CancelToken;

/// Observation of one completed page enumeration.
///
/// Diagnostics only: performance tools read it through the probe state and no
/// verdict is computed from it inside the crate.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PageObservation {
    /// Wall-clock duration of the enumeration that produced the page.
    pub duration_ms: u64,
    /// Total rows the produced page reported for its directory.
    pub total: u64,
}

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

    /// Resolves a child directory from its logical parent target and entry name.
    ///
    /// Callers pass only the parent target and the entry name shown in a page;
    /// all path construction stays inside `winds-core`.
    fn resolve_child_directory(
        &self,
        parent: &DirTarget,
        name: &str,
    ) -> Result<AddressLocation, DirectoryError>;

    /// Returns one bounded page for `request`.
    ///
    /// Implementations check `cancel` before producing the page and return
    /// [`DirectoryError::Cancelled`] when the navigation has moved on.
    async fn list_page(
        &self,
        request: PageRequest,
        cancel: CancelToken,
    ) -> Result<PageResponse, DirectoryError>;

    /// Returns the observation of the last completed page, if the adapter
    /// keeps one. The default keeps none.
    fn last_page_observation(&self) -> Option<PageObservation> {
        None
    }

    /// Declares `target` as the watched directory; merged deliveries reach `sink`.
    ///
    /// The default reports [`WatchError::Unavailable`] so ports without a
    /// watch backend degrade conservatively instead of pretending to watch.
    fn watch_directory(
        &self,
        target: &DirTarget,
        sink: Arc<dyn WatchSink>,
    ) -> Result<(), DirectoryError> {
        let _ = (target, sink);
        Err(DirectoryError::Watch(WatchError::Unavailable))
    }

    /// Releases the watch declaration of `target`, if the port holds one.
    ///
    /// The default does nothing for ports without a watch backend.
    fn unwatch_directory(&self, target: &DirTarget) {
        let _ = target;
    }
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
    /// The directory watch declaration was rejected or is unavailable.
    #[error(transparent)]
    Watch(#[from] WatchError),
}

impl UserFacingError for DirectoryError {
    fn message_key(&self) -> MessageKey {
        match self {
            Self::Listing(error) => error.message_key(),
            Self::Paths(error) => error.message_key(),
            Self::Cancelled => MessageKey::LISTING_CANCELLED,
            Self::Watch(error) => error.message_key(),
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

        let watch = DirectoryError::from(winds_core::watch::WatchError::Unavailable);
        assert_eq!(watch.user_summary().key(), MessageKey::WATCH_UNAVAILABLE);
    }
}
