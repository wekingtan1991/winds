//! Behavioral specifications for the domain error model and redacted summaries.

use std::error::Error;
use std::path::PathBuf;

use winds_core::batch::{BatchCompletion, BatchOutcome, BatchUndoState};
use winds_core::contract::{EntryId, EntryIdIssuer, RootId};

fn fixture_id(ordinal: u64) -> EntryId {
    EntryIdIssuer::new().issue_degraded(&RootId("fixture".to_owned()), 0, ordinal)
}
use winds_core::diagnostics::{
    DiagnosedError, DiagnosticContext, MessageKey, UserFacingError, UserFacingSummary,
};
use winds_core::listing::ListingError;
use winds_core::operations::OperationsError;
use winds_core::paths::PathsError;
use winds_core::undo::UndoError;

const INTERNAL_PATH: &str = r"D:\winds-fixture\private\report.txt";

fn ctx(operation: &'static str) -> DiagnosticContext {
    DiagnosticContext::with_path(operation, PathBuf::from(INTERNAL_PATH))
}

fn io_err() -> std::io::Error {
    std::io::Error::new(std::io::ErrorKind::PermissionDenied, "access denied")
}

fn sample_errors() -> Vec<Box<dyn DiagnosedError>> {
    vec![
        Box::new(PathsError::OutOfBounds {
            context: ctx("resolve"),
        }),
        Box::new(ListingError::EnumerationFailed {
            context: ctx("enumerate_page"),
            source: io_err(),
        }),
        Box::new(OperationsError::CopyFailed {
            context: ctx("copy_entry"),
            source: io_err(),
        }),
        Box::new(UndoError::RollbackFailed {
            context: ctx("rollback"),
            source: io_err(),
        }),
    ]
}

#[test]
fn debug_output_of_domain_errors_retains_path_for_local_diagnosis() {
    let escaped_path = format!("{INTERNAL_PATH:?}");
    for error in sample_errors() {
        assert!(
            format!("{error:?}").contains(&escaped_path),
            "debug output must retain the internal path for local diagnosis",
        );
    }
}

#[test]
fn user_visible_output_of_domain_errors_never_contains_path() {
    for error in sample_errors() {
        let summary: UserFacingSummary = error.user_summary();
        assert!(
            !format!("{error}").contains(INTERNAL_PATH),
            "display output must not contain the internal path",
        );
        assert!(
            !format!("{summary:?}").contains(INTERNAL_PATH),
            "summary debug output must not contain the internal path",
        );
        assert!(
            !summary.key().as_str().contains(INTERNAL_PATH),
            "locale key must not contain the internal path",
        );
    }
}

#[test]
fn diagnostic_context_records_operation_and_path_separately() {
    let context = ctx("rename_entry");
    assert_eq!(context.operation, "rename_entry");
    assert_eq!(
        context.path.as_deref(),
        Some(std::path::Path::new(INTERNAL_PATH))
    );
    assert!(format!("{context:?}").contains(&format!("{INTERNAL_PATH:?}")));
}

#[test]
fn each_module_error_maps_to_its_own_locale_key() {
    let paths = PathsError::OutOfBounds {
        context: ctx("resolve"),
    };
    let listing = ListingError::EnumerationFailed {
        context: ctx("enumerate_page"),
        source: io_err(),
    };
    let operations = OperationsError::CopyFailed {
        context: ctx("copy_entry"),
        source: io_err(),
    };
    let undo = UndoError::RollbackFailed {
        context: ctx("rollback"),
        source: io_err(),
    };

    assert_eq!(paths.message_key(), MessageKey::PATHS_OUT_OF_BOUNDS);
    assert_eq!(
        listing.message_key(),
        MessageKey::LISTING_ENUMERATION_FAILED
    );
    assert_eq!(operations.message_key(), MessageKey::OPERATIONS_COPY_FAILED);
    assert_eq!(undo.message_key(), MessageKey::UNDO_FAILED);
    assert_eq!(paths.user_summary().key(), MessageKey::PATHS_OUT_OF_BOUNDS);
}

#[test]
fn undo_skip_reasons_are_distinct_per_cause() {
    let rollback_failed = UndoError::RollbackFailed {
        context: ctx("undo_create_folder"),
        source: io_err(),
    };
    let directory_not_empty = UndoError::DirectoryNotEmpty {
        context: ctx("undo_create_folder"),
        source: io_err(),
    };
    let conflict = UndoError::Conflict {
        context: ctx("undo_create_folder"),
    };
    let entry_unavailable = UndoError::EntryUnavailable {
        context: ctx("undo_create_folder"),
    };
    let capability_unavailable = UndoError::CapabilityUnavailable {
        context: ctx("undo_move"),
    };

    assert_eq!(rollback_failed.message_key(), MessageKey::UNDO_FAILED);
    assert_eq!(
        directory_not_empty.message_key(),
        MessageKey::UNDO_DIRECTORY_NOT_EMPTY
    );
    assert_eq!(conflict.message_key(), MessageKey::UNDO_TARGET_OCCUPIED);
    assert_eq!(
        entry_unavailable.message_key(),
        MessageKey::UNDO_ENTRY_UNAVAILABLE
    );
    assert_eq!(
        capability_unavailable.message_key(),
        MessageKey::UNDO_FAILED
    );
    assert_ne!(
        directory_not_empty.message_key(),
        conflict.message_key(),
        "non-empty directory and replaced entry must render distinct reasons",
    );
    assert!(directory_not_empty.source().is_some());
    assert!(format!("{directory_not_empty:?}").contains(&format!("{INTERNAL_PATH:?}")));
}

#[test]
fn all_message_keys_exist_in_both_locales() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../locales");
    for locale in ["zh-CN", "en-US"] {
        let catalog = std::fs::read_to_string(root.join(locale).join("ui.json"))
            .expect("locale catalog must be readable");
        for key in MessageKey::ALL {
            assert!(
                catalog.contains(&format!("\"{}\"", key.as_str())),
                "missing locale key {} in {}",
                key.as_str(),
                locale,
            );
        }
    }
}

#[test]
fn partial_batch_carries_success_skip_failure_and_an_undoable_transaction() {
    let mut outcome = BatchOutcome::new();
    for index in 0..100 {
        let id = fixture_id(index as u64);
        if index == 49 {
            outcome.record_failure(id, MessageKey::OPERATIONS_COPY_FAILED);
        } else if index == 70 {
            outcome.record_skip(id, MessageKey::OPERATIONS_CONFLICT);
        } else {
            outcome.record_success(id, false);
        }
    }

    assert_eq!(outcome.succeeded.len(), 98);
    assert_eq!(outcome.skipped.len(), 1);
    assert_eq!(outcome.failed.len(), 1);
    assert_eq!(outcome.total(), 100);
    assert_eq!(outcome.completion, BatchCompletion::Partial);
    assert_eq!(outcome.undo_state, BatchUndoState::Undoable);
    assert_eq!(outcome.summary().key(), MessageKey::BATCH_PARTIAL);
    assert!(!format!("{outcome:?}").contains(INTERNAL_PATH));
}

#[test]
fn undo_degraded_batch_retains_item_lists_and_marks_degraded() {
    let mut outcome = BatchOutcome::new();
    outcome.record_success(fixture_id(0), true);
    outcome.record_failure(fixture_id(1), MessageKey::OPERATIONS_DELETE_FAILED);
    outcome.mark_undo_degraded();

    assert!(outcome.succeeded[0].overwrote);
    assert_eq!(outcome.completion, BatchCompletion::Partial);
    assert_eq!(outcome.undo_state, BatchUndoState::Degraded);
    assert_eq!(outcome.succeeded.len(), 1);
    assert_eq!(outcome.failed.len(), 1);
}

#[test]
fn complete_and_empty_batches_report_their_own_completion_status() {
    let mut complete = BatchOutcome::new();
    complete.record_success(fixture_id(0), false);
    assert_eq!(complete.completion, BatchCompletion::Complete);
    assert_eq!(complete.summary().key(), MessageKey::BATCH_COMPLETED);

    let empty = BatchOutcome::new();
    assert_eq!(empty.completion, BatchCompletion::None);
    assert_eq!(empty.undo_state, BatchUndoState::NotApplicable);
    assert_eq!(empty.summary().key(), MessageKey::BATCH_NONE);
}
