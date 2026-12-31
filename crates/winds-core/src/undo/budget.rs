//! Single-step undo budget: the hard guardrail that keeps one undo step's
//! held path and handle data bounded (ADR-0004「单步上限」).
//!
//! A transaction whose estimate exceeds either limit is refused by the scope
//! (`RecordOutcome::Degraded`), stays off the stack, and never evicts an
//! existing step. The estimate covers every path and handle byte the step
//! holds, not the file sizes on disk: the budget guards the memory a step
//! pins, and delete steps reference entries that no longer exist to stat.

use super::scope::UndoStepBudget;
use super::transaction::{Transaction, UndoStep};

/// Maximum entries one undo step may hold before it is refused (ADR-0004).
pub const UNDO_STEP_ENTRY_LIMIT: usize = 20_000;

/// Maximum path and handle bytes one undo step may hold before it is refused
/// (ADR-0004).
pub const UNDO_STEP_BYTE_LIMIT: usize = 4 * 1024 * 1024;

/// The ADR-0004 single-step budget applied uniformly to delete, move and
/// overwrite transactions.
#[derive(Clone, Copy, Debug, Default)]
pub struct StaticStepBudget;

impl UndoStepBudget for StaticStepBudget {
    fn admits(&self, transaction: &Transaction) -> bool {
        if transaction.steps().len() > UNDO_STEP_ENTRY_LIMIT {
            return false;
        }
        let held: usize = transaction.steps().iter().map(UndoStep::held_bytes).sum();
        held <= UNDO_STEP_BYTE_LIMIT
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::super::scope::UndoStepBudget;
    use super::super::transaction::{RecycleEntry, StagedOverwrite, UndoOperation, UndoStep};
    use super::{StaticStepBudget, UNDO_STEP_BYTE_LIMIT, UNDO_STEP_ENTRY_LIMIT};
    use crate::contract::EntryIdIssuer;

    fn entry_id(seed: u128) -> crate::contract::EntryId {
        EntryIdIssuer::new().issue_from_file_identity(
            &crate::paths::RootId("test".to_owned()),
            crate::contract::FileIdentity {
                volume_serial: 1,
                file_id: seed,
            },
        )
    }

    #[test]
    fn a_transaction_within_both_limits_is_admitted() {
        let transaction = super::super::transaction::Transaction::complete(
            UndoOperation::Delete,
            vec![UndoStep::deleted(
                entry_id(1),
                PathBuf::from("C:/data/报告.txt"),
                RecycleEntry::new("token-1"),
            )],
        );
        assert!(StaticStepBudget.admits(&transaction));
    }

    #[test]
    fn a_transaction_over_the_entry_limit_is_refused() {
        let steps = (0..=UNDO_STEP_ENTRY_LIMIT)
            .map(|n| {
                UndoStep::deleted(
                    entry_id(n as u128 + 1),
                    PathBuf::from("C:/data/item.txt"),
                    RecycleEntry::new("token"),
                )
            })
            .collect();
        let transaction =
            super::super::transaction::Transaction::complete(UndoOperation::Delete, steps);
        assert!(!StaticStepBudget.admits(&transaction));
    }

    #[test]
    fn a_transaction_at_exactly_the_entry_limit_is_admitted() {
        let steps = (0..UNDO_STEP_ENTRY_LIMIT)
            .map(|n| {
                UndoStep::deleted(
                    entry_id(n as u128 + 1),
                    PathBuf::from("C:/data/item.txt"),
                    RecycleEntry::new("token"),
                )
            })
            .collect();
        let transaction =
            super::super::transaction::Transaction::complete(UndoOperation::Delete, steps);
        assert!(StaticStepBudget.admits(&transaction));
    }

    #[test]
    fn a_transaction_over_the_byte_limit_is_refused() {
        let long_name = "n".repeat(UNDO_STEP_BYTE_LIMIT);
        let transaction = super::super::transaction::Transaction::complete(
            UndoOperation::Delete,
            vec![UndoStep::overwrote(
                entry_id(1),
                PathBuf::from(long_name),
                StagedOverwrite::new("token"),
            )],
        );
        assert!(!StaticStepBudget.admits(&transaction));
    }

    #[test]
    fn a_transaction_at_exactly_the_byte_limit_is_admitted() {
        // Overwrote holds the target path plus the staged token; the name is
        // shortened by the token length so the estimate equals the limit.
        let long_name = "n".repeat(UNDO_STEP_BYTE_LIMIT - "token".len());
        let transaction = super::super::transaction::Transaction::complete(
            UndoOperation::Delete,
            vec![UndoStep::overwrote(
                entry_id(1),
                PathBuf::from(long_name),
                StagedOverwrite::new("token"),
            )],
        );
        assert!(StaticStepBudget.admits(&transaction));
    }
}
