//! Pure model tests for the operation summary (WND-133): the severity and
//! slot-text rules of the design table, the group builders for each
//! operation kind, and the notice-modal trigger.

use std::time::{Duration, Instant};

use winds_app::usecases::entry_ops::PasteRecord;
use winds_core::contract::{EntryId, EntryIdIssuer, EntryName, FileIdentity, RootId};
use winds_core::diagnostics::MessageKey;
use winds_core::operations::PasteIntent;

use super::{OperationSummary, REMINDER_TTL, ReminderState, RetryIntent, SummarySeverity};

fn entry_id(ordinal: u128) -> EntryId {
    EntryIdIssuer::new().issue_from_file_identity(
        &RootId("test".to_owned()),
        FileIdentity {
            volume_serial: 1,
            file_id: ordinal,
        },
    )
}

fn paste_record(
    transferred: usize,
    failures: Vec<(EntryId, MessageKey)>,
    skipped: Vec<(EntryId, EntryName)>,
    cancelled_unprocessed: usize,
    undo_degraded: bool,
) -> PasteRecord {
    let placed = (0..transferred)
        .map(|index| {
            (
                entry_id(100 + index as u128),
                EntryName::new(format!("落点-{index}.txt")).unwrap(),
            )
        })
        .collect();
    PasteRecord {
        transferred: placed,
        skipped,
        failures,
        cancelled_unprocessed,
        undoable: false,
        undo_degraded,
    }
}

/// A resolver that knows exactly one captured identifier; every other id
/// falls back to the unknown-entry text.
fn resolver(known: &EntryId) -> impl Fn(&EntryId) -> Option<String> + '_ {
    let known = known.clone();
    move |id: &EntryId| (id == &known).then(|| "已知条目.txt".to_owned())
}

#[test]
fn a_clean_run_never_reaches_the_slot() {
    assert!(OperationSummary::from_delete_run(2, false, Vec::new(), false).is_none());
    let known = entry_id(1);
    assert!(
        OperationSummary::from_paste_run(
            &paste_record(3, Vec::new(), Vec::new(), 0, false),
            &resolver(&known),
            None
        )
        .is_none()
    );
}

#[test]
fn severity_follows_the_result_table() {
    // Failures weigh as errors even when a degradation travels along.
    let failed = OperationSummary::from_delete_run(
        1,
        true,
        vec![("a.txt".to_owned(), MessageKey::OPERATIONS_CONFLICT)],
        false,
    )
    .expect("partial runs install the slot");
    assert_eq!(failed.severity, SummarySeverity::Error);
    assert!(failed.undo_degraded);
    // Skips without failures weigh as warnings.
    let known = entry_id(1);
    let skipped = OperationSummary::from_paste_run(
        &paste_record(
            1,
            Vec::new(),
            vec![(known.clone(), EntryName::new("b.txt").unwrap())],
            0,
            false,
        ),
        &resolver(&known),
        None,
    )
    .expect("skips install the slot");
    assert_eq!(skipped.severity, SummarySeverity::Warning);
    assert_eq!(
        skipped.skipped[0].reason,
        Some(MessageKey::OPERATIONS_CONFLICT),
        "a paste skip names the collision it avoided"
    );
}

#[test]
fn the_slot_text_follows_the_two_segment_rules() {
    // A degradation without any other note stands alone.
    let degraded = OperationSummary::degraded_mutation();
    assert_eq!(degraded.slot_segments().len(), 1);
    assert_eq!(degraded.slot_segments()[0].key, "error.undo.degraded");

    // A partial run leads with the completion note and appends the
    // not-undoable note.
    let partial = OperationSummary::from_delete_run(
        2,
        true,
        vec![("a.txt".to_owned(), MessageKey::OPERATIONS_CONFLICT)],
        false,
    )
    .unwrap();
    let segments = partial.slot_segments();
    assert_eq!(segments.len(), 2);
    assert_eq!(segments[0].key, "summary.entry_partial");
    assert_eq!(segments[0].args, vec![("count", "1".to_owned())]);
    assert_eq!(segments[1].key, "error.undo.degraded");

    // A zero-success run states the failure reason directly.
    let zero = OperationSummary::from_delete_run(
        0,
        false,
        vec![("a.txt".to_owned(), MessageKey::OPERATIONS_CONFLICT)],
        false,
    )
    .unwrap();
    let segments = zero.slot_segments();
    assert_eq!(segments.len(), 1);
    assert_eq!(segments[0].key, "error.operations.conflict");

    // A cancelled run names the cancel and the processed count.
    let cancelled = OperationSummary::whole_run_error(MessageKey::OPERATIONS_CONFLICT, true);
    let segments = cancelled.slot_segments();
    assert_eq!(segments.len(), 2);
    assert_eq!(segments[0].key, "error.operations.cancelled");
    assert_eq!(segments[1].key, "summary.completed_count");
}

#[test]
fn undo_runs_report_restores_conflicts_and_skips() {
    let known = entry_id(4);
    let summary = OperationSummary::from_undo(
        2,
        vec!["已还原为名字.txt".to_owned()],
        vec![(known.clone(), MessageKey::OPERATIONS_CONFLICT)],
        &resolver(&known),
    )
    .expect("an undo with skips installs the slot");
    assert_eq!(summary.severity, SummarySeverity::Error);
    assert_eq!(summary.restored_count, 3);
    assert_eq!(
        summary.undo_skipped[0].name,
        Some("已知条目.txt".to_owned()),
        "the resolver names the skipped entry"
    );
    assert!(summary.retry.is_none(), "undo never offers retry");
    assert!(!summary.opens_notice, "undo failures stay in the slot");
    let segments = summary.slot_segments();
    assert_eq!(segments[0].key, "summary.entry_undo_skipped");
    assert_eq!(segments[1].key, "summary.entry_conflict");

    // Conflicts alone are a warning with the conflict text only.
    let conflicts = OperationSummary::from_undo(
        1,
        vec!["名字.txt".to_owned()],
        Vec::new(),
        &resolver(&known),
    )
    .unwrap();
    assert_eq!(conflicts.severity, SummarySeverity::Warning);
    assert_eq!(conflicts.slot_segments()[0].key, "summary.entry_conflict");

    // An unknown id keeps `None`, which renders the fallback text.
    let unknown = OperationSummary::from_undo(
        0,
        Vec::new(),
        vec![(entry_id(9), MessageKey::OPERATIONS_CONFLICT)],
        &resolver(&known),
    )
    .unwrap();
    assert_eq!(unknown.undo_skipped[0].name, None);
}

#[test]
fn the_notice_modal_opens_only_for_zero_success_or_wholesale_failures() {
    let known = entry_id(1);
    // A partial paste keeps its successes and never opens the modal.
    let partial = OperationSummary::from_paste_run(
        &paste_record(
            2,
            vec![(known.clone(), MessageKey::OPERATIONS_CONFLICT)],
            Vec::new(),
            0,
            false,
        ),
        &resolver(&known),
        None,
    )
    .unwrap();
    assert!(!partial.opens_notice);

    // A zero-success paste opens the modal.
    let zero = OperationSummary::from_paste_run(
        &paste_record(
            0,
            vec![(known.clone(), MessageKey::OPERATIONS_CONFLICT)],
            Vec::new(),
            0,
            false,
        ),
        &resolver(&known),
        None,
    )
    .unwrap();
    assert!(zero.opens_notice);

    // A cancelled wholesale error reports without the modal.
    let cancelled = OperationSummary::whole_run_error(MessageKey::OPERATIONS_CONFLICT, true);
    assert!(!cancelled.opens_notice);
    assert!(cancelled.cancelled);

    // A non-cancelled wholesale error opens the modal.
    let failed = OperationSummary::whole_run_error(MessageKey::OPERATIONS_CONFLICT, false);
    assert!(failed.opens_notice);
    assert_eq!(failed.severity, SummarySeverity::Error);
}

#[test]
fn delete_retry_keeps_the_names_and_the_irreversibility_grade() {
    let summary = OperationSummary::from_delete_run(
        1,
        false,
        vec![("丢失.txt".to_owned(), MessageKey::OPERATIONS_CONFLICT)],
        true,
    )
    .unwrap();
    assert_eq!(
        summary.retry,
        Some(RetryIntent::Delete {
            names: vec!["丢失.txt".to_owned()],
            allow_permanent: true,
        })
    );
}

#[test]
fn paste_retry_travels_with_the_original_intent() {
    let known = entry_id(1);
    let summary = OperationSummary::from_paste_run(
        &paste_record(
            1,
            vec![(known.clone(), MessageKey::OPERATIONS_CONFLICT)],
            Vec::new(),
            0,
            false,
        ),
        &resolver(&known),
        Some(RetryIntent::Paste {
            names: vec!["已知条目.txt".to_owned()],
            intent: PasteIntent::Move,
        }),
    )
    .unwrap();
    assert_eq!(
        summary.retry,
        Some(RetryIntent::Paste {
            names: vec!["已知条目.txt".to_owned()],
            intent: PasteIntent::Move,
        })
    );
}

#[test]
fn the_reminder_counts_down_only_while_active() {
    let start = Instant::now();
    let mut reminder = ReminderState::new(start);
    assert!(!reminder.expired_deadline(start + REMINDER_TTL - Duration::from_millis(1)));
    assert!(reminder.expired_deadline(start + REMINDER_TTL));

    // Hovering pauses the countdown: after ten seconds of hover the card is
    // still young.
    reminder.set_active(true, start + Duration::from_secs(1));
    assert!(!reminder.expired_deadline(start + Duration::from_secs(10)));

    // Leaving resumes where the pause left off.
    reminder.set_active(false, start + Duration::from_secs(6));
    assert!(
        !reminder.expired_deadline(start + Duration::from_secs(6)),
        "one hovered second must not consume lifetime"
    );
    assert!(reminder.expired_deadline(start + Duration::from_secs(11)));

    // The exit fade keeps frames alive until it finished, then the card
    // leaves.
    assert!(!reminder.needs_frames(start + Duration::from_secs(12), false));
    reminder.dismiss(start + Duration::from_secs(12));
    assert!(reminder.needs_frames(start + Duration::from_secs(12), false));
    assert!(!reminder.needs_frames(start + Duration::from_secs(13), false));
}
