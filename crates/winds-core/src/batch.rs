//! Structured skip-and-summarize outcome for batch operations.

use crate::contract::EntryId;
use crate::diagnostics::{MessageKey, UserFacingSummary};

/// An item that completed successfully.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BatchSuccess {
    /// Logical identifier of the affected entry.
    pub entry_id: EntryId,
    /// Whether an existing entry was overwritten and needs undo staging.
    pub overwrote: bool,
}

/// An item skipped without aborting the batch.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BatchSkipped {
    /// Logical identifier of the skipped entry.
    pub entry_id: EntryId,
    /// Redacted reason for skipping the item.
    pub reason: MessageKey,
}

/// An item that failed without aborting the batch.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BatchFailure {
    /// Logical identifier of the failed entry.
    pub entry_id: EntryId,
    /// Redacted reason for the failure.
    pub reason: MessageKey,
}

/// Completion status of a batch operation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BatchCompletion {
    /// Every processed item succeeded.
    Complete,
    /// Some items were skipped or failed while the batch continued.
    Partial,
    /// No items were processed.
    None,
}

/// Undo availability of a batch operation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BatchUndoState {
    /// The successful part forms one undoable transaction.
    Undoable,
    /// The transaction is degraded and cannot be undone.
    Degraded,
    /// No successful side effects to undo.
    NotApplicable,
}

/// Structured outcome of a batch operation that continues past failures.
///
/// All item identifiers are logical; no path is stored in the outcome.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BatchOutcome {
    /// Items that completed successfully.
    pub succeeded: Vec<BatchSuccess>,
    /// Items skipped without aborting the batch.
    pub skipped: Vec<BatchSkipped>,
    /// Items that failed without aborting the batch.
    pub failed: Vec<BatchFailure>,
    /// Completion status of the enclosing transaction.
    pub completion: BatchCompletion,
    /// Undo availability of the successful part.
    pub undo_state: BatchUndoState,
}

impl BatchOutcome {
    /// Creates an empty outcome.
    pub fn new() -> Self {
        Self {
            succeeded: Vec::new(),
            skipped: Vec::new(),
            failed: Vec::new(),
            completion: BatchCompletion::None,
            undo_state: BatchUndoState::NotApplicable,
        }
    }

    /// Records a successful item and refreshes the completion status.
    pub fn record_success(&mut self, entry_id: EntryId, overwrote: bool) {
        self.succeeded.push(BatchSuccess {
            entry_id,
            overwrote,
        });
        self.refresh_completion();
        self.refresh_undo_state();
    }

    /// Records a skipped item and refreshes the completion status.
    pub fn record_skip(&mut self, entry_id: EntryId, reason: MessageKey) {
        self.skipped.push(BatchSkipped { entry_id, reason });
        self.refresh_completion();
    }

    /// Records a failed item and refreshes the completion status.
    pub fn record_failure(&mut self, entry_id: EntryId, reason: MessageKey) {
        self.failed.push(BatchFailure { entry_id, reason });
        self.refresh_completion();
    }

    /// Marks the undo step as degraded while keeping the recorded item lists.
    pub fn mark_undo_degraded(&mut self) {
        self.undo_state = BatchUndoState::Degraded;
    }

    /// Returns the total number of processed items.
    pub fn total(&self) -> usize {
        self.succeeded.len() + self.skipped.len() + self.failed.len()
    }

    /// Returns the redacted summary for the batch completion status.
    pub fn summary(&self) -> UserFacingSummary {
        let key = match self.completion {
            BatchCompletion::Complete => MessageKey::BATCH_COMPLETED,
            BatchCompletion::Partial => MessageKey::BATCH_PARTIAL,
            BatchCompletion::None => MessageKey::BATCH_NONE,
        };
        UserFacingSummary::new(key)
    }

    fn refresh_completion(&mut self) {
        self.completion = if self.total() == 0 {
            BatchCompletion::None
        } else if self.skipped.is_empty() && self.failed.is_empty() {
            BatchCompletion::Complete
        } else {
            BatchCompletion::Partial
        };
    }

    fn refresh_undo_state(&mut self) {
        if self.undo_state == BatchUndoState::NotApplicable {
            self.undo_state = BatchUndoState::Undoable;
        }
    }
}

impl Default for BatchOutcome {
    fn default() -> Self {
        Self::new()
    }
}
