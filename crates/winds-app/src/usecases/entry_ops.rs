//! Entry-mutation and batch-paste use case: inline create, rename, delete,
//! paste and undo.
//!
//! The use case forwards create, rename, delete and batch-paste calls to the
//! operations port and pushes each undoable returned transaction into its own
//! [`UndoScope`], so every user-visible mutation stays undoable through the
//! undo entry point. A batch delete or paste run is one user operation: its
//! per-entry transactions merge into a single multi-step transaction that
//! enters the scope once (ADR-0004). Permanent deletes and paste products
//! without a staged overwrite carry no transaction and never enter the
//! stack. The scope installs the single-step budget, so a run that exceeds
//! the ADR-0004 limits reports `degraded` instead of undoable. Undo pops the
//! newest transaction and schedules its blocking rollback through the port
//! on a background executor (ADR-0007); name validation, conflict resolution
//! and the rollback itself live in `winds-core`; this layer only
//! orchestrates.

use std::sync::Mutex;

use winds_core::contract::{DirTarget, EntryId, EntryName};
use winds_core::diagnostics::MessageKey;
use winds_core::operations::{MediaKind, TransferProgress};
use winds_core::undo::{RecordOutcome, StaticStepBudget, Transaction, UndoOperation, UndoScope};

use crate::cancellation::CancelToken;
use crate::ports::operations::{
    BatchTransferRequest, CreateEntryRequest, DeleteOutcome, DeleteRecord, DeleteRequest,
    EntryMutationOutcome, NewEntryKind, OperationsPort, OperationsPortError, UndoRecord,
};

/// The conflict decision the paste caller answers with, re-exported so the
/// use-case callers do not import from `winds-core` directly.
pub use winds_core::operations::{CollisionDecision, ConflictInfo};

/// One completed user-visible entry mutation.
#[derive(Clone, Debug)]
pub struct EntryMutation {
    /// Logical identifier of the entry after the mutation.
    pub entry_id: EntryId,
    /// Entry name after the mutation (the fallback suffix on create).
    pub name: EntryName,
    /// Whether the single-step undo budget refused the transaction
    /// (ADR-0004「单步上限」): the mutation succeeded but is not undoable,
    /// so the interface must present it as degraded.
    pub degraded: bool,
}

/// Result the use case reports for one batch paste run.
#[derive(Clone, Debug)]
pub struct PasteRecord {
    /// Logical identifiers and names of the placed entries, in source order.
    pub transferred: Vec<(EntryId, EntryName)>,
    /// Logical identifiers and destination names of the entries the collision
    /// policy skipped, in source order; the untouched sources stay locatable.
    pub skipped: Vec<(EntryId, EntryName)>,
    /// Failed sources with their redacted reasons.
    pub failures: Vec<(EntryId, MessageKey)>,
    /// Entries that did not run after a cancel answer; neither failures nor
    /// skips (ADR-0004).
    pub cancelled_unprocessed: usize,
    /// Whether the merged transaction entered the undo scope.
    pub undoable: bool,
    /// Whether the single-step budget refused the merged transaction
    /// (ADR-0004「单步上限」): the paste succeeded but is not undoable.
    pub undo_degraded: bool,
}

/// Orchestrates create and rename against the operations port and keeps the
/// undo scope for the mutations it performed.
pub struct EntryOperations<P: OperationsPort> {
    port: P,
    scope: Mutex<UndoScope>,
}

impl<P: OperationsPort> EntryOperations<P> {
    /// Wraps `port` with an undo scope guarded by the ADR-0004 single-step
    /// budget.
    pub fn new(port: P) -> Self {
        Self::with_overwrite_staging(port, None)
    }

    /// Wraps `port` with an undo scope that additionally releases the staged
    /// overwrite backups of evicted and undone transactions through the
    /// host's staging area (ADR-0004「覆盖暂存区」).
    pub fn with_overwrite_staging(
        port: P,
        staging: Option<Box<dyn winds_core::undo::OverwriteStaging>>,
    ) -> Self {
        let mut scope = UndoScope::new();
        scope.set_step_budget(Box::new(StaticStepBudget));
        if let Some(staging) = staging {
            scope.set_overwrite_staging(staging);
        }
        Self {
            port,
            scope: Mutex::new(scope),
        }
    }

    /// Creates an empty folder under `parent` and records its undo step.
    pub async fn create_folder(
        &self,
        parent: &DirTarget,
        name: &str,
    ) -> Result<EntryMutation, OperationsPortError> {
        let outcome = self
            .port
            .create_entry(CreateEntryRequest {
                parent: parent.clone(),
                name: name.to_owned(),
                kind: NewEntryKind::Folder,
            })
            .await?;
        self.record(outcome)
    }

    /// Creates an empty file under `parent` and records its undo step.
    pub async fn create_file(
        &self,
        parent: &DirTarget,
        name: &str,
    ) -> Result<EntryMutation, OperationsPortError> {
        let outcome = self
            .port
            .create_entry(CreateEntryRequest {
                parent: parent.clone(),
                name: name.to_owned(),
                kind: NewEntryKind::File,
            })
            .await?;
        self.record(outcome)
    }

    /// Renames one entry in place under its parent and records its undo step.
    pub async fn rename_entry(
        &self,
        parent: &DirTarget,
        old_name: &str,
        new_name: &str,
    ) -> Result<EntryMutation, OperationsPortError> {
        let outcome = self
            .port
            .rename_entry(parent.clone(), old_name.to_owned(), new_name.to_owned())
            .await?;
        self.record(outcome)
    }

    /// Depth of the undo scope, for callers that expose undo availability.
    pub fn undo_depth(&self) -> usize {
        self.scope
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .depth()
    }

    /// Classifies the medium that backs `target` through the port's host
    /// probe (WND-137). `None` means the host has no probe, which the menu
    /// grades like any medium without recycle-bin semantics.
    pub fn medium_of(&self, target: &DirTarget) -> Option<MediaKind> {
        self.port.medium_of(target)
    }

    /// Deletes one entry under `parent` and records its undo transaction.
    ///
    /// A recycle-bin delete returns `undoable == true`; a permanent delete
    /// carries an empty transaction that the scope ignores, so it reports
    /// `undoable == false` and never enters the stack (ADR-0004). A
    /// transaction the single-step budget refuses reports `degraded == true`.
    pub async fn delete_entry(
        &self,
        parent: &DirTarget,
        name: &str,
        allow_permanent: bool,
    ) -> Result<DeleteRecord, OperationsPortError> {
        let outcome = self
            .port
            .delete_entry(DeleteRequest {
                parent: parent.clone(),
                name: name.to_owned(),
                allow_permanent,
            })
            .await?;
        let DeleteOutcome {
            entry_id,
            transaction,
        } = outcome;
        let (undoable, degraded) = match self
            .scope
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .push(transaction)
        {
            RecordOutcome::Recorded => (true, false),
            RecordOutcome::Degraded => (false, true),
            RecordOutcome::Empty => (false, false),
        };
        Ok(DeleteRecord {
            entry_id,
            undoable,
            degraded,
        })
    }

    /// Deletes several entries under `parent` as one user operation (ADR-0004).
    ///
    /// Each entry still goes through the port one by one, but the per-entry
    /// transactions merge into a single multi-step transaction that enters the
    /// undo scope once, so one undo rolls the whole run back and a partially
    /// completed batch stays a single undo step. Entries whose port call fails
    /// contribute nothing; the successful part still rolls back as one unit.
    /// The returned pairs keep the input order, each carrying the entry name
    /// so callers can map outcomes back to their targets.
    pub async fn delete_entries(
        &self,
        parent: &DirTarget,
        names: Vec<String>,
        allow_permanent: bool,
    ) -> Vec<(String, Result<DeleteRecord, OperationsPortError>)> {
        let mut results = Vec::with_capacity(names.len());
        let mut steps = Vec::new();
        let mut failed = false;
        for name in names {
            match self
                .port
                .delete_entry(DeleteRequest {
                    parent: parent.clone(),
                    name: name.clone(),
                    allow_permanent,
                })
                .await
            {
                Ok(outcome) => {
                    let DeleteOutcome {
                        entry_id,
                        transaction,
                    } = outcome;
                    let undoable = !transaction.is_empty();
                    steps.extend(transaction.steps().iter().cloned());
                    results.push((
                        name,
                        Ok(DeleteRecord {
                            entry_id,
                            undoable,
                            degraded: false,
                        }),
                    ));
                }
                Err(error) => {
                    failed = true;
                    results.push((name, Err(error)));
                }
            }
        }
        if !steps.is_empty() {
            let transaction = if failed {
                Transaction::partial(UndoOperation::Delete, steps)
            } else {
                Transaction::complete(UndoOperation::Delete, steps)
            };
            let outcome = self
                .scope
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .push(transaction);
            if !matches!(outcome, RecordOutcome::Recorded) {
                let degraded = matches!(outcome, RecordOutcome::Degraded);
                for (_, result) in &mut results {
                    if let Ok(record) = result {
                        record.undoable = false;
                        record.degraded = degraded;
                    }
                }
            }
        }
        results
    }

    /// Pastes several entries into `dest_parent` as one user operation
    /// (ADR-0004: one operation, one undo step).
    ///
    /// The port runs the batch on a background executor and asks `decide` on
    /// every destination-name conflict; the merged transaction of the whole
    /// run enters the undo scope once, and a run the single-step budget
    /// refuses reports `undo_degraded == true` instead of undoable. Copy
    /// products without a staged overwrite stay outside the scope (ADR-0004).
    pub async fn paste_batch<F, D>(
        &self,
        request: BatchTransferRequest,
        cancel: CancelToken,
        on_progress: F,
        decide: D,
    ) -> Result<PasteRecord, OperationsPortError>
    where
        F: Fn(TransferProgress) + Send + 'static,
        D: FnMut(&ConflictInfo) -> CollisionDecision + Send + 'static,
    {
        let report = self
            .port
            .transfer_batch(request, cancel, on_progress, decide)
            .await?;
        let transferred = report
            .transferred()
            .iter()
            .map(|entry| (entry.entry_id().clone(), entry.name().clone()))
            .collect();
        let failures = report
            .failures()
            .iter()
            .map(|failure| (failure.source.clone(), failure.reason))
            .collect();
        let cancelled_unprocessed = report.cancelled_unprocessed();
        let skipped = report
            .skipped()
            .iter()
            .map(|skip| (skip.entry_id().clone(), skip.name().clone()))
            .collect();
        let transaction = report.into_transaction();
        let (undoable, undo_degraded) = match self
            .scope
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .push(transaction)
        {
            RecordOutcome::Recorded => (true, false),
            RecordOutcome::Degraded => (false, true),
            RecordOutcome::Empty => (false, false),
        };
        Ok(PasteRecord {
            transferred,
            skipped,
            failures,
            cancelled_unprocessed,
            undoable,
            undo_degraded,
        })
    }

    /// Rolls the newest transaction back through the port.
    ///
    /// Returns `None` when the stack is empty, so the caller distinguishes
    /// "nothing to undo" from a failed rollback. If the port cannot schedule
    /// the rollback, the transaction is pushed back onto the stack in its
    /// original (newest) position and the error is reported. The staged
    /// overwrite backups are released only after the port reported the
    /// rollback finished: releasing earlier would destroy the backups the
    /// rollback still needs (ADR-0004「覆盖暂存区」).
    pub async fn undo_entry(&self) -> Option<Result<UndoRecord, OperationsPortError>> {
        let transaction = self
            .scope
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .pop_undo()?;
        match self.port.undo_transaction(transaction.clone()).await {
            Ok(record) => {
                self.scope
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .release_staging(&transaction);
                Some(Ok(record))
            }
            Err(error) => {
                self.scope
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .push(transaction);
                Some(Err(error))
            }
        }
    }

    /// Pushes the outcome's transaction into the scope and strips the
    /// transaction from what the caller sees.
    ///
    /// A transaction the single-step budget refuses is not dropped silently:
    /// the mutation still happened on disk, so the result carries
    /// `degraded == true` and the interface must present it as not undoable
    /// (ADR-0004「单步上限」).
    fn record(&self, outcome: EntryMutationOutcome) -> Result<EntryMutation, OperationsPortError> {
        let EntryMutationOutcome {
            entry_id,
            name,
            transaction,
        } = outcome;
        let degraded = matches!(
            self.scope
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .push(transaction),
            RecordOutcome::Degraded
        );
        Ok(EntryMutation {
            entry_id,
            name,
            degraded,
        })
    }
}

#[cfg(test)]
mod tests {
    use std::cell::{Cell, RefCell};
    use std::path::PathBuf;
    use std::rc::Rc;

    use futures_lite::future::block_on;
    use winds_core::contract::{DirTarget, EntryIdIssuer, EntryName, FileIdentity};
    use winds_core::operations::PasteIntent;
    use winds_core::paths::RootId;
    use winds_core::undo::UNDO_STEP_BYTE_LIMIT;
    use winds_core::undo::{
        RecycleEntry, Transaction, TransactionCompletion, UndoOperation, UndoStep,
    };

    use super::EntryOperations;
    use crate::cancellation::CancelToken;
    use crate::ports::operations::{
        BatchTransferRequest, BatchTransferSource, CreateEntryRequest, DeleteOutcome,
        DeleteRequest, EntryMutationOutcome, OperationsPort, OperationsPortError, UndoRecord,
    };
    use winds_core::operations::{
        BatchPasteReport, CollisionDecision, ConflictInfo, TransferProgress, TransferredEntry,
    };

    /// Records the calls it receives and answers with canned outcomes. The
    /// recorded names live in a shared cell so tests can read them after the
    /// port moved into the use case.
    struct StubPort {
        names: Rc<RefCell<Vec<String>>>,
        next_entry: Cell<u128>,
        /// Operations of the transactions the undo entry handed over.
        undo_calls: Rc<RefCell<Vec<UndoOperation>>>,
        /// Step counts and completions of the transactions the undo entry
        /// handed over, so tests can assert on the merged batch transaction.
        undo_details: Rc<RefCell<Vec<(usize, TransactionCompletion)>>>,
        /// When set, the undo rollback fails and the transaction must be
        /// restored onto the scope. Shared with the test through an `Rc` so
        /// the flag can flip after the port moved into the use case.
        undo_fails: Rc<Cell<bool>>,
        /// Port deletes from this 0-based call index on fail; defaults to
        /// never failing so existing stub behavior stays unchanged.
        fail_deletes_from: Cell<usize>,
        delete_calls: Cell<usize>,
        /// The source path canned paste transactions record, so a test can
        /// exceed the single-step budget with a long path.
        paste_from: RefCell<PathBuf>,
    }

    fn stub() -> (StubPort, Rc<RefCell<Vec<String>>>) {
        let names = Rc::new(RefCell::new(Vec::new()));
        let port = StubPort {
            names: Rc::clone(&names),
            next_entry: Cell::new(1),
            undo_calls: Rc::new(RefCell::new(Vec::new())),
            undo_details: Rc::new(RefCell::new(Vec::new())),
            undo_fails: Rc::new(Cell::new(false)),
            fail_deletes_from: Cell::new(usize::MAX),
            delete_calls: Cell::new(0),
            paste_from: RefCell::new(PathBuf::from("C:/data/源.txt")),
        };
        (port, names)
    }

    impl StubPort {
        fn outcome(&self, name: &str) -> EntryMutationOutcome {
            let entry_id = EntryIdIssuer::new().issue_from_file_identity(
                &RootId("test".to_owned()),
                FileIdentity {
                    volume_serial: 1,
                    file_id: self.next_entry.get(),
                },
            );
            self.next_entry.set(self.next_entry.get() + 1);
            // A step is required for the scope to record the transaction; the
            // relative stub path never touches the filesystem.
            let transaction = Transaction::complete(
                UndoOperation::CreateFolder,
                vec![UndoStep::created_folder(
                    entry_id.clone(),
                    std::path::PathBuf::from(name),
                )],
            );
            EntryMutationOutcome {
                entry_id,
                name: EntryName::new(name).expect("stub names are valid"),
                transaction,
            }
        }
    }

    impl OperationsPort for StubPort {
        async fn transfer_batch<P, D>(
            &self,
            request: BatchTransferRequest,
            _cancel: CancelToken,
            _on_progress: P,
            _decide: D,
        ) -> Result<BatchPasteReport, OperationsPortError>
        where
            P: Fn(TransferProgress) + Send + 'static,
            D: FnMut(&ConflictInfo) -> CollisionDecision + Send + 'static,
        {
            if request.sources.is_empty() {
                return Ok(BatchPasteReport::new(
                    Vec::new(),
                    Vec::new(),
                    Vec::new(),
                    0,
                    Transaction::complete(UndoOperation::Move, Vec::new()),
                ));
            }
            let mut transferred = Vec::new();
            let mut steps = Vec::new();
            for _ in &request.sources {
                let entry_id = EntryIdIssuer::new().issue_from_file_identity(
                    &RootId("test".to_owned()),
                    FileIdentity {
                        volume_serial: 1,
                        file_id: self.next_entry.get(),
                    },
                );
                self.next_entry.set(self.next_entry.get() + 1);
                let step = winds_core::undo::UndoStep::moved(
                    entry_id.clone(),
                    self.paste_from.borrow().clone(),
                    std::path::PathBuf::from("C:/data/目标.txt"),
                );
                steps.push(step.clone());
                transferred.push(TransferredEntry::new(
                    entry_id,
                    EntryName::new("目标.txt").expect("stub name is valid"),
                    Transaction::complete(UndoOperation::Move, vec![step]),
                ));
            }
            Ok(BatchPasteReport::new(
                transferred,
                Vec::new(),
                Vec::new(),
                0,
                Transaction::complete(UndoOperation::Move, steps),
            ))
        }

        async fn create_entry(
            &self,
            request: CreateEntryRequest,
        ) -> Result<EntryMutationOutcome, OperationsPortError> {
            let outcome = self.outcome(&request.name);
            self.names.borrow_mut().push(request.name);
            Ok(outcome)
        }

        async fn rename_entry(
            &self,
            _parent: DirTarget,
            _old_name: String,
            new_name: String,
        ) -> Result<EntryMutationOutcome, OperationsPortError> {
            let outcome = self.outcome(&new_name);
            self.names.borrow_mut().push(new_name);
            Ok(outcome)
        }

        async fn delete_entry(
            &self,
            request: DeleteRequest,
        ) -> Result<DeleteOutcome, OperationsPortError> {
            let call = self.delete_calls.get();
            self.delete_calls.set(call + 1);
            if call >= self.fail_deletes_from.get() {
                return Err(OperationsPortError::CancelledBeforeStart);
            }
            let entry_id = EntryIdIssuer::new().issue_from_file_identity(
                &RootId("test".to_owned()),
                FileIdentity {
                    volume_serial: 1,
                    file_id: self.next_entry.get(),
                },
            );
            self.next_entry.set(self.next_entry.get() + 1);
            // A permanent delete carries an empty transaction and never
            // enters the scope; the recycle delete carries one step.
            let transaction = if request.allow_permanent {
                Transaction::complete(UndoOperation::Delete, Vec::new())
            } else {
                Transaction::complete(
                    UndoOperation::Delete,
                    vec![UndoStep::deleted(
                        entry_id.clone(),
                        std::path::PathBuf::from(&request.name),
                        RecycleEntry::new("stub-token"),
                    )],
                )
            };
            self.names.borrow_mut().push(request.name);
            Ok(DeleteOutcome {
                entry_id,
                transaction,
            })
        }

        async fn undo_transaction(
            &self,
            transaction: Transaction,
        ) -> Result<UndoRecord, OperationsPortError> {
            self.undo_calls.borrow_mut().push(transaction.operation());
            self.undo_details
                .borrow_mut()
                .push((transaction.steps().len(), transaction.completion()));
            if self.undo_fails.get() {
                return Err(OperationsPortError::CancelledBeforeStart);
            }
            Ok(UndoRecord {
                operation: transaction.operation(),
                rolled_back: Vec::new(),
                conflict_renames: Vec::new(),
                skipped: Vec::new(),
            })
        }
    }

    fn root_target() -> DirTarget {
        DirTarget::new(EntryIdIssuer::new().issue_from_file_identity(
            &RootId("test".to_owned()),
            FileIdentity {
                volume_serial: 1,
                file_id: 0,
            },
        ))
    }

    fn source(name: &str) -> BatchTransferSource {
        BatchTransferSource {
            parent: root_target(),
            entry_id: root_target().entry_id().clone(),
            name: name.to_owned(),
        }
    }

    #[test]
    fn create_folder_forwards_the_name_and_records_the_undo_step() {
        let (stub, names) = stub();
        let ops = EntryOperations::new(stub);

        let mutation =
            block_on(ops.create_folder(&root_target(), "新建资料夹")).expect("create succeeds");
        assert_eq!(mutation.name.as_str(), "新建资料夹");
        assert_eq!(names.borrow().as_slice(), ["新建资料夹"]);
        assert_eq!(ops.undo_depth(), 1, "the transaction joined the scope");
    }

    #[test]
    fn create_file_and_rename_each_grow_the_undo_scope() {
        let (stub, names) = stub();
        let ops = EntryOperations::new(stub);
        let parent = root_target();

        let file = block_on(ops.create_file(&parent, "笔记.txt")).expect("create succeeds");
        assert_eq!(file.name.as_str(), "笔记.txt");
        let rename =
            block_on(ops.rename_entry(&parent, "笔记.txt", "定稿.txt")).expect("rename succeeds");
        assert_eq!(rename.name.as_str(), "定稿.txt");
        assert_ne!(file.entry_id, rename.entry_id, "each mutation keeps its id");
        assert_eq!(names.borrow().as_slice(), ["笔记.txt", "定稿.txt"]);
        assert_eq!(ops.undo_depth(), 2);
    }

    #[test]
    fn recycle_delete_grows_the_undo_scope_and_permanent_delete_does_not() {
        let (stub, names) = stub();
        let ops = EntryOperations::new(stub);
        let parent = root_target();

        let recycled = block_on(ops.delete_entry(&parent, "报告.txt", false))
            .expect("recycle delete succeeds");
        assert!(recycled.undoable, "the recycle delete stays undoable");
        let permanent = block_on(ops.delete_entry(&parent, "报告.txt", true))
            .expect("permanent delete succeeds");
        assert!(
            !permanent.undoable,
            "the permanent delete never enters the undo stack"
        );
        assert_eq!(names.borrow().as_slice(), ["报告.txt", "报告.txt"]);
        assert_eq!(ops.undo_depth(), 1, "only the recycle delete is undoable");
    }

    #[test]
    fn a_batch_delete_merges_into_one_undo_step() {
        let (stub, names) = stub();
        let details = Rc::clone(&stub.undo_details);
        let ops = EntryOperations::new(stub);
        let parent = root_target();

        let results = block_on(ops.delete_entries(
            &parent,
            vec!["一.txt".to_owned(), "二.txt".to_owned()],
            false,
        ));
        assert!(
            results.iter().all(|(name, result)| result
                .as_ref()
                .expect("the delete succeeds")
                .undoable
                && (name == "一.txt" || name == "二.txt")),
            "every entry of the batch reports undoable"
        );
        assert_eq!(names.borrow().as_slice(), ["一.txt", "二.txt"]);
        assert_eq!(ops.undo_depth(), 1, "the whole batch is a single undo step");

        let record = block_on(async {
            ops.undo_entry()
                .await
                .expect("a transaction is queued")
                .expect("the rollback runs")
        });
        assert_eq!(record.operation, UndoOperation::Delete);
        assert_eq!(
            details.borrow().as_slice(),
            &[(2, TransactionCompletion::Complete)],
            "one undo carries every step of the batch"
        );
        assert_eq!(ops.undo_depth(), 0, "one undo consumed the whole batch");
    }

    #[test]
    fn a_batch_with_failures_keeps_the_survivors_as_one_partial_step() {
        let (stub, _) = stub();
        stub.fail_deletes_from.set(1);
        let details = Rc::clone(&stub.undo_details);
        let ops = EntryOperations::new(stub);
        let parent = root_target();

        let results = block_on(ops.delete_entries(
            &parent,
            vec![
                "一.txt".to_owned(),
                "二.txt".to_owned(),
                "三.txt".to_owned(),
            ],
            false,
        ));
        assert!(
            results[0]
                .1
                .as_ref()
                .expect("the first delete succeeds")
                .undoable
        );
        assert!(results[1].1.is_err(), "the second entry fails");
        assert!(results[2].1.is_err(), "the third entry fails");
        assert_eq!(
            ops.undo_depth(),
            1,
            "the survivors of a failed batch stay one undo step"
        );

        let record = block_on(async {
            ops.undo_entry()
                .await
                .expect("a transaction is queued")
                .expect("the rollback runs")
        });
        assert_eq!(record.operation, UndoOperation::Delete);
        assert_eq!(
            details.borrow().as_slice(),
            &[(1, TransactionCompletion::Partial)],
            "the merged transaction only holds the successful steps"
        );
        assert_eq!(ops.undo_depth(), 0, "one undo consumed the whole batch");
    }

    #[test]
    fn a_batch_paste_is_one_undo_step_and_reports_the_entries() {
        let (stub, _) = stub();
        let ops = EntryOperations::new(stub);

        let record = block_on(ops.paste_batch(
            BatchTransferRequest {
                sources: vec![source("一.txt"), source("二.txt")],
                dest_parent: root_target(),
                intent: PasteIntent::Move,
                allow_permanent_overwrite: false,
            },
            CancelToken::new(),
            |_| {},
            |_: &ConflictInfo| unreachable!("the stub never conflicts"),
        ))
        .expect("the paste commits");
        assert_eq!(record.transferred.len(), 2);
        assert!(record.skipped.is_empty());
        assert!(record.failures.is_empty());
        assert_eq!(record.cancelled_unprocessed, 0);
        assert!(record.undoable, "the merged transaction entered the scope");
        assert!(!record.undo_degraded);
        assert_eq!(ops.undo_depth(), 1, "the whole paste is one undo step");

        let pasted = block_on(async {
            ops.undo_entry()
                .await
                .expect("a transaction is queued")
                .expect("the rollback runs")
        });
        assert_eq!(pasted.operation, UndoOperation::Move);
        assert_eq!(ops.undo_depth(), 0, "one undo consumed the whole paste");
    }

    #[test]
    fn a_paste_over_the_single_step_budget_reports_degraded() {
        let (stub, _) = stub();
        *stub.paste_from.borrow_mut() = PathBuf::from("n".repeat(UNDO_STEP_BYTE_LIMIT + 1));
        let ops = EntryOperations::new(stub);

        let record = block_on(ops.paste_batch(
            BatchTransferRequest {
                sources: vec![source("一.txt")],
                dest_parent: root_target(),
                intent: PasteIntent::Move,
                allow_permanent_overwrite: false,
            },
            CancelToken::new(),
            |_| {},
            |_: &ConflictInfo| unreachable!("the stub never conflicts"),
        ))
        .expect("the paste commits");
        assert!(!record.undoable, "a degraded paste is not undoable");
        assert!(record.undo_degraded, "the degradation surfaces to the app");
        assert_eq!(
            ops.undo_depth(),
            0,
            "a degraded transaction never enters the stack"
        );
    }

    #[test]
    fn a_delete_over_the_single_step_budget_reports_degraded() {
        let (stub, _) = stub();
        let ops = EntryOperations::new(stub);
        let parent = root_target();
        let long_name = "n".repeat(UNDO_STEP_BYTE_LIMIT + 1);

        let record =
            block_on(ops.delete_entry(&parent, &long_name, false)).expect("the delete commits");
        assert!(!record.undoable, "a degraded delete is not undoable");
        assert!(record.degraded, "the degradation surfaces to the app");
        assert_eq!(ops.undo_depth(), 0);
    }

    #[test]
    fn a_create_over_the_single_step_budget_reports_degraded() {
        let (stub, _) = stub();
        let ops = EntryOperations::new(stub);
        let parent = root_target();
        let long_name = "n".repeat(UNDO_STEP_BYTE_LIMIT + 1);

        let mutation = block_on(ops.create_folder(&parent, &long_name)).expect("create commits");
        assert!(mutation.degraded, "the refusal surfaces with the mutation");
        assert_eq!(ops.undo_depth(), 0, "the refused transaction stays out");
    }

    #[test]
    fn undo_entry_hands_the_newest_transaction_to_the_port() {
        let (stub, names) = stub();
        let ops = EntryOperations::new(stub);
        let parent = root_target();

        assert!(
            block_on(ops.undo_entry()).is_none(),
            "an empty scope has no undo"
        );
        block_on(ops.create_folder(&parent, "资料夹")).expect("create succeeds");
        let record = block_on(async {
            ops.undo_entry()
                .await
                .expect("a transaction is queued")
                .expect("the rollback runs")
        });
        assert_eq!(record.operation, UndoOperation::CreateFolder);
        assert_eq!(ops.undo_depth(), 0, "the undo consumed the transaction");
        assert_eq!(names.borrow().as_slice(), ["资料夹"]);
    }

    #[test]
    fn a_failed_undo_rollback_restores_the_transaction() {
        let (stub, names) = stub();
        let undo_fails = Rc::clone(&stub.undo_fails);
        undo_fails.set(true);
        let ops = EntryOperations::new(stub);
        let parent = root_target();

        block_on(ops.create_folder(&parent, "资料夹")).expect("create succeeds");
        let error = block_on(async {
            ops.undo_entry()
                .await
                .expect("a transaction is queued")
                .expect_err("the rollback fails")
        });
        assert!(matches!(error, OperationsPortError::CancelledBeforeStart));
        assert_eq!(
            ops.undo_depth(),
            1,
            "the transaction went back on the stack"
        );
        assert_eq!(names.borrow().as_slice(), ["资料夹"]);

        // A later undo can still consume the restored transaction.
        undo_fails.set(false);
        let record = block_on(async {
            ops.undo_entry()
                .await
                .expect("a transaction is queued")
                .expect("the retry runs")
        });
        assert_eq!(record.operation, UndoOperation::CreateFolder);
        assert_eq!(ops.undo_depth(), 0);
    }
}
