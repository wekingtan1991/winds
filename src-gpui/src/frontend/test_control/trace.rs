//! Frame-timing probe timeline, scenario drive math and trace serialization.
//!
//! Probe view, render loop and file output belong to WND-17. Serialization
//! never writes paths, command lines, credentials or file contents.

use std::cell::Cell;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::{Duration, Instant};

use gpui_kit::{App, FrameTiming, PresentTiming, Window};
use serde_json::{Value, json};

/// Trace kind accepted by `scripts/lib/frame-timing.mjs`.
pub(crate) const TRACE_KIND: &str = "winds-frame-timing";
/// Trace format version accepted by `scripts/lib/frame-timing.mjs`.
pub(crate) const TRACE_FORMAT: u32 = 1;
/// One full scroll swing of the scenario takes this long.
pub(crate) const SCROLL_PERIOD: Duration = Duration::from_secs(5);
/// The scroll position swings this far around the middle of the list.
pub(crate) const SCROLL_AMPLITUDE_PX: f32 = 1500.0;
/// The selection moves to another visible row this often.
pub(crate) const SELECTION_PERIOD: Duration = Duration::from_millis(400);

/// What the probe does at a moment of its timeline.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Phase {
    Warmup,
    Calibration,
    Scenario,
    Done,
}

/// Durations of the warmup, calibration and scenario phases.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Timeline {
    pub warmup: Duration,
    pub calibration: Duration,
    pub scenario: Duration,
}

impl Timeline {
    /// The phase containing `elapsed` since the probe started.
    pub(crate) fn phase_at(&self, elapsed: Duration) -> Phase {
        if elapsed < self.warmup {
            Phase::Warmup
        } else if elapsed < self.warmup + self.calibration {
            Phase::Calibration
        } else if elapsed < self.warmup + self.calibration + self.scenario {
            Phase::Scenario
        } else {
            Phase::Done
        }
    }

    /// Time spent in the scenario phase, clamped at zero before it starts.
    pub(crate) fn scenario_elapsed(&self, elapsed: Duration) -> Duration {
        elapsed.saturating_sub(self.warmup + self.calibration)
    }
}

/// Scroll position of the scenario `into` the phase: the middle of the list,
/// swinging `SCROLL_AMPLITUDE_PX` up and down on a sine.
pub(crate) fn scroll_position(into: Duration, content_height: f32, list_height: f32) -> f32 {
    let max_scroll = (content_height - list_height).max(0.0);
    let angle = into.as_secs_f32() / SCROLL_PERIOD.as_secs_f32() * std::f32::consts::TAU;
    (max_scroll / 2.0 + SCROLL_AMPLITUDE_PX * angle.sin()).clamp(0.0, max_scroll)
}

/// Which selection move the scenario is on; one every `SELECTION_PERIOD`.
pub(crate) fn selection_step(into: Duration) -> u64 {
    (into.as_secs_f64() / SELECTION_PERIOD.as_secs_f64()) as u64
}

/// Triangle wave 0 -> 1 -> 0 over twice the `motion_fast` token.
pub(crate) fn pulse(into: Duration, motion_fast: Duration) -> f32 {
    if motion_fast.is_zero() {
        return 1.0;
    }
    let phase = (into.as_secs_f32() / (motion_fast * 2).as_secs_f32()).fract();
    (1.0 - (2.0 * phase - 1.0).abs()).clamp(0.0, 1.0)
}

/// One `Window::draw`, timestamps relative to the probe's start in nanoseconds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct DrawRecord {
    pub start: u64,
    pub end: u64,
    pub dirty: Option<u64>,
    pub signal: Option<u64>,
    pub invalidations: u64,
    pub refresh: Option<u64>,
    /// Request-layout, prepaint and paint durations.
    pub phases: [u64; 3],
}

impl DrawRecord {
    /// Captures one GPUI frame timing relative to `started_at`.
    pub(crate) fn capture(timing: &FrameTiming, started_at: Instant) -> Self {
        let ns = |at: Instant| at.saturating_duration_since(started_at).as_nanos() as u64;
        Self {
            start: ns(timing.draw_start),
            end: ns(timing.draw_end),
            dirty: timing.dirty_at.map(ns),
            signal: timing.signal_at.map(ns),
            invalidations: timing.invalidations,
            refresh: timing
                .refresh_interval
                .map(|interval| interval.as_nanos() as u64),
            phases: [
                timing.phases.request_layout.as_nanos() as u64,
                timing.phases.prepaint.as_nanos() as u64,
                timing.phases.paint.as_nanos() as u64,
            ],
        }
    }
}

/// One platform presentation, timestamps relative to the probe's start.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct PresentRecord {
    pub start: u64,
    pub end: u64,
}

impl PresentRecord {
    /// Captures one GPUI presentation timing relative to `started_at`.
    pub(crate) fn capture(timing: &PresentTiming, started_at: Instant) -> Self {
        let ns = |at: Instant| at.saturating_duration_since(started_at).as_nanos() as u64;
        Self {
            start: ns(timing.present_start),
            end: ns(timing.present_end),
        }
    }
}

/// Visibility and activation of the window at one render.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct VisibilitySample {
    pub at: u64,
    pub visible: bool,
    pub active: bool,
}

/// Platform facts the measurement depends on, sampled when the window opens.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Environment {
    pub refresh_ns: Option<u64>,
    pub scale_factor: f32,
    pub reduce_motion: bool,
    pub power_mode: String,
    pub thermal_state: String,
}

impl Environment {
    /// Captures platform facts from the probe window and application.
    pub(crate) fn capture(window: &Window, cx: &App) -> Self {
        Self {
            refresh_ns: window
                .refresh_interval(cx)
                .map(|interval| interval.as_nanos() as u64),
            scale_factor: window.scale_factor(),
            reduce_motion: cx.reduce_motion(),
            power_mode: format!("{:?}", cx.power_mode()),
            thermal_state: format!("{:?}", cx.thermal_state()),
        }
    }
}

/// Logical and physical size of the probe window and its list viewport.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Geometry {
    pub width: u32,
    pub height: u32,
    pub list_height: f32,
}

/// Where the trace goes and how the process should exit; the path is never serialized.
#[derive(Debug)]
pub(crate) struct Output {
    pub trace_out: PathBuf,
    pub exit_code: Cell<i32>,
}

/// Everything the probe knows before its window opens: timeline, fixture counts,
/// test identity, theme facts and output.
pub(crate) struct Setup {
    pub timeline: Timeline,
    pub test_id: String,
    pub profile: String,
    pub entries: usize,
    pub dirs: usize,
    pub font_ui: Option<String>,
    pub font_mono: Option<String>,
    pub motion_fast_ms: u64,
    pub motion_base_ms: u64,
    pub motion_enter_ms: u64,
    pub row_height: f32,
    pub output: Rc<Output>,
}

/// Assembles records, timeline, environment and geometry into a trace JSON
/// value accepted by `scripts/lib/frame-timing.mjs`.
pub(crate) fn trace_json(
    setup: &Setup,
    geometry: Geometry,
    environment: &Environment,
    draws: &[DrawRecord],
    presents: &[PresentRecord],
    samples: &[VisibilitySample],
) -> Value {
    json!({
        "format": TRACE_FORMAT,
        "kind": TRACE_KIND,
        "testId": setup.test_id,
        "build": { "debugAssertions": cfg!(debug_assertions) },
        "fixture": {
            "profile": setup.profile,
            "entries": setup.entries,
            "dirs": setup.dirs,
        },
        "window": {
            "width": geometry.width,
            "height": geometry.height,
            "scaleFactor": environment.scale_factor,
            "rowHeight": setup.row_height,
            "listHeight": geometry.list_height,
        },
        "tokens": {
            "fontUi": setup.font_ui,
            "fontMono": setup.font_mono,
            "motionFastMs": setup.motion_fast_ms,
            "motionBaseMs": setup.motion_base_ms,
            "motionEnterMs": setup.motion_enter_ms,
        },
        "scenario": {
            "scrollPeriodMs": SCROLL_PERIOD.as_millis() as u64,
            "scrollAmplitudePx": SCROLL_AMPLITUDE_PX,
            "selectionPeriodMs": SELECTION_PERIOD.as_millis() as u64,
            "animations": ["scroll", "selection", "rowEnter", "statusPulse"],
        },
        "environment": {
            "refreshIntervalNs": environment.refresh_ns,
            "reduceMotion": environment.reduce_motion,
            "powerMode": environment.power_mode,
            "thermalState": environment.thermal_state,
        },
        "timeline": {
            "warmupNs": setup.timeline.warmup.as_nanos() as u64,
            "calibrationNs": setup.timeline.calibration.as_nanos() as u64,
            "scenarioNs": setup.timeline.scenario.as_nanos() as u64,
        },
        "draws": draws.iter().map(|draw| json!({
            "start": draw.start,
            "end": draw.end,
            "dirty": draw.dirty,
            "signal": draw.signal,
            "invalidations": draw.invalidations,
            "refreshNs": draw.refresh,
            "phasesNs": draw.phases,
        })).collect::<Vec<_>>(),
        "presents": presents.iter().map(|present| json!({
            "start": present.start,
            "end": present.end,
        })).collect::<Vec<_>>(),
        "samples": samples.iter().map(|sample| json!({
            "at": sample.at,
            "visible": sample.visible,
            "active": sample.active,
        })).collect::<Vec<_>>(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn walks_the_timeline_in_order() {
        let s = Duration::from_secs;
        let timeline = Timeline {
            warmup: s(1),
            calibration: s(2),
            scenario: s(3),
        };
        let at = |ms| timeline.phase_at(Duration::from_millis(ms));
        assert_eq!(at(0), Phase::Warmup);
        assert_eq!(at(999), Phase::Warmup);
        assert_eq!(at(1000), Phase::Calibration);
        assert_eq!(at(2999), Phase::Calibration);
        assert_eq!(at(3000), Phase::Scenario);
        assert_eq!(at(5999), Phase::Scenario);
        assert_eq!(at(6000), Phase::Done);
        assert_eq!(timeline.scenario_elapsed(s(4)), s(1));
        assert_eq!(timeline.scenario_elapsed(Duration::ZERO), Duration::ZERO);
    }

    #[test]
    fn scenario_math_stays_in_bounds_and_follows_periods() {
        let (ms, s) = (Duration::from_millis, Duration::from_secs);
        let (content, list) = (500.0 * 36.0, 736.0);
        let max_scroll = content - list;
        for step in 0..100 {
            let position = scroll_position(ms(step * 50), content, list);
            assert!((0.0..=max_scroll).contains(&position));
        }
        assert_eq!(
            scroll_position(Duration::ZERO, content, list),
            max_scroll / 2.0
        );
        let quarter = scroll_position(SCROLL_PERIOD / 4, content, list);
        assert!((quarter - (max_scroll / 2.0 + SCROLL_AMPLITUDE_PX)).abs() < 1e-3);
        assert_eq!(scroll_position(s(1), 100.0, 736.0), 0.0);
        assert_eq!(selection_step(Duration::ZERO), 0);
        assert_eq!(selection_step(ms(399)), 0);
        assert_eq!(selection_step(ms(400)), 1);
        let fast = ms(120);
        assert!(pulse(Duration::ZERO, fast).abs() < 1e-6);
        assert!((pulse(fast, fast) - 1.0).abs() < 1e-6);
        assert!(pulse(fast * 2, fast).abs() < 1e-6);
        assert_eq!(pulse(s(1), Duration::ZERO), 1.0);
    }

    #[test]
    fn serializes_a_trace_the_frame_timing_parser_accepts() {
        let marker = "C:/secret/winds-secret-token-9f3a/trace.json";
        let setup = Setup {
            timeline: Timeline {
                warmup: Duration::from_secs(1),
                calibration: Duration::from_millis(2500),
                scenario: Duration::from_secs(10),
            },
            test_id: "winds-test-perf-1".to_owned(),
            profile: "typical-500".to_owned(),
            entries: 500,
            dirs: 75,
            font_ui: Some("Segoe UI".to_owned()),
            font_mono: None,
            motion_fast_ms: 120,
            motion_base_ms: 200,
            motion_enter_ms: 300,
            row_height: 36.0,
            output: Rc::new(Output {
                trace_out: PathBuf::from(marker),
                exit_code: Cell::new(0),
            }),
        };
        let environment = Environment {
            refresh_ns: Some(16_666_667),
            scale_factor: 1.0,
            reduce_motion: false,
            power_mode: "Balanced".to_owned(),
            thermal_state: "Nominal".to_owned(),
        };
        let geometry = Geometry {
            width: 1200,
            height: 800,
            list_height: 736.0,
        };
        let draws = [DrawRecord {
            start: 10,
            end: 30,
            dirty: Some(5),
            signal: Some(8),
            invalidations: 1,
            refresh: Some(16_666_667),
            phases: [1, 2, 3],
        }];
        let presents = [PresentRecord { start: 35, end: 45 }];
        let samples = [VisibilitySample {
            at: 12,
            visible: true,
            active: false,
        }];
        let trace = trace_json(&setup, geometry, &environment, &draws, &presents, &samples);
        assert_eq!(trace["kind"], TRACE_KIND);
        assert_eq!(trace["format"], TRACE_FORMAT);
        assert_eq!(trace["testId"], "winds-test-perf-1");
        assert_eq!(trace["fixture"]["entries"], 500);
        assert_eq!(trace["window"]["rowHeight"], 36.0);
        assert_eq!(trace["tokens"]["fontUi"], "Segoe UI");
        assert_eq!(trace["scenario"]["scrollPeriodMs"], 5000);
        assert_eq!(trace["environment"]["refreshIntervalNs"], 16_666_667);
        assert_eq!(trace["timeline"]["warmupNs"], 1_000_000_000u64);
        assert_eq!(trace["timeline"]["calibrationNs"], 2_500_000_000u64);
        assert_eq!(trace["timeline"]["scenarioNs"], 10_000_000_000u64);
        assert_eq!(trace["draws"][0]["phasesNs"], json!([1, 2, 3]));
        assert_eq!(trace["presents"][0]["end"], 45);
        assert_eq!(trace["samples"][0]["active"], false);
        let text = serde_json::to_string(&trace).expect("serialize trace");
        assert!(!text.contains(marker) && !text.contains("winds-secret-token-9f3a"));
    }
}
