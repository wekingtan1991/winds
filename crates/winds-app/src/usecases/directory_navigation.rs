//! Directory navigation and paged enumeration use case.

use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use winds_core::contract::{DirTarget, PageRequest, PageResponse};
use winds_core::watch::WatchSink;

use crate::cancellation::CancelToken;
use crate::ports::directory::{DirectoryError, DirectoryPort, PageObservation};

/// Outcome of one page request issued through [`DirectoryNavigation`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PageLoad {
    /// A page produced for the active navigation.
    Page(PageResponse),
    /// The request was cancelled or superseded by a navigation switch.
    ///
    /// A cancelled request never produces a page.
    Cancelled,
}

struct ActiveNavigation {
    target: DirTarget,
    cancel: CancelToken,
}

/// Orchestrates directory navigation with asynchronous page enumeration.
///
/// Switching directories cancels the previous navigation's cancellation token.
/// Requests that target a stale directory, or that finish after a switch, are
/// reported as [`PageLoad::Cancelled`] and never produce a page.
pub struct DirectoryNavigation<P: DirectoryPort> {
    port: P,
    active: Mutex<Option<ActiveNavigation>>,
}

impl<P: DirectoryPort> DirectoryNavigation<P> {
    /// Creates the use case over the injected enumeration port.
    pub fn new(port: P) -> Self {
        Self {
            port,
            active: Mutex::new(None),
        }
    }

    /// Switches to `target`, cancelling enumeration started for the previous
    /// directory and releasing the previous directory's watch declaration.
    pub fn navigate(&self, target: DirTarget) {
        let (previous, changed) = {
            let mut active = self.lock_active();
            let previous = active.take();
            if let Some(previous) = &previous {
                previous.cancel.cancel();
            }
            let changed = previous
                .as_ref()
                .is_some_and(|previous| previous.target != target);
            *active = Some(ActiveNavigation {
                target,
                cancel: CancelToken::new(),
            });
            (previous, changed)
        };
        if let Some(previous) = previous
            && changed
        {
            self.port.unwatch_directory(&previous.target);
        }
    }

    /// Declares a watch on the active navigation target; merged deliveries reach `sink`.
    ///
    /// Navigating away releases the declaration through
    /// [`DirectoryPort::unwatch_directory`]. Returns `Ok(())` without calling
    /// the port when no navigation is active.
    pub fn watch(&self, sink: Arc<dyn WatchSink>) -> Result<(), DirectoryError> {
        let target = {
            let active = self.lock_active();
            match active.as_ref() {
                Some(active) => active.target.clone(),
                None => return Ok(()),
            }
        };
        self.port.watch_directory(&target, sink)
    }

    /// Returns the active navigation target, if any.
    pub fn current_target(&self) -> Option<DirTarget> {
        self.lock_active()
            .as_ref()
            .map(|active| active.target.clone())
    }

    /// Resolves address-bar text through the port without switching navigation.
    ///
    /// The caller switches navigation with [`Self::navigate`] only after a
    /// successful resolution, so rejected input leaves the active directory
    /// untouched.
    pub fn resolve_address(
        &self,
        input: &str,
    ) -> Result<winds_core::paths::AddressLocation, DirectoryError> {
        self.port.resolve_address(input)
    }

    /// Resolves a child directory by logical parent target and entry name
    /// through the port, without switching navigation.
    pub fn resolve_child_directory(
        &self,
        parent: &DirTarget,
        name: &str,
    ) -> Result<winds_core::paths::AddressLocation, DirectoryError> {
        self.port.resolve_child_directory(parent, name)
    }

    /// Returns the observation of the last completed page, if the port keeps one.
    pub fn last_page_observation(&self) -> Option<PageObservation> {
        self.port.last_page_observation()
    }

    /// Requests one page for the active navigation.
    ///
    /// When `request` targets a directory other than the active navigation,
    /// the call returns [`PageLoad::Cancelled`] without invoking the port.
    /// When the navigation switches while the port call is in flight, the
    /// late result is discarded and reported as [`PageLoad::Cancelled`].
    pub async fn load_page(&self, request: PageRequest) -> Result<PageLoad, DirectoryError> {
        let cancel = {
            let active = self.lock_active();
            match active.as_ref() {
                Some(active) if active.target == request.target => active.cancel.clone(),
                _ => return Ok(PageLoad::Cancelled),
            }
        };

        match self.port.list_page(request, cancel.clone()).await {
            Ok(_page) if cancel.is_cancelled() => Ok(PageLoad::Cancelled),
            Ok(page) => Ok(PageLoad::Page(page)),
            Err(DirectoryError::Cancelled) => Ok(PageLoad::Cancelled),
            Err(_error) if cancel.is_cancelled() => Ok(PageLoad::Cancelled),
            Err(error) => Err(error),
        }
    }

    fn lock_active(&self) -> MutexGuard<'_, Option<ActiveNavigation>> {
        self.active.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

#[cfg(test)]
mod tests {
    use std::future::Future;
    use std::pin::Pin;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    use std::sync::{Arc, Mutex};
    use std::task::{Context, Poll, Waker};

    use futures_lite::future::block_on;
    use winds_core::contract::{
        DirTarget, EntryIdIssuer, EntryIdStability, FileIdentity, PageCursor, PageRequest,
        PageResponse, RootId, SnapshotId,
    };
    use winds_core::diagnostics::{DiagnosticContext, MessageKey, UserFacingError};
    use winds_core::listing::ListingError;

    use super::{DirectoryNavigation, PageLoad};
    use crate::cancellation::CancelToken;
    use crate::ports::directory::{DirectoryError, DirectoryPort};

    #[derive(Default)]
    struct FakeState {
        calls: Mutex<Vec<PageRequest>>,
        tokens: Mutex<Vec<CancelToken>>,
        address_inputs: Mutex<Vec<String>>,
        watches: Mutex<Vec<DirTarget>>,
        unwatches: Mutex<Vec<DirTarget>>,
        pages_produced: AtomicUsize,
        pending_once: AtomicBool,
        ignore_cancel: AtomicBool,
        fail_next: AtomicBool,
    }

    struct FakeDirectoryPort {
        state: Arc<FakeState>,
    }

    impl DirectoryPort for FakeDirectoryPort {
        fn resolve_address(
            &self,
            input: &str,
        ) -> Result<winds_core::paths::AddressLocation, DirectoryError> {
            self.state
                .address_inputs
                .lock()
                .expect("address inputs lock")
                .push(input.to_owned());
            Err(DirectoryError::Paths(
                winds_core::paths::PathsError::InvalidAddress {
                    context: DiagnosticContext::new("test"),
                },
            ))
        }

        fn resolve_child_directory(
            &self,
            _parent: &DirTarget,
            _name: &str,
        ) -> Result<winds_core::paths::AddressLocation, DirectoryError> {
            Err(DirectoryError::Paths(
                winds_core::paths::PathsError::InvalidAddress {
                    context: DiagnosticContext::new("test"),
                },
            ))
        }

        async fn list_page(
            &self,
            request: PageRequest,
            cancel: CancelToken,
        ) -> Result<PageResponse, DirectoryError> {
            self.state.calls.lock().expect("calls lock").push(request);
            self.state
                .tokens
                .lock()
                .expect("tokens lock")
                .push(cancel.clone());

            if self.state.pending_once.swap(false, Ordering::SeqCst) {
                let mut polled = false;
                std::future::poll_fn(|cx| {
                    if polled {
                        Poll::Ready(())
                    } else {
                        polled = true;
                        cx.waker().wake_by_ref();
                        Poll::Pending
                    }
                })
                .await;
            }

            if cancel.is_cancelled() && !self.state.ignore_cancel.load(Ordering::SeqCst) {
                return Err(DirectoryError::Cancelled);
            }

            if self.state.fail_next.swap(false, Ordering::SeqCst) {
                return Err(DirectoryError::Listing(ListingError::PageTooLarge {
                    context: DiagnosticContext::new("test"),
                }));
            }

            self.state.pages_produced.fetch_add(1, Ordering::SeqCst);
            Ok(page(1))
        }

        fn watch_directory(
            &self,
            target: &DirTarget,
            _sink: Arc<dyn winds_core::watch::WatchSink>,
        ) -> Result<(), DirectoryError> {
            self.state
                .watches
                .lock()
                .expect("watches lock")
                .push(target.clone());
            Ok(())
        }

        fn unwatch_directory(&self, target: &DirTarget) {
            self.state
                .unwatches
                .lock()
                .expect("unwatches lock")
                .push(target.clone());
        }
    }

    struct UnwatchablePort;

    impl DirectoryPort for UnwatchablePort {
        fn resolve_address(
            &self,
            _input: &str,
        ) -> Result<winds_core::paths::AddressLocation, DirectoryError> {
            Err(DirectoryError::Paths(
                winds_core::paths::PathsError::InvalidAddress {
                    context: DiagnosticContext::new("test"),
                },
            ))
        }

        fn resolve_child_directory(
            &self,
            _parent: &DirTarget,
            _name: &str,
        ) -> Result<winds_core::paths::AddressLocation, DirectoryError> {
            Err(DirectoryError::Paths(
                winds_core::paths::PathsError::InvalidAddress {
                    context: DiagnosticContext::new("test"),
                },
            ))
        }

        async fn list_page(
            &self,
            _request: PageRequest,
            _cancel: CancelToken,
        ) -> Result<PageResponse, DirectoryError> {
            Err(DirectoryError::Cancelled)
        }
    }

    fn noop_sink() -> Arc<dyn winds_core::watch::WatchSink> {
        Arc::new(|_delivery: winds_core::watch::WatchDelivery| {})
    }

    fn directory_target(file_id: u128) -> DirTarget {
        let id = EntryIdIssuer::new().issue_from_file_identity(
            &RootId("test".to_owned()),
            FileIdentity {
                volume_serial: 1,
                file_id,
            },
        );
        DirTarget::new(id)
    }

    fn page(snapshot: u64) -> PageResponse {
        PageResponse::new(
            Vec::new(),
            PageCursor::new(SnapshotId(snapshot), 0, 0, 0, true),
            EntryIdStability::Stable,
        )
        .expect("empty page is valid")
    }

    fn page_request(target: DirTarget) -> PageRequest {
        PageRequest {
            target,
            start: 0,
            page_size: 10,
            snapshot: None,
            sort: None,
            filter: Default::default(),
        }
    }

    fn poll_once<F: Future>(future: &mut Pin<Box<F>>) -> Poll<F::Output> {
        let mut context = Context::from_waker(Waker::noop());
        future.as_mut().poll(&mut context)
    }

    #[test]
    fn directory_port_async_signature_runs_under_futures_lite_block_on() {
        let state = Arc::new(FakeState::default());
        let navigation = DirectoryNavigation::new(FakeDirectoryPort {
            state: state.clone(),
        });
        let target = directory_target(1);
        navigation.navigate(target.clone());

        let request = page_request(target);
        let outcome = block_on(navigation.load_page(request.clone()))
            .expect("active navigation page request succeeds");
        let PageLoad::Page(page) = outcome else {
            panic!("active navigation must produce a page");
        };

        assert_eq!(page.cursor().snapshot, SnapshotId(1));
        assert_eq!(state.pages_produced.load(Ordering::SeqCst), 1);
        assert_eq!(
            state.calls.lock().expect("calls lock").as_slice(),
            [request]
        );
    }

    #[test]
    fn stale_target_request_is_cancelled_without_calling_port() {
        let state = Arc::new(FakeState::default());
        let navigation = DirectoryNavigation::new(FakeDirectoryPort {
            state: state.clone(),
        });
        let first = directory_target(1);
        let second = directory_target(2);
        navigation.navigate(first.clone());
        navigation.navigate(second.clone());

        let stale = block_on(navigation.load_page(page_request(first)))
            .expect("cancellation is not an error");
        assert_eq!(stale, PageLoad::Cancelled);
        assert!(state.calls.lock().expect("calls lock").is_empty());
        assert_eq!(state.pages_produced.load(Ordering::SeqCst), 0);

        let fresh = block_on(navigation.load_page(page_request(second)))
            .expect("active navigation page request succeeds");
        assert!(matches!(fresh, PageLoad::Page(_)));
        assert_eq!(state.pages_produced.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn navigation_switch_cancels_in_flight_token_and_produces_no_page() {
        let state = Arc::new(FakeState::default());
        state.pending_once.store(true, Ordering::SeqCst);
        let navigation = DirectoryNavigation::new(FakeDirectoryPort {
            state: state.clone(),
        });
        let first = directory_target(1);
        let second = directory_target(2);
        navigation.navigate(first.clone());

        let mut future = Box::pin(navigation.load_page(page_request(first)));
        assert!(poll_once(&mut future).is_pending());
        let token = state.tokens.lock().expect("tokens lock")[0].clone();
        assert!(!token.is_cancelled());

        navigation.navigate(second.clone());
        assert!(token.is_cancelled());

        let outcome = block_on(future).expect("cancellation is not an error");
        assert_eq!(outcome, PageLoad::Cancelled);
        assert_eq!(state.pages_produced.load(Ordering::SeqCst), 0);
        assert_eq!(navigation.current_target(), Some(second.clone()));
    }

    #[test]
    fn cancelled_navigation_discards_late_page_from_non_cooperative_port() {
        let state = Arc::new(FakeState::default());
        state.pending_once.store(true, Ordering::SeqCst);
        state.ignore_cancel.store(true, Ordering::SeqCst);
        let navigation = DirectoryNavigation::new(FakeDirectoryPort {
            state: state.clone(),
        });
        let first = directory_target(1);
        let second = directory_target(2);
        navigation.navigate(first.clone());

        let mut future = Box::pin(navigation.load_page(page_request(first)));
        assert!(poll_once(&mut future).is_pending());
        navigation.navigate(second);

        let outcome = block_on(future).expect("cancellation is not an error");
        assert_eq!(outcome, PageLoad::Cancelled);
        assert_eq!(state.pages_produced.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn active_navigation_preserves_port_errors() {
        let state = Arc::new(FakeState::default());
        state.fail_next.store(true, Ordering::SeqCst);
        let navigation = DirectoryNavigation::new(FakeDirectoryPort {
            state: state.clone(),
        });
        let target = directory_target(1);
        navigation.navigate(target.clone());

        let error = block_on(navigation.load_page(page_request(target)))
            .expect_err("active navigation surfaces port failures");
        assert_eq!(
            error.user_summary().key(),
            MessageKey::LISTING_PAGE_TOO_LARGE
        );
        assert_eq!(state.pages_produced.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn resolve_address_delegates_text_to_the_port_without_switching_navigation() {
        let state = Arc::new(FakeState::default());
        let navigation = DirectoryNavigation::new(FakeDirectoryPort {
            state: state.clone(),
        });
        let target = directory_target(1);
        navigation.navigate(target.clone());

        let error = navigation
            .resolve_address(r"relative\input")
            .expect_err("rejected address input surfaces the port error");
        assert_eq!(
            error.user_summary().key(),
            MessageKey::PATHS_INVALID_ADDRESS
        );
        assert_eq!(
            state.address_inputs.lock().expect("inputs lock").as_slice(),
            [r"relative\input".to_owned()]
        );
        assert_eq!(
            navigation.current_target(),
            Some(target),
            "failed resolution leaves the active directory untouched"
        );
    }

    #[test]
    fn host_background_handoff_types_are_send_and_static() {
        fn assert_send_static<T: Send + 'static>() {}

        assert_send_static::<PageRequest>();
        assert_send_static::<PageResponse>();
        assert_send_static::<CancelToken>();
        assert_send_static::<DirectoryError>();
    }

    #[test]
    fn watch_declares_the_active_target_and_navigating_away_releases_it() {
        let state = Arc::new(FakeState::default());
        let navigation = DirectoryNavigation::new(FakeDirectoryPort {
            state: state.clone(),
        });
        let first = directory_target(1);
        let second = directory_target(2);

        navigation
            .watch(noop_sink())
            .expect("watch without navigation is a no-op");
        assert!(state.watches.lock().expect("watches lock").is_empty());

        navigation.navigate(first.clone());
        assert!(state.unwatches.lock().expect("unwatches lock").is_empty());
        navigation
            .watch(noop_sink())
            .expect("watch declares on the active target");

        navigation.navigate(second.clone());
        assert_eq!(
            state.unwatches.lock().expect("unwatches lock").as_slice(),
            std::slice::from_ref(&first)
        );
        navigation
            .watch(noop_sink())
            .expect("watch declares again after navigation");
        assert_eq!(
            state.watches.lock().expect("watches lock").as_slice(),
            [first, second]
        );
    }

    #[test]
    fn navigating_to_the_same_target_keeps_the_watch_declaration() {
        let state = Arc::new(FakeState::default());
        let navigation = DirectoryNavigation::new(FakeDirectoryPort {
            state: state.clone(),
        });
        let target = directory_target(1);
        navigation.navigate(target.clone());
        navigation.watch(noop_sink()).expect("watch declares");

        navigation.navigate(target.clone());
        assert!(
            state.unwatches.lock().expect("unwatches lock").is_empty(),
            "re-navigating to the same directory keeps the watch declaration"
        );
        assert_eq!(
            state.watches.lock().expect("watches lock").as_slice(),
            std::slice::from_ref(&target)
        );
    }

    #[test]
    fn ports_without_watch_support_report_the_unavailable_summary() {
        let navigation = DirectoryNavigation::new(UnwatchablePort);
        navigation.navigate(directory_target(1));
        let error = navigation
            .watch(noop_sink())
            .expect_err("default watch declaration is unavailable");
        assert_eq!(error.user_summary().key(), MessageKey::WATCH_UNAVAILABLE);
    }
}
