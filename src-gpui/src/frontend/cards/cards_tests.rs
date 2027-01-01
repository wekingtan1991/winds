//! Pure model tests for the operation card group: countdowns, hover and
//! focus pauses, progress smoothing, fold cycling, collapse and the
//! cancel-once rule. The clock is injected, so no test waits on a real
//! timer.

use std::time::{Duration, Instant};

use winds_core::operations::TransferProgress;

use super::*;

fn t0() -> Instant {
    Instant::now()
}

fn progress(
    bytes_total: u64,
    bytes_done: u64,
    entries_total: u64,
    entries_done: u64,
) -> TransferProgress {
    TransferProgress {
        bytes_total,
        bytes_done,
        entries_total,
        entries_done,
    }
}

fn running_group() -> (CardGroup, u64) {
    let mut group = CardGroup::new();
    let id = group.begin_paste(CardKind::PasteCopy, 3);
    (group, id)
}

fn succeeded_group(undoable: bool) -> (CardGroup, u64, Instant) {
    let mut group = CardGroup::new();
    let id = group.begin_paste(CardKind::PasteCopy, 3);
    let now = t0();
    group.finish_running(id, undoable, now);
    (group, id, now)
}

#[test]
fn the_card_shows_preparing_until_the_first_sample_arrives() {
    let (mut group, id) = running_group();
    let probe = group.running_probe(t0()).expect("the running card probes");
    assert!(probe.preparing);
    assert_eq!(probe.bytes_total, 0);
    group.report_progress(id, &progress(1000, 0, 3, 0), t0());
    let probe = group.running_probe(t0()).expect("the running card probes");
    assert!(!probe.preparing);
    assert_eq!(probe.bytes_total, 1000);
}

#[test]
fn the_bar_fills_by_real_bytes_over_at_most_the_smoothing_window() {
    let mut smoother = ProgressSmoother::new();
    let now = t0();
    smoother.sample(&progress(10_000, 2_000, 4, 1), now);
    // Halfway through the smoothing window the displayed value sits at
    // half the ramp, not at the raw sample nor at zero.
    let half = smoother.displayed_bytes(now + Duration::from_millis(60), false);
    assert!((400.0..=2_000.0).contains(&half), "half-ramp value {half}");
    // Past the window the displayed value converges on the sample.
    assert_eq!(
        smoother.displayed_bytes(now + Duration::from_millis(121), false),
        2_000.0
    );
    assert_eq!(
        smoother.fill_ratio(now + Duration::from_millis(121), false),
        Some(0.2)
    );
}

#[test]
fn reduced_motion_snaps_displayed_values_to_the_latest_sample() {
    let mut smoother = ProgressSmoother::new();
    let now = t0();
    smoother.sample(&progress(10_000, 2_000, 4, 1), now);
    assert_eq!(
        smoother.displayed_bytes(now + Duration::from_millis(1), true),
        2_000.0
    );
}

#[test]
fn entries_fill_the_bar_when_the_run_carries_no_bytes() {
    let mut smoother = ProgressSmoother::new();
    let now = t0();
    smoother.sample(&progress(0, 0, 4, 2), now);
    assert_eq!(
        smoother.fill_ratio(now + Duration::from_millis(121), false),
        Some(0.5)
    );
}

#[test]
fn a_plain_success_card_fades_out_after_five_seconds() {
    let (mut group, id, now) = succeeded_group(false);
    assert_eq!(group.undoable_count(), 0);
    assert!(!group.tick(now + Duration::from_millis(4_999), false));
    assert!(group.tick(now + Duration::from_millis(5_001), false));
    // The card enters its fade; one more tick past the fade window drops it.
    assert!(group.tick(now + Duration::from_millis(5_001) + CARD_FADE, false));
    assert!(group.is_empty());
    let _ = id;
}

#[test]
fn an_undoable_success_card_stays_ten_seconds() {
    let (mut group, _id, now) = succeeded_group(true);
    assert_eq!(group.undoable_count(), 1);
    assert!(!group.tick(now + Duration::from_millis(9_999), false));
    assert!(group.tick(now + Duration::from_millis(10_001), false));
}

#[test]
fn hovering_a_success_card_pauses_and_shifts_its_countdown() {
    let (mut group, id, now) = succeeded_group(false);
    group.set_hover(id, true, now + Duration::from_secs(1));
    // Four seconds later the countdown is still paused.
    assert!(!group.tick(now + Duration::from_secs(5), false));
    // Unhovering after two more seconds shifts the expiry by that pause.
    group.set_hover(id, false, now + Duration::from_secs(3));
    assert!(!group.tick(now + Duration::from_secs(6), false));
    assert!(group.tick(now + Duration::from_secs(7), false));
}

#[test]
fn keyboard_focus_inside_a_card_pauses_its_countdown() {
    let (mut group, id, now) = succeeded_group(false);
    group.set_focused(id, true, now);
    assert!(!group.tick(now + Duration::from_secs(6), false));
    // Unfocusing while the pointer still hovers keeps the pause.
    group.set_hover(id, true, now);
    group.set_focused(id, false, now + Duration::from_secs(1));
    assert!(!group.tick(now + Duration::from_secs(7), false));
    group.set_hover(id, false, now + Duration::from_secs(2));
    assert!(group.tick(now + Duration::from_secs(8), false));
}

#[test]
fn only_the_first_cancel_press_flips_the_running_card() {
    let (mut group, id) = running_group();
    assert!(group.request_cancel(id));
    assert!(!group.request_cancel(id));
    let probe = group.running_probe(t0()).expect("the running card probes");
    assert!(probe.cancel_requested);
}

#[test]
fn a_cancelled_or_failed_run_drops_its_card_instead_of_finishing_it() {
    let (mut group, id) = running_group();
    group.drop_card(id);
    assert!(group.is_empty());
}

#[test]
fn the_group_keeps_cards_while_the_status_bar_collapsed_it() {
    let (mut group, _id, _now) = succeeded_group(true);
    assert!(!group.collapsed());
    group.set_collapsed(true);
    assert!(group.collapsed());
    assert_eq!(group.len(), 1);
    group.set_collapsed(false);
    assert_eq!(group.len(), 1);
}

#[test]
fn five_cards_show_three_and_the_fold_bar_cycles_the_batch() {
    let mut group = CardGroup::new();
    let first = group.add_success(CardKind::Delete, 1, false, t0());
    let mut middle = Vec::new();
    for _ in 0..3 {
        middle.push(group.add_success(CardKind::PasteCopy, 1, false, t0()));
    }
    let newest = group.add_success(CardKind::PasteMove, 1, true, t0());
    assert_eq!(group.hidden_count(), 2);
    // The default window shows the newest three cards.
    let visible: Vec<u64> = group.visible_cards().iter().map(|card| card.id).collect();
    assert_eq!(visible, vec![middle[1], middle[2], newest]);
    // Cycling rotates the window forward over the remaining cards.
    group.cycle_batch();
    let visible: Vec<u64> = group.visible_cards().iter().map(|card| card.id).collect();
    assert_eq!(visible, vec![first, middle[0], middle[1]]);
}

#[test]
fn the_group_needs_frames_until_the_last_card_leaves() {
    let (mut group, _id, _now) = succeeded_group(false);
    assert!(group.needs_frames());
    group.clear();
    assert!(!group.needs_frames());
}
