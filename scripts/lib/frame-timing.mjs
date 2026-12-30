// Frame-timing engine for probe traces: the method of ADR-0006
// (docs/adr/0006-performance-methodology.md).
//
// A trace holds nothing but raw profiler timestamps. The calibrated refresh
// period, the per-frame metrics and every verdict are computed here, so a
// different definition can be evaluated later from the same trace. Nothing in
// here knows about windows or paths: callers pass parsed traces and label runs.
//
// The experience probe's trace (`winds-experience-timing`) is judged by the
// same engine: identical calibration, scenario metrics and validity checks,
// plus wall-clock summaries and the page-fill tail criterion.
//
// Covered by scripts/selftest.mjs.

export const TRACE_KIND = 'winds-frame-timing';
/** Trace kind of the experience probe, judged beside the synthetic one. */
export const EXPERIENCE_TRACE_KIND = 'winds-experience-timing';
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
  if (!ALL_CRITERIA.includes(criterion)) {
    throw new Error(`unknown criterion ${JSON.stringify(criterion)}; expected one of ${ALL_CRITERIA.join(', ')}`);
  }
  return criterion;
}

/**
 * Wall-clock kinds the experience probe stamps on the product code path
 * (`experience.rs`): the first window from process entry, a folder switch
 * from the navigation, a page fill from the page request — each until the
 * frame that shows the result is submitted.
 */
export const WALL_KINDS = Object.freeze(['firstWindow', 'switch', 'pageFill']);

/**
 * The wall-clock criteria a verdict can be reached on. Only the page-fill
 * tail has a budget; `firstWindow` and `switch` are report-only until a
 * budget is decided with real numbers, and are still recorded on every run.
 */
export const WALL_CRITERIA = Object.freeze(['pageFill']);

/** Every criterion `assertCriterion` and `judgeRuns` accept. */
export const ALL_CRITERIA = Object.freeze([...CRITERIA, ...WALL_CRITERIA]);

/**
 * Page-fill tail budget, from the page request to the frame that shows the
 * tail rows (2026-12-29 decision, recorded in ADR-0006). The same discipline
 * as every threshold here: changing it is a recorded decision, not a tweak.
 */
export const PAGE_FILL_TAIL_NS = 200_000_000;

/**
 * Page fills a session must show before its p95 means anything. Fills are
 * sparse events — a fixture yields one per first-time page crossing, unlike
 * the hundreds of frames a scenario shows — so this floor is far below the
 * per-frame minimum. A session with no fill at all cannot judge.
 */
export const MIN_PAGE_FILL_SAMPLES = 1;

/** Parses trace text and checks it is a probe trace this engine knows. */
export function parseTrace(text) {
  let trace;
  try {
    trace = JSON.parse(text);
  } catch (error) {
    throw new Error(`trace is not valid json: ${error.message}`);
  }
  if (
    (trace?.kind !== TRACE_KIND && trace?.kind !== EXPERIENCE_TRACE_KIND) ||
    trace?.format !== TRACE_FORMAT
  ) {
    throw new Error(`not a ${TRACE_KIND} or ${EXPERIENCE_TRACE_KIND} trace of format ${TRACE_FORMAT}`);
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

/** Per-kind count, mean and percentiles of a trace's wall-clock samples. */
export function wallClockSummary(trace) {
  const samples = Array.isArray(trace.wallClock) ? trace.wallClock : [];
  const kinds = {};
  for (const kind of WALL_KINDS) {
    kinds[kind] = summarize(samples.filter((sample) => sample?.kind === kind).map((sample) => sample.ns));
  }
  return kinds;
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

/**
 * Every metric of the scenario phase. `refreshNs` is the calibrated period the
 * late and dropped counts are measured against.
 */
export function measureScenario(frames, trace, refreshNs) {
  const scenarioFrames = frames.filter((frame) => frame.draw && phaseAt(trace.timeline, frameStart(frame.draw)) === 'scenario');
  const frameWork = [];
  const drawDuration = [];
  const dirtyToPresent = [];
  const presentInterval = [];
  let lateFrames = 0;
  let droppedIntervals = 0;
  let withoutPresent = 0;
  const missedRefreshes = { none: 0, one: 0, twoOrMore: 0 };
  let previousEnd = null;
  for (const { draw, present } of scenarioFrames) {
    drawDuration.push(draw.end - draw.start);
    if (!present) {
      withoutPresent += 1;
      previousEnd = null;
      continue;
    }
    if (draw.signal !== null && draw.signal !== undefined) {
      const work = present.start - Math.max(draw.signal, draw.dirty ?? draw.signal);
      frameWork.push(work);
      if (work > refreshNs) lateFrames += 1;
      const missed = Math.max(0, Math.ceil(work / refreshNs) - 1);
      if (missed === 0) missedRefreshes.none += 1;
      else if (missed === 1) missedRefreshes.one += 1;
      else missedRefreshes.twoOrMore += 1;
    }
    if (draw.dirty !== null && draw.dirty !== undefined) {
      dirtyToPresent.push(present.end - draw.dirty);
    }
    if (previousEnd !== null) {
      const interval = present.end - previousEnd;
      presentInterval.push(interval);
      if (interval > DROPPED_FACTOR * refreshNs) droppedIntervals += 1;
    }
    previousEnd = present.end;
  }
  const presented = scenarioFrames.length - withoutPresent;
  return {
    frames: scenarioFrames.length,
    presented,
    withoutPresent,
    framesPerSecond: Math.round((presented / (trace.timeline.scenarioNs / 1e9)) * 10) / 10,
    metrics: {
      frameWork: summarize(frameWork),
      drawDuration: summarize(drawDuration),
      dirtyToPresent: summarize(dirtyToPresent),
      presentInterval: summarize(presentInterval),
    },
    lateFrames,
    missedRefreshes,
    droppedIntervals,
  };
}

/**
 * Whether the run measured what it claims. A probe window that was hidden or
 * took focus invalidates the run; oddities that only qualify it are warnings.
 */
export function checkValidity(trace, frames) {
  const { timeline } = trace;
  const start = timeline.warmupNs;
  const end = start + timeline.calibrationNs + timeline.scenarioNs;
  const renders = trace.samples.filter((sample) => sample.at >= start && sample.at < end);
  const hiddenRenders = renders.filter((sample) => sample.visible === false).length;
  const activeRenders = renders.filter((sample) => sample.active === true).length;
  const problems = [];
  const warnings = [];
  if (!renders.length) problems.push('no renders during calibration or scenario');
  if (hiddenRenders) problems.push(`the window was not visible for ${hiddenRenders} of ${renders.length} renders`);
  if (activeRenders) problems.push(`the window was active for ${activeRenders} renders; the probe must never take focus`);
  const unpresented = frames.filter((frame) => frame.draw && !frame.present).length;
  if (unpresented > 2) warnings.push(`${unpresented} drawn frames were never presented`);
  const unpaired = frames.filter((frame) => !frame.draw).length;
  if (unpaired) warnings.push(`${unpaired} presentations without a drawn frame`);
  if (trace.environment?.reduceMotion) warnings.push('the OS asked for reduced motion; the probe animates regardless');
  if (trace.environment?.thermalState && trace.environment.thermalState !== 'Nominal') {
    warnings.push(`thermal state ${trace.environment.thermalState}`);
  }
  if (trace.build?.debugAssertions) warnings.push('dev build: debug assertions on');
  return { ok: problems.length === 0, problems, warnings, renders: renders.length, hiddenRenders, activeRenders };
}

/** Analyzes one trace. `label` names the run in reports; it must not be a path. */
export function analyzeTrace(trace, label = 'run') {
  const frames = pairFrames(trace);
  const calibration = calibrate(frames, trace);
  const limitNs = calibration.refreshNs + TOLERANCE_NS;
  const scenario = measureScenario(frames, trace, calibration.refreshNs);
  const validity = checkValidity(trace, frames);
  const verdicts = {};
  for (const criterion of CRITERIA) {
    const metric = scenario.metrics[criterion];
    if (!validity.ok || metric.samples < MIN_METRIC_SAMPLES) verdicts[criterion] = 'MEASURE-FAIL';
    else verdicts[criterion] = metric.p95Ns <= limitNs ? 'PASS' : 'FAIL';
  }
  // Every run reports a page-fill verdict: a synthetic frame-timing trace
  // carries no wall clock, so it measured no fills and cannot judge.
  const wallClock = wallClockSummary(trace);
  const pageFill = wallClock.pageFill;
  if (!validity.ok || pageFill.samples < MIN_PAGE_FILL_SAMPLES) verdicts.pageFill = 'MEASURE-FAIL';
  else verdicts.pageFill = pageFill.p95Ns <= PAGE_FILL_TAIL_NS ? 'PASS' : 'FAIL';
  return {
    label,
    trace: {
      testId: trace.testId ?? null,
      build: trace.build ?? null,
      fixture: trace.fixture ?? null,
      window: trace.window ?? null,
      tokens: trace.tokens ?? null,
      environment: trace.environment ?? null,
      timeline: trace.timeline,
    },
    calibration,
    limitNs,
    scenario,
    validity,
    verdicts,
    // Only an experience trace carries wall-clock samples worth reporting.
    ...(trace.kind === EXPERIENCE_TRACE_KIND ? { wallClock } : {}),
  };
}

/**
 * The verdict of consecutive runs under one criterion (ADR-0006: three in a
 * row). A run that could not measure makes the whole result MEASURE-FAIL.
 */
export function judgeRuns(reports, criterion, required = 3) {
  assertCriterion(criterion);
  if (!Number.isInteger(required) || required < 1) throw new Error(`required runs must be a positive integer, got ${required}`);
  if (reports.length < required) {
    return { verdict: 'INCOMPLETE', reason: `need ${required} runs, got ${reports.length}` };
  }
  const last = reports.slice(-required).map((report) => report.verdicts[criterion]);
  if (last.some((verdict) => verdict === undefined)) {
    throw new Error(`a run has no ${criterion} verdict; judge reports from analyzeTrace`);
  }
  if (last.every((verdict) => verdict === 'PASS')) {
    return { verdict: 'PASS', reason: `the last ${required} runs passed under ${criterion}` };
  }
  if (last.includes('MEASURE-FAIL')) {
    return { verdict: 'MEASURE-FAIL', reason: `the last ${required} runs under ${criterion}: ${last.join(', ')}` };
  }
  return { verdict: 'FAIL', reason: `the last ${required} runs under ${criterion}: ${last.join(', ')}` };
}
