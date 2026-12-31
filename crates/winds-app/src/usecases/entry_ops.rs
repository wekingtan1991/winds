//! Entry-mutation use case: inline create, rename, delete and undo.
//!
//! The use case forwards create, rename and delete calls to the operations
//! port and pushes each undoable returned transaction into its own
//! [`UndoScope`], so every user-visible mutation stays undoable through the
//! undo entry point. Permanent deletes carry no transaction and never enter
//! the stack (ADR-0004). Undo pops the newest transaction and schedules its
//! blocking rollback through the port on a background executor (ADR-0007);
//! name validation, conflict resolution and the rollback itself live in
//! `winds-core`; this layer only orchestrates.

use std::sync::Mutex;

use winds_core::contract::{DirTarget, EntryId, EntryName};
use winds_core::undo::UndoScope;

use crate::ports::operations::{
    CreateEntryRequest, DeleteOutcome, DeleteRecord, DeleteRequest, EntryMutationOutcome,
    NewEntryKind, OperationsPort, OperationsPortError, UndoRecord,
};

/// One completed user-visible entry mutation.
#[derive(Clone, Debug)]
pub struct EntryMutation {
    /// Logical identifier of the entry after the mutation.
    pub entry_id: EntryId,
    /// Entry name after the mutation (the fallback suffix on create).
    pub name: EntryName,
}

/// Orchestrates create and rename against the operations port and keeps the
/// undo scope for the mutations it performed.
pub struct EntryOperations<P: OperationsPort> {
    port: P,
    scope: Mutex<UndoScope>,
}

impl<P: OperationsPort> EntryOperations<P> {
    /// Wraps `port` with an empty undo scope.
    pub fn new(port: P) -> Self {
        Self {
            port,
            scope: Mutex::new(UndoScope::new()),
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

    /// Deletes one entry under `parent` and records its undo transaction.
    ///
    /// A recycle-bin delete returns `undoable == true`; a permanent delete
    /// carries an empty transaction that the scope ignores, so it reports
    /// `undoable == false` and never enters the stack (ADR-0004).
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
        let undoable = matches!(
            self.scope
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .push(transaction),
            winds_core::undo::RecordOutcome::Recorded
        );
        Ok(DeleteRecord { entry_id, undoable })
    }

    /// Rolls the newest transaction back through the port.
    ///
    /// Returns `None` when the stack is empty, so the caller distinguishes
    /// "nothing to undo" from a failed rollback. If the port cannot schedule
    /// the rollback, the transaction is pushed back onto the stack in its
    /// original (newest) position and the error is reported.
    pub async fn undo_entry(&self) -> Option<Result<UndoRecord, OperationsPortError>> {
        let transaction = self
            .scope
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .pop_undo()?;
        let restore = transaction.clone();
        match self.port.undo_transaction(transaction).await {
            Ok(record) => Some(Ok(record)),
            Err(error) => {
                self.scope
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .push(restore);
                Some(Err(error))
            }
        }
    }

    /// Pushes the outcome's transaction into the scope and strips the
    /// transaction from what the caller sees.
    fn record(&self, outcome: EntryMutationOutcome) -> Result<EntryMutation, OperationsPortError> {
        let EntryMutationOutcome {
            entry_id,
            name,
            transaction,
        } = outcome;
        let mut scope = self
            .scope
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        scope.push(transaction);
        Ok(EntryMutation { entry_id, name })
    }
}

#[cfg(test)]
mod tests {
    use std::cell::{Cell, RefCell};
    use std::rc::Rc;

    use futures_lite::future::block_on;
    use winds_core::contract::{DirTarget, EntryIdIssuer, EntryName, FileIdentity};
    use winds_core::operations::TransferProgress;
    use winds_core::paths::RootId;
    use winds_core::undo::{RecycleEntry, Transaction, UndoOperation, UndoStep};

    use super::EntryOperations;
    use crate::cancellation::CancelToken;
    use crate::ports::operations::{
        CreateEntryRequest, DeleteOutcome, DeleteRequest, EntryMutationOutcome, OperationsPort,
        OperationsPortError, TransferOutcome, TransferRequest, UndoRecord,
    };

    /// Records the calls it receives and answers with canned outcomes. The
    /// recorded names live in a shared cell so tests can read them after the
    /// port moved into the use case.
    struct StubPort {
        names: Rc<RefCell<Vec<String>>>,
        next_entry: Cell<u128>,
        /// Operations of the transactions the undo entry handed over.
        undo_calls: Rc<RefCell<Vec<UndoOperation>>>,
        /// When set, the undo rollback fails and the transaction must be
        /// restored onto the scope. Shared with the test through an `Rc` so
        /// the flag can flip after the port moved into the use case.
        undo_fails: Rc<Cell<bool>>,
    }

    fn stub() -> (StubPort, Rc<RefCell<Vec<String>>>) {
        let names = Rc::new(RefCell::new(Vec::new()));
        let port = StubPort {
            names: Rc::clone(&names),
            next_entry: Cell::new(1),
            undo_calls: Rc::new(RefCell::new(Vec::new())),
            undo_fails: Rc::new(Cell::new(false)),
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
        async fn transfer<P>(
            &self,
            _request: TransferRequest,
            _cancel: CancelToken,
            _on_progress: P,
        ) -> Result<TransferOutcome, OperationsPortError>
        where
            P: Fn(TransferProgress) + Send,
        {
            Err(OperationsPortError::CancelledBeforeStart)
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
