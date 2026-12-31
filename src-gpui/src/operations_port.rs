//! Host-side operations port adapter over the `winds-core` file-operations
//! engine.
//!
//! Every call schedules the synchronous engine on GPUI's background executor
//! (ADR-0007), borrowing the shared path engine through
//! [`ListingEngine::with_path_engine`] so the adapter can live behind an
//! `Arc` next to the directory port. Create falls back to the smallest free
//! suffix on an occupied name; rename and paste never replace an entry.

use std::sync::Arc;

use gpui_kit::BackgroundExecutor;
use winds_app::cancellation::CancelToken;
use winds_app::ports::operations::{
    CreateEntryRequest, EntryMutationOutcome, NewEntryKind, OperationsPort, OperationsPortError,
    TransferOutcome, TransferRequest,
};
use winds_core::contract::DirTarget;
use winds_core::listing::ListingEngine;
use winds_core::operations::{
    CreatedEntry, FileOperationsEngine, OperationsError, TransferObserver, TransferProgress,
    TransferredEntry,
};

/// Operations port backed by a shared [`ListingEngine`].
pub struct EngineOperationsPort {
    engine: Arc<ListingEngine>,
    executor: BackgroundExecutor,
}

impl EngineOperationsPort {
    /// Creates a port that runs engine calls on `executor`.
    pub fn new(engine: Arc<ListingEngine>, executor: BackgroundExecutor) -> Self {
        Self { engine, executor }
    }
}

/// Forwards engine progress snapshots to the port's callback.
struct ProgressForward<F>(F)
where
    F: Fn(TransferProgress);

impl<F> TransferObserver for ProgressForward<F>
where
    F: Fn(TransferProgress),
{
    fn on_progress(&self, progress: TransferProgress) {
        (self.0)(progress);
    }
}

fn created_outcome(created: CreatedEntry) -> EntryMutationOutcome {
    EntryMutationOutcome {
        entry_id: created.entry_id().clone(),
        name: created.name().clone(),
        transaction: created.into_transaction(),
    }
}

fn renamed_outcome(renamed: winds_core::operations::RenamedEntry) -> EntryMutationOutcome {
    EntryMutationOutcome {
        entry_id: renamed.entry_id().clone(),
        name: renamed.name().clone(),
        transaction: renamed.into_transaction(),
    }
}

fn transferred_outcome(entry: TransferredEntry) -> TransferOutcome {
    TransferOutcome {
        entry_id: entry.entry_id().clone(),
        name: entry.name().clone(),
        // The ADR-0004 single-step budget lands with its own ticket (WND-33);
        // create and paste products stay outside the budget until then.
        undo_degraded: false,
    }
}

async fn run_blocking<R>(
    engine: &Arc<ListingEngine>,
    executor: &BackgroundExecutor,
    work: impl FnOnce(&FileOperationsEngine<'_>) -> Result<R, OperationsError> + Send + 'static,
) -> Result<R, OperationsPortError>
where
    R: Send + 'static,
{
    let engine = Arc::clone(engine);
    let task = executor.spawn(async move {
        engine.with_path_engine(|paths| work(&FileOperationsEngine::new(paths)))
    });
    task.await.map_err(OperationsPortError::Core)
}

impl OperationsPort for EngineOperationsPort {
    async fn transfer<P>(
        &self,
        request: TransferRequest,
        cancel: CancelToken,
        on_progress: P,
    ) -> Result<TransferOutcome, OperationsPortError>
    where
        P: Fn(TransferProgress) + Send + 'static,
    {
        if cancel.is_cancelled() {
            return Err(OperationsPortError::CancelledBeforeStart);
        }
        let task_cancel = cancel.clone();
        let mut progress = Some(on_progress);
        let result = run_blocking(&self.engine, &self.executor, move |ops| {
            let forward = progress.take().map(ProgressForward);
            let observer: Option<&dyn TransferObserver> = forward
                .as_ref()
                .map(|wrapped| wrapped as &dyn TransferObserver);
            ops.transfer_with(
                &request.source,
                &request.dest_parent,
                request.intent,
                request.collision,
                observer,
                &|| task_cancel.is_cancelled(),
            )
        })
        .await;
        let outcome = result.map(transferred_outcome);
        if outcome.is_err() && cancel.is_cancelled() {
            Err(OperationsPortError::CancelledBeforeStart)
        } else {
            outcome
        }
    }

    async fn create_entry(
        &self,
        request: CreateEntryRequest,
    ) -> Result<EntryMutationOutcome, OperationsPortError> {
        let parent = request.parent;
        let name = request.name;
        let folder = request.kind == NewEntryKind::Folder;
        let created = run_blocking(&self.engine, &self.executor, move |ops| {
            if folder {
                ops.create_folder_auto(&parent, &name)
            } else {
                ops.create_file_auto(&parent, &name)
            }
        })
        .await?;
        Ok(created_outcome(created))
    }

    async fn rename_entry(
        &self,
        parent: DirTarget,
        old_name: String,
        new_name: String,
    ) -> Result<EntryMutationOutcome, OperationsPortError> {
        // Snapshot-issued entry ids are not resolvable by the path engine;
        // the entry is addressed through its parent and current name, the
        // only pieces the view layer holds.
        let target = self
            .engine
            .child_entry_target(&parent, &old_name)
            .map_err(|error| OperationsPortError::Core(error.into()))?;
        let renamed = run_blocking(&self.engine, &self.executor, move |ops| {
            ops.rename(&target, &new_name)
        })
        .await?;
        Ok(renamed_outcome(renamed))
    }
}
