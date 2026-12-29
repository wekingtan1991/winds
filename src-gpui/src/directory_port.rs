//! Host-side directory port adapter over the paged `winds-core` enumeration engine.
//!
//! The port schedules each bounded `list_page` call on GPUI's background
//! executor so directory IO never blocks the foreground render loop.

use std::sync::Arc;

use gpui_kit::BackgroundExecutor;
use winds_app::cancellation::CancelToken;
use winds_app::ports::directory::{DirectoryError, DirectoryPort};
use winds_core::contract::{DirectoryEnumerator, PageRequest, PageResponse};
use winds_core::listing::ListingEngine;

/// Directory port backed by a shared [`ListingEngine`].
pub struct EngineDirectoryPort {
    engine: Arc<ListingEngine>,
    executor: BackgroundExecutor,
}

impl EngineDirectoryPort {
    /// Creates a port that runs enumeration work on `executor`.
    pub fn new(engine: Arc<ListingEngine>, executor: BackgroundExecutor) -> Self {
        Self { engine, executor }
    }
}

impl DirectoryPort for EngineDirectoryPort {
    async fn list_page(
        &self,
        request: PageRequest,
        cancel: CancelToken,
    ) -> Result<PageResponse, DirectoryError> {
        if cancel.is_cancelled() {
            return Err(DirectoryError::Cancelled);
        }
        let engine = Arc::clone(&self.engine);
        let task_cancel = cancel.clone();
        let task = self.executor.spawn(async move {
            if task_cancel.is_cancelled() {
                return Err(DirectoryError::Cancelled);
            }
            engine.list_page(&request).map_err(DirectoryError::Listing)
        });
        let result = task.await;
        if cancel.is_cancelled() {
            Err(DirectoryError::Cancelled)
        } else {
            result
        }
    }
}
