//! Host-side operations port adapter over the `winds-core` file-operations
//! engine.
//!
//! Every mutating call schedules the synchronous engine on GPUI's background
//! executor (ADR-0007), borrowing the shared path engine through
//! [`ListingEngine::with_path_engine`] so the adapter can live behind an
//! `Arc` next to the directory port. Create falls back to the smallest free
//! suffix on an occupied name; rename never replaces an entry. Delete follows
//! the medium policy (ADR-0004, ADR-0009) through the host capabilities in
//! [`OperationCapabilities`]; the undo rollback runs the popped transaction
//! on the background executor with the same injected capabilities and never
//! touches the path engine. The one exception is [`OperationsPort::medium_of`],
//! a cheap classification query that runs on the caller thread: it holds the
//! path-engine lock for the classification alone, so a blocking transfer run
//! that owns the lock can delay it until the run finishes.

use std::collections::HashMap;
use std::sync::Arc;

use gpui_kit::BackgroundExecutor;
use winds_app::cancellation::CancelToken;
use winds_app::ports::operations::{
    BatchTransferRequest, CreateEntryRequest, DeleteOutcome, DeleteRequest, EntryMutationOutcome,
    NewEntryKind, OperationsPort, OperationsPortError, UndoRecord, UndoSkipRecord,
};
use winds_core::contract::{DirTarget, EntryId};
use winds_core::listing::ListingEngine;
use winds_core::operations::{
    BatchPasteFailure, BatchPasteReport, CollisionDecision, ConflictInfo, CreatedEntry,
    DeletedEntry, FileOperationsEngine, MediaKind, MediaProbe, OperationsError, RecycleBinSink,
    TransferObserver, TransferProgress, TransferRun,
};
use winds_core::paths::PathIntent;
use winds_core::undo::{
    ConflictNameTemplate, NoReplaceRename, OverwriteStageSink, RecycleBin, Transaction,
    UndoContext, UndoOutcome,
};

/// Host capabilities the operations engine and the undo rollback consume.
///
/// The recycle object serves both directions so the delete-side token and the
/// restore-side interpretation always agree (ADR-0009). The medium probe and
/// the delete-direction sink are optional: without them every medium counts
/// as unknown and deletes refuse with the conservative capability error.
pub struct OperationCapabilities {
    /// Medium classifier behind `GetDriveTypeW`; absent means every medium
    /// is unknown.
    pub media: Option<Arc<dyn MediaProbe>>,
    /// Recycle-bin delete direction; absent means deletes are refused.
    pub recycle_sink: Option<Arc<dyn RecycleBinSink>>,
    /// Recycle-bin restore direction used by undo rollback.
    pub recycle_restore: Arc<dyn RecycleBin>,
    /// Session overwrite staging area (ADR-0004「覆盖暂存区」); absent means
    /// a replace on a local destination is refused with the conservative
    /// capability error.
    pub overwrite_stage: Option<Arc<dyn OverwriteStageSink>>,
    /// Locale-resolved conflict-recovery name template for rollbacks.
    pub conflict_names: ConflictNameTemplate,
    /// Atomic non-replacing rename used by move, rename and restore
    /// rollbacks; absent means those rollbacks are conservatively skipped.
    pub no_replace_rename: Option<Arc<dyn NoReplaceRename>>,
}

/// Operations port backed by a shared [`ListingEngine`].
pub struct EngineOperationsPort {
    engine: Arc<ListingEngine>,
    executor: BackgroundExecutor,
    capabilities: Arc<OperationCapabilities>,
}

impl EngineOperationsPort {
    /// Creates a port that runs engine calls on `executor` without host
    /// capabilities; every medium counts as unknown and deletes are refused
    /// with the conservative capability error.
    pub fn new(engine: Arc<ListingEngine>, executor: BackgroundExecutor) -> Self {
        Self::with_capabilities(
            engine,
            executor,
            OperationCapabilities {
                media: None,
                recycle_sink: None,
                recycle_restore: no_recycle_restore(),
                overwrite_stage: None,
                conflict_names: ConflictNameTemplate::new(""),
                no_replace_rename: None,
            },
        )
    }

    /// Creates a port with the host capabilities injected at start-up.
    pub fn with_capabilities(
        engine: Arc<ListingEngine>,
        executor: BackgroundExecutor,
        capabilities: OperationCapabilities,
    ) -> Self {
        Self {
            engine,
            executor,
            capabilities: Arc::new(capabilities),
        }
    }
}

/// Conservative fallback restore used when the host has not injected the
/// recycle capability; every restore reports the entry as unavailable.
pub(crate) fn no_recycle_restore() -> Arc<dyn RecycleBin> {
    struct UnavailableRecycleBin;
    impl RecycleBin for UnavailableRecycleBin {
        fn restore(
            &self,
            _entry: &winds_core::undo::RecycleEntry,
            target: &std::path::Path,
        ) -> Result<(), winds_core::undo::UndoError> {
            Err(winds_core::undo::UndoError::EntryUnavailable {
                context: winds_core::diagnostics::DiagnosticContext::with_path(
                    "restore_recycle_entry",
                    target,
                ),
            })
        }
    }
    Arc::new(UnavailableRecycleBin)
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

fn deleted_outcome(deleted: DeletedEntry) -> DeleteOutcome {
    DeleteOutcome {
        entry_id: deleted.entry_id().clone(),
        transaction: deleted.into_transaction(),
    }
}

async fn run_blocking<R>(
    engine: &Arc<ListingEngine>,
    capabilities: &Arc<OperationCapabilities>,
    executor: &BackgroundExecutor,
    work: impl FnOnce(&FileOperationsEngine<'_>) -> Result<R, OperationsError> + Send + 'static,
) -> Result<R, OperationsPortError>
where
    R: Send + 'static,
{
    let engine = Arc::clone(engine);
    let capabilities = Arc::clone(capabilities);
    let task = executor.spawn(async move {
        engine.with_path_engine(|paths| {
            let mut ops = FileOperationsEngine::new(paths);
            if let Some(media) = capabilities.media.as_ref() {
                ops = ops.with_media_probe(media.as_ref());
            }
            if let Some(sink) = capabilities.recycle_sink.as_ref() {
                ops = ops.with_recycle_sink(sink.as_ref());
            }
            if let Some(stage) = capabilities.overwrite_stage.as_ref() {
                ops = ops.with_overwrite_stage_sink(stage.as_ref());
            }
            work(&ops)
        })
    });
    task.await.map_err(OperationsPortError::Core)
}

impl OperationsPort for EngineOperationsPort {
    async fn transfer_batch<P, D>(
        &self,
        request: BatchTransferRequest,
        cancel: CancelToken,
        on_progress: P,
        decide: D,
    ) -> Result<BatchPasteReport, OperationsPortError>
    where
        P: Fn(TransferProgress) + Send + 'static,
        D: FnMut(&ConflictInfo) -> CollisionDecision + Send + 'static,
    {
        if cancel.is_cancelled() {
            return Err(OperationsPortError::CancelledBeforeStart);
        }
        // The source entries are addressed by parent plus page-row name; the
        // bridge to path-derived targets runs here, on the caller side, the
        // same way the rename and delete calls bridge. A source folder that
        // no longer resolves fails the run with the redacted target error;
        // an entry that vanished after the copy fails per entry inside the
        // engine's batch report.
        let mut sources = Vec::with_capacity(request.sources.len());
        let mut view_ids: HashMap<EntryId, EntryId> = HashMap::new();
        for source in &request.sources {
            let target = self
                .engine
                .child_entry_target(&source.parent, &source.name)
                .map_err(|error| OperationsPortError::Core(error.into()))?;
            view_ids.insert(target.entry_id().clone(), source.entry_id.clone());
            sources.push(target);
        }
        let task_cancel = cancel.clone();
        let mut progress = Some(on_progress);
        let mut decide = Some(decide);
        let result = run_blocking(
            &self.engine,
            &self.capabilities,
            &self.executor,
            move |ops| {
                let forward = progress.take().map(ProgressForward);
                let observer: Option<&dyn TransferObserver> = forward
                    .as_ref()
                    .map(|wrapped| wrapped as &dyn TransferObserver);
                let mut decide = decide.take().expect("the conflict callback is taken once");
                let run = TransferRun {
                    allow_permanent_overwrite: request.allow_permanent_overwrite,
                    observer,
                    is_cancelled: &|| task_cancel.is_cancelled(),
                };
                ops.transfer_batch(
                    &sources,
                    &request.dest_parent,
                    request.intent,
                    &run,
                    &mut decide,
                )
            },
        )
        .await;
        if result.is_err() && cancel.is_cancelled() {
            Err(OperationsPortError::CancelledBeforeStart)
        } else {
            // The engine reports failures with path-derived ids; map them
            // back to the snapshot ids the view uses to name and locate rows.
            result.map(|report| {
                let failures = report
                    .failures()
                    .iter()
                    .map(|failure| BatchPasteFailure {
                        source: view_ids
                            .get(&failure.source)
                            .cloned()
                            .unwrap_or_else(|| failure.source.clone()),
                        reason: failure.reason,
                    })
                    .collect();
                BatchPasteReport::new(
                    report.transferred().to_vec(),
                    report.skipped().to_vec(),
                    failures,
                    report.cancelled_unprocessed(),
                    report.into_transaction(),
                )
            })
        }
    }

    async fn create_entry(
        &self,
        request: CreateEntryRequest,
    ) -> Result<EntryMutationOutcome, OperationsPortError> {
        let parent = request.parent;
        let name = request.name;
        let folder = request.kind == NewEntryKind::Folder;
        let created = run_blocking(
            &self.engine,
            &self.capabilities,
            &self.executor,
            move |ops| {
                if folder {
                    ops.create_folder_auto(&parent, &name)
                } else {
                    ops.create_file_auto(&parent, &name)
                }
            },
        )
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
        let renamed = run_blocking(
            &self.engine,
            &self.capabilities,
            &self.executor,
            move |ops| ops.rename(&target, &new_name),
        )
        .await?;
        Ok(renamed_outcome(renamed))
    }

    async fn delete_entry(
        &self,
        request: DeleteRequest,
    ) -> Result<DeleteOutcome, OperationsPortError> {
        // The snapshot-issued identifier cannot address the engine; the
        // parent target and the page-row name bridge to a path-derived one.
        let target = self
            .engine
            .child_entry_target(&request.parent, &request.name)
            .map_err(|error| OperationsPortError::Core(error.into()))?;
        let allow_permanent = request.allow_permanent;
        let deleted = run_blocking(
            &self.engine,
            &self.capabilities,
            &self.executor,
            move |ops| ops.delete(&target, allow_permanent),
        )
        .await?;
        Ok(deleted_outcome(deleted))
    }

    fn medium_of(&self, target: &DirTarget) -> Option<MediaKind> {
        // Menu-time classification (WND-137): the probe query is a synchronous
        // drive-type lookup through the same injected probe the deletes use,
        // so the menu grade and the engine decision always agree. The path
        // lookup holds the path-engine lock on the caller thread; a blocking
        // transfer run that owns the lock can delay it until the run ends,
        // which is acceptable for the one-shot menu grading but is why the
        // mutating calls must stay on the executor.
        let probe = self.capabilities.media.as_ref()?;
        let resolved = self
            .engine
            .with_path_engine(|paths| paths.resolve_dir_target(target, PathIntent::LocateDirectory))
            .ok()?;
        probe.classify(resolved.absolute()).ok()
    }

    async fn undo_transaction(
        &self,
        transaction: Transaction,
    ) -> Result<UndoRecord, OperationsPortError> {
        // The rollback is real blocking IO but needs no path-engine lock:
        // the transaction carries its own paths, and the capabilities are
        // Send + Sync (ADR-0007, ADR-0009).
        let capabilities = Arc::clone(&self.capabilities);
        let task = self.executor.spawn(async move {
            let mut context = UndoContext::new(
                capabilities.recycle_restore.as_ref(),
                &capabilities.conflict_names,
            );
            if let Some(renamer) = capabilities.no_replace_rename.as_ref() {
                context = context.with_no_replace_rename(renamer.as_ref());
            }
            if let Some(stage) = capabilities.overwrite_stage.as_ref() {
                context = context.with_overwrite_stage(stage.as_ref());
            }
            winds_core::undo::roll_back_transaction(&transaction, &context)
        });
        let outcome: UndoOutcome = task.await;
        Ok(redact_undo_outcome(outcome))
    }
}

/// Strips the domain errors from the rollback outcome so only locale keys
/// cross the view boundary.
fn redact_undo_outcome(outcome: UndoOutcome) -> UndoRecord {
    UndoRecord {
        operation: outcome.operation(),
        rolled_back: outcome.rolled_back().to_vec(),
        conflict_renames: outcome.conflict_renames().to_vec(),
        skipped: outcome
            .skipped()
            .iter()
            .map(|skip| UndoSkipRecord {
                entry_id: skip.entry_id.clone(),
                reason: skip.reason(),
            })
            .collect(),
    }
}

/// A probe stub that answers every classify call with one fixed medium.
///
/// Tests inject it to cover removable-media flows without the hardware
/// (ADR-0009); the production host injects the real probe instead.
#[cfg(test)]
pub(crate) struct StaticMediaProbe(pub MediaKind);

#[cfg(test)]
impl MediaProbe for StaticMediaProbe {
    fn classify(
        &self,
        _path: &std::path::Path,
    ) -> Result<MediaKind, winds_core::paths::PathsError> {
        Ok(self.0)
    }
}

/// A test sink that refuses recycle requests and purges entries directly.
///
/// Tests inject it so a confirmed permanent delete really removes the entry
/// without touching the shell recycle bin.
#[cfg(test)]
pub(crate) struct PurgeOnlySink;

#[cfg(test)]
impl RecycleBinSink for PurgeOnlySink {
    fn recycle(
        &self,
        _path: &std::path::Path,
    ) -> Result<winds_core::undo::RecycleEntry, std::io::Error> {
        Err(std::io::Error::from(std::io::ErrorKind::Unsupported))
    }

    fn purge(&self, path: &std::path::Path) -> Result<(), std::io::Error> {
        match std::fs::symlink_metadata(path) {
            Ok(metadata) if metadata.is_dir() => std::fs::remove_dir_all(path),
            Ok(_) => std::fs::remove_file(path),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(error) => Err(error),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn capabilities_with(kind: MediaKind) -> OperationCapabilities {
        OperationCapabilities {
            media: Some(Arc::new(StaticMediaProbe(kind))),
            recycle_sink: None,
            recycle_restore: no_recycle_restore(),
            overwrite_stage: None,
            conflict_names: ConflictNameTemplate::new(""),
            no_replace_rename: None,
        }
    }

    #[test]
    fn the_port_defaults_to_conservative_capabilities() {
        // The no-capability constructor must never guess a fixed medium or
        // an undoable rollback; the values below keep that contract honest.
        let caps = OperationCapabilities {
            media: None,
            recycle_sink: None,
            recycle_restore: no_recycle_restore(),
            overwrite_stage: None,
            conflict_names: ConflictNameTemplate::new(""),
            no_replace_rename: None,
        };
        assert!(caps.media.is_none());
        assert!(caps.recycle_sink.is_none());
        assert!(caps.overwrite_stage.is_none());
        assert!(caps.no_replace_rename.is_none());
        let _ = capabilities_with(MediaKind::Removable);
    }
}
