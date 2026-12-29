// Verdict logic for the regression and architecture layers of ADR-0006
// (docs/adr/0006-performance-methodology.md).
//
// The layer thresholds live here and nowhere else. Changing one is a recorded
// decision: it requires a user-approved revision of ADR-0006, never a constant
// tweak to pass a check.
//
// Regression layer: a rolling baseline holds the median p95 of a session on
// the same machine, fixture and methodology. A check session is compared with
// a three-state verdict: REGRESSED, STABLE or INVALID (the baseline is absent
// or does not match the context, so it must be reset before anything counts
// as red or green). MEASURE-FAIL covers sessions that could not measure.
//
// Architecture layer: one product session opens a small and an over-scale
// directory and the memory increment of the two is subtracted; the difference
// being beyond the warning bytes breaks scale independence (RED-ARCH).
//
// Covered by scripts/selftest.mjs.

import { TRACE_FORMAT } from './frame-timing.mjs';

/**
 * Bump when the frame-timing verdict method changes; baselines recorded under
 * an older verdict version are invalid.
 */
export const VERDICT_VERSION = 1;

/**
 * A regression red is a session median this much above the baseline median.
 * Same-machine sessions measured 4.22 / 3.89 ms medians (8.5% drift) with
 * within-session ranges of 5.8% / 10.4% (2026-12-29 calibration); 25% keeps
 * about 2.9x the margin over the drift.
 */
export const REGRESSION_TOLERANCE = 0.25;

/**
 * The two architecture tiers. The large fixture is a temporary benchmark
 * fixture that new-fixture.ps1 generates and removes around the run; its
 * default count in that script must match the tier here.
 */
export const ARCH_TIERS = Object.freeze({
  small: Object.freeze({ fixture: 'typical-500', count: 500 }),
  large: Object.freeze({ fixture: 'arch', count: 10000 }),
});

/**
 * Architecture red: the increment difference between the two tiers beyond
 * this many bytes means memory grows with directory scale beyond the compact
 * snapshot cost. The legitimate increment measures 9.3 MB on the recorded
 * tiers with about 0.6 MB of noise (2026-12-29 calibration); 12 MB keeps a
 * 1.3x margin over it and still catches the mildest full-hold regressions.
 */
export const ARCH_WARNING_DELTA_BYTES = 12 * 1024 * 1024;

/** A session whose extreme range exceeds this share of its median is unstable (ADR-0006). */
export const NOISE_BAND = 0.3;

/** Samples a comparison session needs at least (ADR-0006). */
export const MIN_COMPARE_SAMPLES = 5;

/** Record layout version of a baseline file. */
export const BASELINE_VERSION = 1;

/** Verdicts a regression check can reach. */
export const REGRESSION_VERDICTS = Object.freeze(['REGRESSED', 'STABLE', 'INVALID', 'MEASURE-FAIL']);

/** Verdicts an architecture check can reach. */
export const ARCH_VERDICTS = Object.freeze(['RED-ARCH', 'SCALE-INDEPENDENT']);

/** Median of a list of numbers; throws on an empty list. */
export function median(values) {
  if (!values.length) throw new Error('median needs at least one sample');
  const sorted = [...values].sort((a, b) => a - b);
  const middle = Math.floor(sorted.length / 2);
  return sorted.length % 2 ? sorted[middle] : (sorted[middle - 1] + sorted[middle]) / 2;
}

/**
 * Extreme range as a share of the median; a session beyond `NOISE_BAND`
 * needs top-up sampling before it can be compared.
 */
export function relativeRange(values) {
  if (!values.length) throw new Error('relativeRange needs at least one sample');
  const spread = Math.max(...values) - Math.min(...values);
  const middle = median(values);
  if (middle === 0) return spread === 0 ? 0 : Number.POSITIVE_INFINITY;
  return spread / Math.abs(middle);
}

/** Whether a session is usable for comparison: enough samples inside the noise band. */
export function sessionUsable(samplesNs) {
  if (samplesNs.length < MIN_COMPARE_SAMPLES) {
    return { ok: false, reason: `need at least ${MIN_COMPARE_SAMPLES} samples, got ${samplesNs.length}` };
  }
  const range = relativeRange(samplesNs);
  if (range > NOISE_BAND) {
    return {
      ok: false,
      reason: `the session range of ${(range * 100).toFixed(1)}% exceeds the ${(NOISE_BAND * 100).toFixed(0)}% noise band`,
    };
  }
  return { ok: true, reason: null };
}

/**
 * The file stem of one baseline record, unique per fixture, build profile and
 * criterion. Baselines stay in a local fixed location and never enter the
 * repository (they describe the machine they were taken on).
 */
export function baselineFileStem(key) {
  return `${key.fixture}-${key.buildProfile}-${key.criterion}.json`;
}

/**
 * Why a baseline does not match the context it is judged against: an empty
 * list means the record fits. Only an exact match is comparable; fixture,
 * methodology, runtime, operating system, machine or build profile changes
 * all invalidate the record (ADR-0006 baseline discipline).
 */
export function baselineContextProblems(record, context) {
  const problems = [];
  if (!record || record.version !== BASELINE_VERSION) {
    problems.push('the baseline record is missing or has a foreign layout version');
    return problems;
  }
  if (record.status !== 'active') {
    problems.push(`the baseline record is ${record.status}, not active`);
  }
  for (const field of ['fixture', 'count', 'seed', 'buildProfile', 'criterion']) {
    if (record.key?.[field] !== context.key[field]) {
      problems.push(`the baseline was taken with ${field} ${JSON.stringify(record.key?.[field])}, now ${JSON.stringify(context.key[field])}`);
    }
  }
  for (const field of ['machine', 'os', 'arch']) {
    if (record.identity?.[field] !== context.identity[field]) {
      problems.push(`the baseline was taken on ${field} ${JSON.stringify(record.identity?.[field])}, now ${JSON.stringify(context.identity[field])}`);
    }
  }
  for (const field of ['verdictVersion', 'traceFormat']) {
    if (record.engine?.[field] !== context.engine[field]) {
      problems.push(`the baseline was judged by engine ${field} ${JSON.stringify(record.engine?.[field])}, now ${JSON.stringify(context.engine[field])}`);
    }
  }
  return problems;
}

/** One history entry of a baseline record. */
function historyEntry({ atUtc, trigger, medianNs, samplesNs, previous }) {
  const entry = { atUtc, trigger, medianNs, samples: samplesNs.length };
  if (previous) entry.previous = previous;
  return entry;
}

/**
 * Creates an active baseline record from a session. `trigger` names why the
 * record exists: `generate` or `reset`; a reset keeps the medians it replaces
 * in its history for the record trail.
 */
export function createBaseline({ key, identity, engine, samplesNs, atUtc, trigger, previous }) {
  const usable = sessionUsable(samplesNs);
  if (!usable.ok) throw new Error(`cannot record a baseline: ${usable.reason}`);
  const record = {
    version: BASELINE_VERSION,
    key: { ...key },
    identity: { ...identity },
    engine: { verdictVersion: engine.verdictVersion, traceFormat: engine.traceFormat },
    medianNs: median(samplesNs),
    samplesNs: [...samplesNs],
    status: 'active',
    history: [historyEntry({ atUtc, trigger, medianNs: median(samplesNs), samplesNs })],
  };
  if (previous) record.history[0].previous = previous;
  return record;
}

/**
 * Rolls a stable session into the baseline: the new session median replaces
 * the old one and the change is appended to the history.
 */
export function updateBaseline(record, { samplesNs, atUtc }) {
  const usable = sessionUsable(samplesNs);
  if (!usable.ok) throw new Error(`cannot update the baseline: ${usable.reason}`);
  const nextMedian = median(samplesNs);
  return {
    ...record,
    medianNs: nextMedian,
    samplesNs: [...samplesNs],
    history: [
      ...record.history,
      historyEntry({ atUtc, trigger: 'update', medianNs: nextMedian, samplesNs }),
    ],
  };
}

/**
 * The three-state regression verdict for one session against a baseline. The
 * session median is compared with the baseline median: beyond `tolerance`
 * above it is a regression; a missing or mismatching baseline is invalid and
 * must be reset before red or green means anything.
 */
export function judgeRegression({ record, samplesNs, context, tolerance = REGRESSION_TOLERANCE }) {
  const usable = sessionUsable(samplesNs);
  if (!usable.ok) {
    return { verdict: 'MEASURE-FAIL', reasons: [usable.reason], deltaRatio: null };
  }
  const problems = baselineContextProblems(record, context);
  if (problems.length) {
    return { verdict: 'INVALID', reasons: problems, deltaRatio: null };
  }
  const sessionMedian = median(samplesNs);
  const deltaRatio = (sessionMedian - record.medianNs) / Math.abs(record.medianNs || 1);
  if (deltaRatio > tolerance) {
    return {
      verdict: 'REGRESSED',
      reasons: [
        `session median ${(sessionMedian / 1e6).toFixed(2)} ms is ${(deltaRatio * 100).toFixed(1)}% above the baseline ${(record.medianNs / 1e6).toFixed(2)} ms, beyond the ${(tolerance * 100).toFixed(0)}% tolerance`,
      ],
      deltaRatio,
    };
  }
  return {
    verdict: 'STABLE',
    reasons: [`session median ${(sessionMedian / 1e6).toFixed(2)} ms is within tolerance of the baseline ${(record.medianNs / 1e6).toFixed(2)} ms`],
    deltaRatio,
  };
}

/**
 * The architecture verdict for one two-tier session: the memory increment of
 * the large tier minus the increment of the small tier must stay within the
 * warning bytes, or memory grows with directory scale.
 */
export function judgeArchIncrement({ smallBytes, largeBytes, warningBytes = ARCH_WARNING_DELTA_BYTES }) {
  for (const [name, value] of [['smallBytes', smallBytes], ['largeBytes', largeBytes]]) {
    if (!Number.isFinite(value)) throw new Error(`judgeArchIncrement needs finite ${name}`);
  }
  if (!Number.isFinite(warningBytes) || warningBytes <= 0) {
    throw new Error('judgeArchIncrement needs a positive warningBytes');
  }
  const deltaBytes = largeBytes - smallBytes;
  if (Math.abs(deltaBytes) > warningBytes) {
    return {
      verdict: 'RED-ARCH',
      deltaBytes,
      limitBytes: warningBytes,
      reasons: [
        `the increment difference of ${(deltaBytes / 1048576).toFixed(1)} MB exceeds the warning value of ${(warningBytes / 1048576).toFixed(1)} MB`,
      ],
    };
  }
  return {
    verdict: 'SCALE-INDEPENDENT',
    deltaBytes,
    limitBytes: warningBytes,
    reasons: [
      `the increment difference of ${(deltaBytes / 1048576).toFixed(1)} MB stays within the warning value of ${(warningBytes / 1048576).toFixed(1)} MB`,
    ],
  };
}

/**
 * The engine identity a baseline binds to: the verdict method and the trace
 * format it was measured with.
 */
export function engineIdentity() {
  return { verdictVersion: VERDICT_VERSION, traceFormat: TRACE_FORMAT };
}
