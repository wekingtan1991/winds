//! Experience-layer probe: wall-clock samples and the trace of the real
//! product window (ADR-0006 experience layer).
//!
//! The frame-timing probe (`mod.rs`) drives a synthetic list; this recorder
//! stamps what the real `ProductPage` does on its paged code path, so the
//! first-window render, folder switches and page fills are measured as the
//! user waits for them. Serialization never writes paths, command lines,
//! credentials or file contents.

use std::cell::RefCell;
use std::time::{Duration, Instant};

use serde_json::{Value, json};

/// Wall-clock kind: the window's first page, from the product's start to the
/// frame that shows it.
pub const FIRST_WINDOW: &str = "firstWindow";
/// Wall-clock kind: a folder switch, from the navigation to the frame that
/// shows the new location's first page.
pub const SWITCH: &str = "switch";
/// Wall-clock kind: a page fill, from the page request to the frame that
/// shows the requested rows.
pub const PAGE_FILL: &str = "pageFill";

/// One full scroll swing of the scenario takes this long.
pub(crate) const SCROLL_PERIOD: Duration = Duration::from_secs(5);

/// Durations of the calibration and scenario phases, both counted from the
/// moment the first page is applied.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Timeline {
    pub calibration: Duration,
    pub scenario: Duration,
}

/// Scroll position `into` the scenario: the middle of the list, swinging
/// `amplitude_px` up and down on a sine, as the synthetic probe drives its list.
pub(crate) fn scroll_position(
    into: Duration,
    content_height: f32,
    list_height: f32,
    amplitude_px: f32,
) -> f32 {
    let max_scroll = (content_height - list_height).max(0.0);
    let angle = into.as_secs_f32() / SCROLL_PERIOD.as_secs_f32() * std::f32::consts::TAU;
    (max_scroll / 2.0 + amplitude_px * angle.sin()).clamp(0.0, max_scroll)
}

/// One wall-clock sample: a wait from `start` to the submission of the frame
/// that shows its result, both in nanoseconds since the probe's origin.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct WallSample {
    /// One of [`WALL_KINDS`].
    pub kind: &'static str,
    /// When the wait began: the navigation for `firstWindow` and `switch`,
    /// the page request for `pageFill`.
    pub start: u64,
    /// When the frame showing the result was submitted.
    pub end: u64,
}

/// Wall-clock recorder shared between the product page and the probe driver.
///
/// The page opens a wait when it navigates or requests a page and stamps the
/// moment a page result is applied ([`Self::mark_ready`]); the driver closes
/// the wait at the submission of the first frame *built* after that moment.
/// A frame built before the result was applied still shows the old content
/// even when its submission lands later, so the driver pairs every
/// presentation with the latest unpaired draw and a wait only closes when its
/// paired draw started at or after the ready moment. Nothing here knows about
/// the probe timeline: it only stamps the product code path.
#[derive(Debug, Default)]
pub struct ExperienceRecorder {
    /// Origin every sample is relative to; fixed on the first [`Self::begin`].
    origin: RefCell<Option<Instant>>,
    /// The waits awaiting their result and its showing frame.
    pending: RefCell<Vec<PendingWait>>,
    /// Finished wall-clock samples in time order.
    samples: RefCell<Vec<WallSample>>,
}

/// A wait the product page owes a wall-clock sample for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct PendingWait {
    kind: &'static str,
    /// When the wait began, relative to the origin.
    start: u64,
    /// When the waited-for result was applied, relative to the origin; unset
    /// until the page applies it. No submission closes the wait before this.
    ready: Option<u64>,
}

impl ExperienceRecorder {
    /// Creates a recorder whose samples count from `origin`, so a wait opened
    /// later still measures from the moment the product started.
    pub fn from_origin(origin: Instant) -> Self {
        Self {
            origin: RefCell::new(Some(origin)),
            ..Self::default()
        }
    }

    /// Nanoseconds since the origin on the recorder's own clock; the driver
    /// stamps submissions with it so every sample shares one origin.
    pub fn at(&self, instant: Instant) -> u64 {
        Self::now(*self.origin.borrow(), instant)
    }

    /// Nanoseconds since the origin; zero before it is fixed.
    fn now(origin: Option<Instant>, at: Instant) -> u64 {
        origin.map_or(0, |origin| {
            at.saturating_duration_since(origin).as_nanos() as u64
        })
    }

    /// Opens a wait of `kind`, superseding an open one of the same kind only
    /// while it has no result yet: a failed request that never shows anything
    /// is replaced by the next one, but a wait whose result was already
    /// applied keeps sampling until its showing frame is submitted — fast
    /// scrolling opens the next fill before the previous one closed.
    pub fn begin(&self, kind: &'static str) {
        let mut origin = self.origin.borrow_mut();
        let started_at = *origin.get_or_insert_with(Instant::now);
        let start = Self::now(Some(started_at), Instant::now());
        let mut pending = self.pending.borrow_mut();
        pending.retain(|wait| !(wait.kind == kind && wait.ready.is_none()));
        pending.push(PendingWait {
            kind,
            start,
            ready: None,
        });
    }

    /// Stamps the moment a page result was applied on every open wait that
    /// has none yet: each of them waits for the result that is on screen from
    /// the next built frame. An already-stamped wait keeps its own moment —
    /// the result it waited for is the one that showed.
    pub fn mark_ready(&self) {
        let ready = Self::now(*self.origin.borrow(), Instant::now());
        for wait in self.pending.borrow_mut().iter_mut() {
            if wait.ready.is_none() {
                wait.ready = Some(ready);
            }
        }
    }

    /// Drops open waits of `kind` without sampling: the navigation to a new
    /// location supersedes an outstanding page fill whose rows never show.
    pub fn cancel(&self, kind: &'static str) {
        self.pending.borrow_mut().retain(|wait| wait.kind != kind);
    }

    /// Closes every open, ready wait whose showing frame is the one built at
    /// `draw_start`: the driver pairs each presentation with the latest
    /// unpaired draw, so `draw_start` is when the presented frame was built.
    /// A frame built before the result was applied cannot close a wait,
    /// whatever its submission time. A presentation without a paired draw
    /// closes nothing.
    pub fn frame_submitted(&self, draw_start: Option<u64>, present_start: u64) {
        let Some(draw_start) = draw_start else {
            return;
        };
        let pending = std::mem::take(&mut *self.pending.borrow_mut());
        let mut still_open = Vec::new();
        for wait in pending {
            let Some(ready) = wait.ready else {
                still_open.push(wait);
                continue;
            };
            if draw_start >= ready && present_start >= wait.start {
                self.samples.borrow_mut().push(WallSample {
                    kind: wait.kind,
                    start: wait.start,
                    end: present_start,
                });
            } else {
                still_open.push(wait);
            }
        }
        *self.pending.borrow_mut() = still_open;
    }

    /// Finished samples in time order.
    pub fn samples(&self) -> Vec<WallSample> {
        self.samples.borrow().clone()
    }
}

/// Wall-clock samples as the trace's `wallClock` array: every sample is a
/// duration, so the array never depends on which origin the frame stamps use.
pub(crate) fn wall_clock_json(samples: &[WallSample]) -> Value {
    json!(
        samples
            .iter()
            .map(|sample| json!({
                "kind": sample.kind,
                "ns": sample.end.saturating_sub(sample.start),
            }))
            .collect::<Vec<_>>()
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_wait_without_a_ready_stamp_stays_open() {
        let recorder = ExperienceRecorder::from_origin(Instant::now());
        recorder.begin(FIRST_WINDOW);
        let later = recorder.at(Instant::now());
        // A submission before any result was applied cannot be showing one.
        recorder.frame_submitted(Some(later), later);
        assert!(recorder.samples().is_empty());
    }

    #[test]
    fn the_first_built_after_ready_submission_closes_the_wait() {
        let recorder = ExperienceRecorder::from_origin(Instant::now());
        recorder.begin(SWITCH);
        let before = recorder.at(Instant::now());
        // The loading frame was built before the result: whatever its
        // submission time, it cannot close the switch's wait.
        recorder.frame_submitted(Some(before), before);
        assert!(recorder.samples().is_empty());
        recorder.mark_ready();
        let ready = recorder.at(Instant::now());
        let draw_start = ready + 1_000_000;
        let shown = draw_start + 8_000_000;
        recorder.frame_submitted(Some(draw_start), shown);
        let samples = recorder.samples();
        assert_eq!(samples.len(), 1);
        assert_eq!(
            (samples[0].kind, samples[0].end),
            (SWITCH, shown),
            "the sample ends at the showing frame's submission"
        );
        assert!(samples[0].end >= samples[0].start);
        // A later submission without an open wait is not a sample.
        recorder.frame_submitted(Some(shown + 1), shown + 2);
        assert_eq!(recorder.samples().len(), 1);
    }

    #[test]
    fn a_presentation_without_a_paired_draw_closes_nothing() {
        let recorder = ExperienceRecorder::from_origin(Instant::now());
        recorder.begin(PAGE_FILL);
        recorder.mark_ready();
        recorder.frame_submitted(None, recorder.at(Instant::now()));
        assert!(recorder.samples().is_empty());
    }

    #[test]
    fn a_presentation_of_a_frame_built_before_ready_never_closes() {
        let recorder = ExperienceRecorder::from_origin(Instant::now());
        recorder.begin(PAGE_FILL);
        let stale_draw = recorder.at(Instant::now());
        recorder.mark_ready();
        let ready = recorder.at(Instant::now());
        assert!(stale_draw < ready);
        // The stale frame's submission lands after the result was applied,
        // but the frame itself was built before: it shows the old content.
        recorder.frame_submitted(Some(stale_draw), ready + 5_000_000);
        assert!(recorder.samples().is_empty());
        let result_draw = ready + 1_000_000;
        recorder.frame_submitted(Some(result_draw), result_draw + 8_000_000);
        assert_eq!(recorder.samples().len(), 1);
    }

    #[test]
    fn an_unready_wait_is_superseded_and_a_ready_one_keeps_sampling() {
        let recorder = ExperienceRecorder::from_origin(Instant::now());
        recorder.begin(SWITCH);
        recorder.begin(SWITCH);
        recorder.begin(PAGE_FILL);
        recorder.mark_ready();
        let draw_start = recorder.at(Instant::now());
        recorder.frame_submitted(Some(draw_start), draw_start + 4_000_000);
        let samples = recorder.samples();
        assert_eq!(samples.len(), 2, "the first switch was superseded");
        assert_eq!(
            samples.iter().map(|sample| sample.kind).collect::<Vec<_>>(),
            [SWITCH, PAGE_FILL]
        );
    }

    #[test]
    fn a_ready_wait_survives_the_next_begin_and_keeps_its_own_ready_moment() {
        let recorder = ExperienceRecorder::from_origin(Instant::now());
        recorder.begin(SWITCH);
        recorder.mark_ready();
        let first_ready = recorder.at(Instant::now());
        // Fast scrolling: the next fill opens while the previous one has a
        // result on screen but no submitted frame yet.
        recorder.begin(PAGE_FILL);
        recorder.mark_ready();
        let second_ready = recorder.at(Instant::now());
        assert!(first_ready < second_ready);
        // A frame built between the two applies shows the first result only.
        let draw_between = (first_ready + second_ready) / 2;
        recorder.frame_submitted(Some(draw_between), draw_between + 4_000_000);
        let samples = recorder.samples();
        assert_eq!(samples.len(), 1);
        assert_eq!(samples[0].kind, SWITCH, "the fill waits for its own result");
        // The next built frame shows the fill's result and closes it.
        recorder.frame_submitted(Some(second_ready + 1), second_ready + 9_000_000);
        let samples = recorder.samples();
        assert_eq!(samples.len(), 2);
        assert_eq!(samples[1].kind, PAGE_FILL);
    }

    #[test]
    fn cancel_drops_open_waits_without_sampling() {
        let recorder = ExperienceRecorder::from_origin(Instant::now());
        recorder.begin(PAGE_FILL);
        recorder.cancel(PAGE_FILL);
        recorder.begin(SWITCH);
        recorder.mark_ready();
        let draw_start = recorder.at(Instant::now());
        recorder.frame_submitted(Some(draw_start), draw_start + 4_000_000);
        let samples = recorder.samples();
        assert_eq!(samples.len(), 1);
        assert_eq!(samples[0].kind, SWITCH);
    }

    #[test]
    fn a_submission_without_an_open_wait_is_not_a_sample() {
        let recorder = ExperienceRecorder::from_origin(Instant::now());
        recorder.frame_submitted(Some(1), 1);
        assert!(recorder.samples().is_empty());
    }

    #[test]
    fn wall_clock_json_carries_every_sample_as_plain_durations() {
        let samples = [
            WallSample {
                kind: FIRST_WINDOW,
                start: 0,
                end: 1_000_000,
            },
            WallSample {
                kind: PAGE_FILL,
                start: 2_000_000,
                end: 2_500_000,
            },
        ];
        let value = wall_clock_json(&samples);
        assert_eq!(value[0]["kind"], "firstWindow");
        assert_eq!(value[1]["ns"], 500_000);
        let text = serde_json::to_string(&value).expect("serialize");
        assert_eq!(
            text,
            r#"[{"kind":"firstWindow","ns":1000000},{"kind":"pageFill","ns":500000}]"#
        );
    }
}
