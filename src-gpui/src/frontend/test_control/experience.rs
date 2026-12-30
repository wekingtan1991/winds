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
const SCROLL_PERIOD: Duration = Duration::from_secs(5);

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
/// The page opens a wait when it navigates or requests a page and applies the
/// result; the driver closes the wait at the next frame submission. Nothing
/// here knows about the probe timeline: it only stamps the product code path.
#[derive(Debug, Default)]
pub struct ExperienceRecorder {
    /// Origin every sample is relative to; fixed on the first [`Self::begin`].
    origin: RefCell<Option<Instant>>,
    /// The wait the next frame submission closes.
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

    /// Opens a wait of `kind`; the next frame submission closes it.
    pub fn begin(&self, kind: &'static str) {
        let mut origin = self.origin.borrow_mut();
        let started_at = *origin.get_or_insert_with(Instant::now);
        let start = Self::now(Some(started_at), Instant::now());
        self.pending.borrow_mut().push(PendingWait { kind, start });
    }

    /// Closes every open wait at `present_start`, the submission of the frame
    /// that shows their result. A submission that predates a wait cannot be
    /// the one showing it: the page opens its waits on a deferred tick, after
    /// the frame whose presentation is collected next.
    pub fn frame_submitted(&self, present_start: u64) {
        let pending = std::mem::take(&mut *self.pending.borrow_mut());
        let mut still_open = Vec::new();
        for wait in pending {
            if present_start >= wait.start {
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
    fn waits_open_on_begin_and_close_at_the_next_frame_submission() {
        let recorder = ExperienceRecorder::from_origin(Instant::now());
        recorder.begin(FIRST_WINDOW);
        let first_end = recorder.at(Instant::now());
        recorder.frame_submitted(first_end);
        recorder.begin(PAGE_FILL);
        recorder.begin(SWITCH);
        let later = recorder.at(Instant::now());
        recorder.frame_submitted(later);
        let samples = recorder.samples();
        assert_eq!(samples.len(), 3);
        assert_eq!(samples[0].kind, "firstWindow");
        assert_eq!(samples[0].end, first_end);
        assert_eq!(samples[1].kind, "pageFill");
        assert_eq!(samples[2].kind, "switch");
        assert_eq!((samples[1].end, samples[2].end), (later, later));
        assert!(
            samples[0].start <= samples[1].start,
            "samples keep time order"
        );
        // A submission without an open wait is not a sample.
        recorder.frame_submitted(first_end + 1);
        assert_eq!(recorder.samples().len(), 3);
    }

    #[test]
    fn a_submission_without_an_open_wait_is_not_a_sample() {
        let recorder = ExperienceRecorder::from_origin(Instant::now());
        recorder.frame_submitted(1);
        assert!(recorder.samples().is_empty());
    }

    #[test]
    fn a_submission_that_predates_a_wait_leaves_it_open() {
        let recorder = ExperienceRecorder::from_origin(Instant::now());
        let opened = recorder.at(Instant::now());
        recorder.begin(SWITCH);
        // The presentation collected next belongs to the frame before the
        // switch was stamped; it must not close the switch's wait.
        recorder.frame_submitted(opened);
        assert!(recorder.samples().is_empty());
        let shown = opened + 12_000_000;
        recorder.frame_submitted(shown);
        let samples = recorder.samples();
        assert_eq!(samples.len(), 1);
        assert_eq!((samples[0].kind, samples[0].end), (SWITCH, shown));
        assert!(samples[0].end >= samples[0].start);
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
