//! Entry-mutation use case: inline create and rename with undo records.
//!
//! The use case forwards create and rename calls to the operations port and
//! pushes each returned transaction into its own [`UndoScope`], so every
//! user-visible mutation stays undoable once an undo command lands. Name
//! validation and conflict resolution live in `winds-core`; this layer only
//! orchestrates.

use std::sync::Mutex;

use winds_core::contract::{DirTarget, EntryId, EntryName};
use winds_core::undo::UndoScope;

use crate::ports::operations::{
    CreateEntryRequest, EntryMutationOutcome, NewEntryKind, OperationsPort, OperationsPortError,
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

    /// Pushes the outcome's transaction into the scope and strips the
    /// transaction from what the caller sees.
    fn record(
        &self,
        outcome: EntryMutationOutcome,
    ) -> Result<EntryMutation, OperationsPortError> {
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
    use winds_core::contract::{DirTarget, EntryIdIssuer, FileIdentity, EntryName};
    use winds_core::operations::TransferProgress;
    use winds_core::paths::RootId;
    use winds_core::undo::{Transaction, UndoOperation, UndoStep};

    use super::EntryOperations;
    use crate::cancellation::CancelToken;
    use crate::ports::operations::{
        CreateEntryRequest, EntryMutationOutcome, OperationsPort, OperationsPortError,
        TransferOutcome, TransferRequest,
    };

    /// Records the calls it receives and answers with canned outcomes. The
    /// recorded names live in a shared cell so tests can read them after the
    /// port moved into the use case.
    struct StubPort {
        names: Rc<RefCell<Vec<String>>>,
        next_entry: Cell<u128>,
    }

    fn stub() -> (StubPort, Rc<RefCell<Vec<String>>>) {
        let names = Rc::new(RefCell::new(Vec::new()));
        let port = StubPort {
            names: Rc::clone(&names),
            next_entry: Cell::new(1),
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
}
