//! Host-side directory port adapter over the paged `winds-core` enumeration engine.
//!
//! The port schedules each bounded `list_page` call on GPUI's background
//! executor so directory IO never blocks the foreground render loop. Address
//! text resolves in the `winds-core` path engine; `home` supplies the `~`
//! expansion target without the view layer ever building paths.

use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Instant;

use gpui_kit::BackgroundExecutor;
use winds_app::cancellation::CancelToken;
use winds_app::ports::directory::{DirectoryError, DirectoryPort, PageObservation};
use winds_core::contract::{DirTarget, DirectoryEnumerator, PageRequest, PageResponse};
use winds_core::listing::ListingEngine;
use winds_core::paths::AddressLocation;
use winds_core::watch::{DirectoryWatch, WatchError, WatchSink};

/// Directory port backed by a shared [`ListingEngine`].
pub struct EngineDirectoryPort {
    engine: Arc<ListingEngine>,
    home: PathBuf,
    executor: BackgroundExecutor,
    last_page: Arc<Mutex<Option<PageObservation>>>,
    watch: Option<Arc<DirectoryWatch>>,
}

impl EngineDirectoryPort {
    /// Creates a port that runs enumeration work on `executor` and expands
    /// `~` to `home`.
    ///
    /// Without a watch coordinator the port reports watching as unavailable.
    pub fn new(engine: Arc<ListingEngine>, home: PathBuf, executor: BackgroundExecutor) -> Self {
        Self {
            engine,
            home,
            executor,
            last_page: Arc::new(Mutex::new(None)),
            watch: None,
        }
    }

    /// Creates a port that also routes watch declarations to `watch`.
    pub fn with_watch(
        engine: Arc<ListingEngine>,
        home: PathBuf,
        executor: BackgroundExecutor,
        watch: Arc<DirectoryWatch>,
    ) -> Self {
        Self {
            engine,
            home,
            executor,
            last_page: Arc::new(Mutex::new(None)),
            watch: Some(watch),
        }
    }
}

impl DirectoryPort for EngineDirectoryPort {
    fn resolve_address(&self, input: &str) -> Result<AddressLocation, DirectoryError> {
        self.engine
            .resolve_address(input, &self.home)
            .map_err(DirectoryError::Paths)
    }

    fn resolve_child_directory(
        &self,
        parent: &DirTarget,
        name: &str,
    ) -> Result<AddressLocation, DirectoryError> {
        self.engine
            .child_location(parent, name)
            .map_err(DirectoryError::Paths)
    }

    async fn list_page(
        &self,
        request: PageRequest,
        cancel: CancelToken,
    ) -> Result<PageResponse, DirectoryError> {
        if cancel.is_cancelled() {
            return Err(DirectoryError::Cancelled);
        }
        let engine = Arc::clone(&self.engine);
        let last_page = Arc::clone(&self.last_page);
        let task_cancel = cancel.clone();
        let task = self.executor.spawn(async move {
            if task_cancel.is_cancelled() {
                return Err(DirectoryError::Cancelled);
            }
            let started = Instant::now();
            let result = engine.list_page(&request).map_err(DirectoryError::Listing);
            if let Ok(page) = &result {
                let observation = PageObservation {
                    duration_ms: u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX),
                    total: page.cursor().total,
                };
                *last_page
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(observation);
            }
            result
        });
        let result = task.await;
        if cancel.is_cancelled() {
            Err(DirectoryError::Cancelled)
        } else {
            result
        }
    }

    fn last_page_observation(&self) -> Option<PageObservation> {
        *self
            .last_page
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    fn watch_directory(
        &self,
        target: &DirTarget,
        sink: Arc<dyn WatchSink>,
    ) -> Result<(), DirectoryError> {
        let Some(watch) = &self.watch else {
            return Err(DirectoryError::Watch(WatchError::Unavailable));
        };
        watch.declare(target, sink).map_err(DirectoryError::Watch)
    }

    fn unwatch_directory(&self, target: &DirTarget) {
        if let Some(watch) = &self.watch {
            watch.release(target);
        }
    }
}
