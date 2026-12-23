// Frame-timing engine for probe traces: the method of ADR-0006
// (docs/adr/0006-performance-methodology.md).
//
// A trace holds nothing but raw profiler timestamps. The calibrated refresh
// period, the per-frame metrics and every verdict are computed here, so a
// different definition can be evaluated later from the same trace. Nothing in
// here knows about windows or paths: callers pass parsed traces and label runs.
//
// Covered by scripts/selftest.mjs.

export const TRACE_KIND = 'winds-frame-timing';
export const TRACE_FORMAT = 1;
/** How far a metric may exceed the calibrated refresh period (ADR-0006). */
export const TOLERANCE_NS = 1_000_000;
/** Refresh period assumed when the calibration cannot be trusted (ADR-0006). */
export const FALLBACK_REFRESH_NS = 16_666_667;
/** Static frames a calibration needs before it can be trusted. */
export const MIN_CALIBRATION_FRAMES = 60;
/** Samples a metric needs before its percentile means anything. */
export const MIN_METRIC_SAMPLES = 30;
/** Refresh periods outside 25 Hz .. 250 Hz are not a display. */
const PLAUSIBLE_PERIOD_NS = [4_000_000, 40_000_000];
/** Calibrated and platform-reported periods further apart than this disagree. */
const PLATFORM_MISMATCH = 0.1;
/** An interval this many times the period means a frame missed its refresh. */
export const DROPPED_FACTOR = 1.5;
/** A static scene dropping more frames than this share is not a calibration. */
const CALIBRATION_DROPPED_SHARE = 0.05;

/**
 * The definitions of "frame timing" a trace can be judged by. All are
 * computed over the frames of the scenario phase.
 *
 * - `frameWork`: frame signal or first invalidation, whichever is later, to
 *   the start of the platform submission. The main-thread time a frame takes;
 *   this is GPUI's own `FrameTiming::work`.
 * - `drawDuration`: inside `Window::draw` only.
 * - `dirtyToPresent`: first invalidation to the end of the platform submission;
 *   what a change makes the user wait.
 * - `presentInterval`: between the ends of two consecutive submissions, the
 *   literal frame interval. It also carries the wake-up jitter of the OS.
 */
export const CRITERIA = Object.freeze(['frameWork', 'drawDuration', 'dirtyToPresent', 'presentInterval']);

/** Throws unless `criterion` names one of `CRITERIA`. */
export function assertCriterion(criterion) {
  if (!CRITERIA.includes(criterion)) {
    throw new Error(`unknown criterion ${JSON.stringify(criterion)}; expected one of ${CRITERIA.join(', ')}`);
  }
  return criterion;
}

/** Parses trace text and checks it is a frame-timing trace this engine knows. */
export function parseTrace(text) {
  let trace;
  try {
    trace = JSON.parse(text);
  } catch (error) {
    throw new Error(`trace is not valid json: ${error.message}`);
  }
  if (trace?.kind !== TRACE_KIND || trace?.format !== TRACE_FORMAT) {
    throw new Error(`not a ${TRACE_KIND} trace of format ${TRACE_FORMAT}`);
  }
  for (const key of ['draws', 'presents', 'samples']) {
    if (!Array.isArray(trace[key])) throw new Error(`trace has no \`${key}\` array`);
  }
  if (!trace.timeline || !Number.isFinite(trace.timeline.warmupNs)) {
    throw new Error('trace has no timeline');
  }
  return trace;
}

/** Nearest-rank percentile of `values` at `q` (0..1); null when empty. */
export function percentile(values, q) {
  if (!values.length) return null;
  const sorted = [...values].sort((a, b) => a - b);
  const rank = Math.min(sorted.length, Math.max(1, Math.ceil(q * sorted.length)));
  return sorted[rank - 1];
}

/** Count, mean and nearest-rank percentiles of a list of durations in ns. */
export function summarize(values) {
  if (!values.length) {
    return { samples: 0, meanNs: null, p50Ns: null, p95Ns: null, p99Ns: null, maxNs: null };
  }
  const mean = values.reduce((sum, value) => sum + value, 0) / values.length;
  return {
    samples: values.length,
    meanNs: Math.round(mean),
    p50Ns: percentile(values, 0.5),
    p95Ns: percentile(values, 0.95),
    p99Ns: percentile(values, 0.99),
    maxNs: percentile(values, 1),
  };
}

/**
 * Pairs draws with presentations the way GPUI's profiler does: a presentation
 * belongs to the latest draw that has none yet. Frames keep time order.
 */
export function pairFrames(trace) {
  const events = [];
  for (const draw of trace.draws) events.push({ at: draw.end, draw });
  for (const present of trace.presents) events.push({ at: present.end, present });
  events.sort((a, b) => a.at - b.at);
  const frames = [];
  let pending = null;
  for (const event of events) {
    if (event.draw) {
      if (pending) frames.push({ draw: pending, present: null });
      pending = event.draw;
    } else if (pending) {
      frames.push({ draw: pending, present: event.present });
      pending = null;
    } else {
      frames.push({ draw: null, present: event.present });
    }
  }
  if (pending) frames.push({ draw: pending, present: null });
  return frames;
}

/** The phase of the probe timeline that contains `atNs`. */
export function phaseAt(timeline, atNs) {
  const calibrationEnd = timeline.warmupNs + timeline.calibrationNs;
  const scenarioEnd = calibrationEnd + timeline.scenarioNs;
  if (atNs < timeline.warmupNs) return 'warmup';
  if (atNs < calibrationEnd) return 'calibration';
  if (atNs < scenarioEnd) return 'scenario';
  return 'done';
}

/** When a frame's work began: its signal, else its first invalidation, else its draw. */
function frameStart(draw) {
  return draw.signal ?? draw.dirty ?? draw.start;
}

/**
 * Calibrates the refresh period from the static phase: the mean interval
 * between the ends of consecutive presentations. A calibration is trusted only
 * when enough frames were presented, none were dropped and the platform's
 * report agrees; otherwise 60 Hz is assumed and the reasons recorded.
 */
export function calibrate(frames, trace) {
  const staticFrames = frames.filter(
    (frame) => frame.draw && frame.present && phaseAt(trace.timeline, frameStart(frame.draw)) === 'calibration'
  );
  const ends = staticFrames.map((frame) => frame.present.end);
  const intervals = ends.slice(1).map((end, index) => end - ends[index]);
  const measuredNs = intervals.length ? Math.round((ends[ends.length - 1] - ends[0]) / intervals.length) : null;
  const platformNs = trace.environment?.refreshIntervalNs ?? null;
  const dropped = measuredNs === null ? 0 : intervals.filter((value) => value > DROPPED_FACTOR * measuredNs).length;
  const droppedShare = intervals.length ? dropped / intervals.length : 0;

  const reasons = [];
  let trusted = true;
  if (staticFrames.length < MIN_CALIBRATION_FRAMES) {
    trusted = false;
    reasons.push(`only ${staticFrames.length} static frames presented, need ${MIN_CALIBRATION_FRAMES}`);
  }
  if (measuredNs === null || measuredNs < PLAUSIBLE_PERIOD_NS[0] || measuredNs > PLAUSIBLE_PERIOD_NS[1]) {
    trusted = false;
    reasons.push(`measured period of ${measuredNs} ns is not a display refresh period`);
  } else {
    if (droppedShare > CALIBRATION_DROPPED_SHARE) {
      trusted = false;
      reasons.push(`the static scene dropped ${(droppedShare * 100).toFixed(1)}% of its frames`);
    }
    if (platformNs !== null && Math.abs(measuredNs - platformNs) > PLATFORM_MISMATCH * platformNs) {
      trusted = false;
      reasons.push(`measured period of ${measuredNs} ns disagrees with the platform report of ${platformNs} ns`);
    }
  }

  const refreshNs = trusted ? measuredNs : FALLBACK_REFRESH_NS;
  return {
    method: trusted ? 'static-scene' : 'fallback-60hz',
    trusted,
    reasons,
    refreshNs,
    hz: Math.round(1e9 / refreshNs),
    frames: staticFrames.length,
    measuredNs,
    platformNs,
    interval: summarize(intervals),
    dropped,
    droppedShare,
  };
}
