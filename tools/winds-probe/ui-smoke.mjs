#!/usr/bin/env node
// Window probe: runs a JSON steps file against isolated instances of winds.
// Steps file: { "version": 1, "steps": [ ... ] }; step types are
// "frame-timing", "experience", "product-window", "behavior" and "arch-scale".
// A frame-timing step runs a `winds --perf-probe` build under a generated
// `winds-test-<...>` identity: it shows its window without taking focus, writes
// one trace per run and quits by itself. Step fields (defaults in parentheses):
//   id ("frame-timing"), fixture ("typical-500"), runs (3), warmupMs (1000),
//   calibrationMs (2500), scenarioMs (10000), width (1200), height (800),
//   active (false), outDir (.scratch/perf-runs/<stamp>-<id> in the repo).
// Traces are judged by scripts/lib/frame-timing.mjs. The overall verdict needs
// --criterion: a frame-timing step accepts frameWork, drawDuration and
// dirtyToPresent; an experience step also accepts pageFill; presentInterval is
// observation only (ADR-0006, as in tools/perf/frame-timing.mjs).
// `active: true` passes --probe-active so the window takes focus; per ADR-0006
// that session is a measurement failure, reserved for observation / retests.
// An experience step drives the real product surface through the experience
// probe (`winds --perf-experience`): the real paged list scrolls on a fixed
// timeline and a few folder switches run through the address bar. It writes
// one trace per run — the same frame timing beside wall-clock samples
// (firstWindow, switch, pageFill) — and quits by itself. Step fields (defaults
// in parentheses): id ("experience"), fixture ("typical-500"), runs (3),
// calibrationMs (2500), scenarioMs (10000), outDir. Judged like a frame-timing
// step; pageFill's p95 must stay within its 200 ms budget (ADR-0006), and the
// firstWindow and switch kinds are report-only until a budget is decided.
// A product-window step drives the real product host under one isolated
// identity: the window opens and quits by itself, a second launch with the same
// identity is stopped by the single-instance lock, another identity opens
// its own window, and normally exited instances have already removed their own
// identity directories (the driver still cleans up in `finally` for killed
// runs). Fields: id ("product-window"), holdMs (2000), active (false),
// outDir. It never takes part in the --criterion verdict.
// A behavior step launches the real product host under one isolated identity,
// feeds optional simulated input actions (--test-actions), captures only the
// app window through render_to_image (--test-screenshot) and reads its state
// snapshot (--test-state). It judges the window state subset in `expect`,
// compares screenshots against a scale-tagged baseline (`baseline`; the
// @<scale>x suffix comes from window.scaleFactor so each DPI level keeps its
// own file) and, with runs > 1, requires every run to match the first one.
// Fields: id ("behavior"), actions (none), expect (none), runs (1), baseline
// (none), tolerance (0), maxDiffPixels (0), fixture (null: optional fixture profile
// navigated into through Ctrl+L before `actions`), outDir. `--update-baseline`
// records the first run's screenshot as the baseline file for its scale.
// An arch-scale step drives the architecture layer of ADR-0006: one real
// product session opens the small and the over-scale fixture directory in
// turn (address-bar navigation, wait-loaded markers), the driver samples the
// process memory during the idle and the settled phases, and the increment
// difference of the two tiers is judged against the recorded warning value
// (scripts/lib/perf-judge.mjs). It never takes part in the --criterion
// verdict. Fields: id ("arch-scale"), outDir; the tier fixtures, the phase
// durations and the sampling cadence are the recorded decision and are not
// step fields.
// Exit codes: 0 PASS, 1 FAIL, 2 INCOMPLETE / MEASURE-FAIL, 3 usage or step error.
//
// Usage: node tools/winds-probe/ui-smoke.mjs --steps <steps-file> [--criterion <name>]
//        [--exe <path>] [--profile dev|quick|release] [--update-baseline]
//        [--dry-run] [--json]
// Exit code: 0 PASS, 1 FAIL, 2 MEASURE-FAIL or INCOMPLETE, 3 usage or step error.
import { randomUUID } from 'node:crypto';
import { spawn, spawnSync } from 'node:child_process';
import { existsSync, mkdirSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { basename, dirname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';
import { CRITERIA, WALL_CRITERIA, WALL_KINDS, analyzeTrace, judgeRuns, parseTrace } from '../../scripts/lib/frame-timing.mjs';
import { ARCH_TIERS, judgeArchIncrement, median } from '../../scripts/lib/perf-judge.mjs';
import { compareImages, decodePng, diffImage, encodePng } from '../../scripts/lib/pixel-compare.mjs';
import { formatReportHeader, formatReportNotes, formatReportRow } from '../perf/frame-timing.mjs';

const REPO_ROOT = fileURLToPath(new URL('../..', import.meta.url)).replace(/[\\/]$/, '');
const PROBE_FLAG = '--perf-probe';
const EXPERIENCE_FLAG = '--perf-experience';
const PROFILES = ['dev', 'quick', 'release'];

/** The criteria an overall verdict may use; presentInterval is observation only. */
export const JUDGEMENT_CRITERIA = Object.freeze(CRITERIA.filter((criterion) => criterion !== 'presentInterval'));
/** What an experience step's overall verdict may use: the frame criteria and the page-fill tail. */
export const EXPERIENCE_JUDGEMENT_CRITERIA = Object.freeze([...JUDGEMENT_CRITERIA, ...WALL_CRITERIA]);

const DEFAULTS = Object.freeze({
  id: 'frame-timing', fixture: 'typical-500', runs: 3, warmupMs: 1000,
  calibrationMs: 2500, scenarioMs: 10000, width: 1200, height: 800,
});
const EXPERIENCE_DEFAULTS = Object.freeze({
  id: 'experience', fixture: 'typical-500', runs: 3, calibrationMs: 2500, scenarioMs: 10000,
});
const PRODUCT_DEFAULTS = Object.freeze({ id: 'product-window', holdMs: 2000 });
const BEHAVIOR_DEFAULTS = Object.freeze({ id: 'behavior', runs: 1, tolerance: 0, maxDiffPixels: 0 });
// Architecture-layer phase durations in one product session (ADR-0006). The
// memory sampler takes MEDIAN_SAMPLES readings per phase, MEDIAN_GAP_MS apart.
const ARCH_DEFAULTS = Object.freeze({
  id: 'arch-scale',
  fixtureSmall: ARCH_TIERS.small.fixture,
  fixtureLarge: ARCH_TIERS.large.fixture,
  idleMs: 4000,
  settleMs: 2500,
  loadSmallMs: 30000,
  loadLargeMs: 60000,
});
const ARCH_IDLE_RANGE = [1000, 30000];
const ARCH_SETTLE_RANGE = [1000, 10000];
const ARCH_LOAD_RANGE = [1000, 120000];
const MEDIAN_SAMPLES = 5;
const MEDIAN_GAP_MS = 250;
const LOADED_MARKER = 'winds: page loaded entries=';
const ACTIVE_FLAG = '--probe-active';
const TEST_ACTIONS_FLAG = '--test-actions';
const TEST_SCREENSHOT_FLAG = '--test-screenshot';
const TEST_STATE_FLAG = '--test-state';
const WINDOW_OPENED = 'winds: product window opened';
const ALREADY_RUNNING = 'winds: another instance is already running';
const ID_PATTERN = /^[a-z0-9][a-z0-9-]{0,40}$/;

const USAGE =
  'Usage: node tools/winds-probe/ui-smoke.mjs --steps <steps-file> [--criterion <name>]\n' +
  '       [--exe <path>] [--profile dev|quick|release] [--update-baseline] [--dry-run] [--json]\n' +
  `  --criterion  one of ${EXPERIENCE_JUDGEMENT_CRITERIA.join(', ')}; required for an overall verdict;\n` +
  '               pageFill judges experience steps only; presentInterval is observation\n' +
  '               only and cannot be used as a criterion';

/** Throws unless `criterion` is one of the judgement criteria of any step kind. */
export function assertJudgementCriterion(criterion) {
  if (EXPERIENCE_JUDGEMENT_CRITERIA.includes(criterion)) return criterion;
  if (criterion === 'presentInterval') {
    throw new Error(`${criterion} is observation only (ADR-0006); choose one of ${EXPERIENCE_JUDGEMENT_CRITERIA.join(', ')}`);
  }
  throw new Error(`unknown criterion ${JSON.stringify(criterion)}; expected one of ${EXPERIENCE_JUDGEMENT_CRITERIA.join(', ')}`);
}

// --- steps -----------------------------------------------------------------

/** Reads a steps file and checks every step before anything is started. */
export function loadSteps(path) {
  let plan;
  try {
    plan = JSON.parse(readFileSync(path, 'utf8'));
  } catch (error) {
    throw new Error(`cannot read the steps file: ${error.message}`);
  }
  if (plan?.version !== 1 || !Array.isArray(plan.steps) || !plan.steps.length) {
    throw new Error('the steps file needs "version": 1 and a non-empty "steps" array');
  }
  return {
    name: basename(path).replace(/\.json$/i, ''),
    steps: plan.steps.map((raw, index) => normalizeStep(raw, index)),
  };
}

export function normalizeStep(raw, index) {
  if (raw?.type === 'experience') return normalizeExperienceStep(raw, index);
  if (raw?.type === 'product-window') return normalizeProductStep(raw, index);
  if (raw?.type === 'behavior') return normalizeBehaviorStep(raw, index);
  if (raw?.type === 'arch-scale') return normalizeArchStep(raw, index);
  const where = `step ${index + 1}`;
  if (raw?.type !== 'frame-timing') {
    throw new Error(
      `${where}: unsupported step type ${JSON.stringify(raw?.type)}; ` +
        'only "frame-timing", "experience", "product-window", "behavior" and "arch-scale" are implemented'
    );
  }
  const step = { type: 'frame-timing' };
  for (const [key, fallback] of Object.entries(DEFAULTS)) {
    const value = raw[key] === undefined ? fallback : raw[key];
    if (typeof fallback === 'number') {
      if (!Number.isInteger(value) || value <= 0) throw new Error(`${where}: "${key}" must be a positive integer`);
    } else if (typeof value !== 'string' || !/^[a-z0-9][a-z0-9-]{0,40}$/.test(value)) {
      throw new Error(`${where}: "${key}" must be lowercase letters, digits and dashes`);
    }
    step[key] = value;
  }
  if (step.runs > 10) throw new Error(`${where}: "runs" must be at most 10`);
  if (raw.active !== undefined && typeof raw.active !== 'boolean') {
    throw new Error(`${where}: "active" must be a boolean`);
  }
  step.active = raw.active ?? false;
  step.outDir = raw.outDir === undefined ? null : resolve(REPO_ROOT, requireText(raw.outDir, 'outDir', where));
  return step;
}

/** The probe refuses shorter phases; the step rejects them before launching. */
function normalizeExperienceStep(raw, index) {
  const where = `step ${index + 1}`;
  const step = { type: 'experience' };
  for (const [key, fallback] of Object.entries(EXPERIENCE_DEFAULTS)) {
    const value = raw[key] === undefined ? fallback : raw[key];
    if (typeof fallback === 'number') {
      if (!Number.isInteger(value) || value <= 0) throw new Error(`${where}: "${key}" must be a positive integer`);
    } else if (typeof value !== 'string' || !ID_PATTERN.test(value)) {
      throw new Error(`${where}: "${key}" must be lowercase letters, digits and dashes`);
    }
    step[key] = value;
  }
  if (step.runs > 10) throw new Error(`${where}: "runs" must be at most 10`);
  if (step.calibrationMs < 500) throw new Error(`${where}: "calibrationMs" must be at least 500`);
  if (step.scenarioMs < 1000) throw new Error(`${where}: "scenarioMs" must be at least 1000`);
  step.outDir = raw.outDir === undefined ? null : resolve(REPO_ROOT, requireText(raw.outDir, 'outDir', where));
  return step;
}

function normalizeProductStep(raw, index) {
  const where = `step ${index + 1}`;
  const step = { type: 'product-window' };
  step.id = raw.id === undefined ? PRODUCT_DEFAULTS.id : raw.id;
  if (typeof step.id !== 'string' || !ID_PATTERN.test(step.id)) {
    throw new Error(`${where}: "id" must be lowercase letters, digits and dashes`);
  }
  step.holdMs = raw.holdMs === undefined ? PRODUCT_DEFAULTS.holdMs : raw.holdMs;
  if (!Number.isInteger(step.holdMs) || step.holdMs <= 0 || step.holdMs > 60000) {
    throw new Error(`${where}: "holdMs" must be a whole number from 1 to 60000`);
  }
  if (raw.active !== undefined && typeof raw.active !== 'boolean') {
    throw new Error(`${where}: "active" must be a boolean`);
  }
  step.active = raw.active ?? false;
  step.outDir = raw.outDir === undefined ? null : resolve(REPO_ROOT, requireText(raw.outDir, 'outDir', where));
  return step;
}

/** The tiers are a recorded decision: the step cannot point anywhere else. */
function normalizeArchStep(raw, index) {
  const where = `step ${index + 1}`;
  const step = { type: 'arch-scale' };
  step.id = raw.id === undefined ? ARCH_DEFAULTS.id : raw.id;
  if (typeof step.id !== 'string' || !ID_PATTERN.test(step.id)) {
    throw new Error(`${where}: "id" must be lowercase letters, digits and dashes`);
  }
  const fixtures = { fixtureSmall: ARCH_TIERS.small.fixture, fixtureLarge: ARCH_TIERS.large.fixture };
  for (const [key, wanted] of Object.entries(fixtures)) {
    const value = raw[key] === undefined ? wanted : raw[key];
    if (value !== wanted) {
      throw new Error(
        `${where}: "${key}" must stay ${JSON.stringify(wanted)}; the two tiers are a recorded decision (ADR-0006)`
      );
    }
    step[key] = value;
  }
  const ranges = [
    ['idleMs', ARCH_DEFAULTS.idleMs, ARCH_IDLE_RANGE],
    ['settleMs', ARCH_DEFAULTS.settleMs, ARCH_SETTLE_RANGE],
    ['loadSmallMs', ARCH_DEFAULTS.loadSmallMs, ARCH_LOAD_RANGE],
    ['loadLargeMs', ARCH_DEFAULTS.loadLargeMs, ARCH_LOAD_RANGE],
  ];
  for (const [key, fallback, [low, high]] of ranges) {
    const value = raw[key] === undefined ? fallback : raw[key];
    if (!Number.isInteger(value) || value < low || value > high) {
      throw new Error(`${where}: "${key}" must be a whole number from ${low} to ${high}`);
    }
    step[key] = value;
  }
  step.outDir = raw.outDir === undefined ? null : resolve(REPO_ROOT, requireText(raw.outDir, 'outDir', where));
  return step;
}

/** The simulated input plan of one arch-scale session: idle, then two tiers. */
export function archActions({ smallPath, largePath, idleMs, settleMs, loadSmallMs, loadLargeMs }) {
  const navigate = (path) => [
    { action: 'key', key: 'ctrl+l' },
    { action: 'type', text: path },
    { action: 'key', key: 'enter' },
  ];
  return [
    { action: 'wait', ms: idleMs },
    ...navigate(smallPath),
    { action: 'wait-loaded', maxMs: loadSmallMs },
    { action: 'wait', ms: settleMs },
    ...navigate(largePath),
    { action: 'wait-loaded', maxMs: loadLargeMs },
    { action: 'wait', ms: settleMs },
  ];
}

/** Parses one `private;working` memory sample line; null when it is not one. */
export function parseMemorySample(line) {
  const match = /^(\d+);(\d+)$/.exec(line.trim());
  if (!match) return null;
  return { privateBytes: Number(match[1]), workingSetBytes: Number(match[2]) };
}

/** Parses one wait-loaded marker line; null when it is not one. */
export function parseLoadedMarker(line) {
  const match = /^winds: page loaded entries=(\d+) enumerationMs=(\d+)/.exec(line.trim());
  if (!match) return null;
  return { total: Number(match[1]), enumerationMs: Number(match[2]) };
}

/** Median private bytes of a memory batch; null when no sample parsed. */
export function medianPrivateBytes(samples) {
  const usable = samples.filter((sample) => sample && Number.isFinite(sample.privateBytes));
  return usable.length ? median(usable.map((sample) => sample.privateBytes)) : null;
}

function normalizeBehaviorStep(raw, index) {
  const where = `step ${index + 1}`;
  const step = { type: 'behavior' };
  step.id = raw.id === undefined ? BEHAVIOR_DEFAULTS.id : raw.id;
  if (typeof step.id !== 'string' || !ID_PATTERN.test(step.id)) {
    throw new Error(`${where}: "id" must be lowercase letters, digits and dashes`);
  }
  if (raw.actions === undefined) {
    step.actions = null;
  } else if (!Array.isArray(raw.actions) || raw.actions.length === 0 || raw.actions.length > 1000) {
    throw new Error(`${where}: "actions" must be an array of 1 to 1000 action objects`);
  } else if (!raw.actions.every((action) => action && typeof action === 'object' && !Array.isArray(action))) {
    throw new Error(`${where}: every entry of "actions" must be an action object`);
  } else {
    step.actions = raw.actions;
  }
  if (raw.expect === undefined) {
    step.expect = null;
  } else if (!raw.expect || typeof raw.expect !== 'object' || Array.isArray(raw.expect)) {
    throw new Error(`${where}: "expect" must be an object`);
  } else {
    step.expect = raw.expect;
  }
  step.runs = raw.runs === undefined ? BEHAVIOR_DEFAULTS.runs : raw.runs;
  if (!Number.isInteger(step.runs) || step.runs < 1 || step.runs > 10) {
    throw new Error(`${where}: "runs" must be a whole number from 1 to 10`);
  }
  if (raw.baseline === undefined) {
    step.baseline = null;
  } else {
    const text = requireText(raw.baseline, 'baseline', where);
    if (!/\.png$/i.test(text)) throw new Error(`${where}: "baseline" must name a .png file`);
    step.baseline = resolve(REPO_ROOT, text);
  }
  step.tolerance = raw.tolerance === undefined ? BEHAVIOR_DEFAULTS.tolerance : raw.tolerance;
  if (!Number.isInteger(step.tolerance) || step.tolerance < 0 || step.tolerance > 255) {
    throw new Error(`${where}: "tolerance" must be a whole number from 0 to 255`);
  }
  step.maxDiffPixels = raw.maxDiffPixels === undefined ? BEHAVIOR_DEFAULTS.maxDiffPixels : raw.maxDiffPixels;
  if (!Number.isInteger(step.maxDiffPixels) || step.maxDiffPixels < 0) {
    throw new Error(`${where}: "maxDiffPixels" must be a non-negative whole number`);
  }
  step.outDir = raw.outDir === undefined ? null : resolve(REPO_ROOT, requireText(raw.outDir, 'outDir', where));
  if (raw.fixture === undefined) {
    step.fixture = null;
  } else {
    const text = requireText(raw.fixture, 'fixture', where);
    if (!/^[a-z0-9][a-z0-9-]*$/.test(text)) {
      throw new Error(`${where}: "fixture" must be a profile name of lowercase letters, digits and dashes`);
    }
    step.fixture = text;
  }
  return step;
}

/** Actions that navigate the isolated product window into a fixture's `data` directory. */
export function fixtureNavActions(dataPath) {
  return [
    { action: 'key', key: 'ctrl+l' },
    { action: 'type', text: dataPath },
    { action: 'key', key: 'enter' },
    { action: 'wait-loaded', maxMs: 20000 },
    { action: 'wait', ms: 100 },
  ];
}

/** Command-line arguments for one isolated product-window launch. */
export function productArgs(step) {
  const args = ['--probe-exit-ms', String(step.holdMs)];
  if (step.active) args.push(ACTIVE_FLAG);
  return args;
}

/** Command-line arguments for one behavior run. */
export function behaviorArgs(step, paths) {
  const args = [];
  if (step.actions) args.push(TEST_ACTIONS_FLAG, paths.actionsPath);
  args.push(TEST_SCREENSHOT_FLAG, paths.screenshotPath, TEST_STATE_FLAG, paths.statePath);
  return args;
}

/** Baseline path tagged with the window's scale factor, e.g. `name@1.25x.png`. */
export function scaledBaselinePath(baseline, scaleFactor) {
  const scale = Number(scaleFactor);
  if (!Number.isFinite(scale) || scale <= 0) throw new Error('the window scale factor must be a positive number');
  const text = String(Number(scale.toFixed(4)));
  const dir = dirname(baseline);
  const name = basename(baseline);
  const dot = name.lastIndexOf('.');
  const stem = dot > 0 ? name.slice(0, dot) : name;
  const ext = dot > 0 ? name.slice(dot) : '.png';
  return join(dir, `${stem}@${text}x${ext}`);
}

/**
 * Lists mismatches between `actual` state and the expected subset: objects
 * match by subset recursively, arrays and scalars must match exactly.
 */
export function expectMismatches(actual, expected, prefix = '') {
  const path = prefix || 'state';
  const plain = (value) => value !== null && typeof value === 'object' && !Array.isArray(value);
  if (!plain(expected)) {
    return JSON.stringify(actual) === JSON.stringify(expected)
      ? []
      : [`${path}: expected ${JSON.stringify(expected)}, got ${JSON.stringify(actual)}`];
  }
  if (!plain(actual)) return [`${path}: expected an object, got ${JSON.stringify(actual)}`];
  const mismatches = [];
  for (const [key, wanted] of Object.entries(expected)) {
    const child = prefix ? `${prefix}.${key}` : key;
    if (!(key in actual)) {
      mismatches.push(`${child}: missing`);
      continue;
    }
    mismatches.push(...expectMismatches(actual[key], wanted, child));
  }
  return mismatches;
}

/** Command-line arguments for one isolated probe run. */
export function probeArgs(step, manifest, tracePath) {
  const args = [
    PROBE_FLAG, '--fixture', manifest, '--trace-out', tracePath,
    '--warmup-ms', String(step.warmupMs), '--calibration-ms', String(step.calibrationMs),
    '--scenario-ms', String(step.scenarioMs), '--width', String(step.width), '--height', String(step.height),
  ];
  if (step.active) args.push(ACTIVE_FLAG);
  return args;
}

/** Command-line arguments for one isolated experience-probe run. */
export function experienceArgs(step, manifest, tracePath) {
  return [
    EXPERIENCE_FLAG, '--fixture', manifest, '--trace-out', tracePath,
    '--calibration-ms', String(step.calibrationMs), '--scenario-ms', String(step.scenarioMs),
  ];
}

function requireText(value, key, where) {
  if (typeof value !== 'string' || !value) throw new Error(`${where}: "${key}" must be a path`);
  return value;
}

/** The executable to probe: `--exe`, else the cargo build of `--profile`. */
export function locateExe(override, profile) {
  if (override) {
    const exe = resolve(override);
    if (!existsSync(exe)) throw new Error('--exe does not exist');
    return exe;
  }
  const metadata = spawnSync('cargo', ['metadata', '--format-version', '1', '--no-deps'], {
    cwd: REPO_ROOT,
    encoding: 'utf8',
    windowsHide: true,
  });
  if (metadata.status !== 0) throw new Error('cargo metadata failed; run from the repository with cargo on PATH');
  const targetDir = JSON.parse(metadata.stdout).target_directory;
  return join(targetDir, profile === 'dev' ? 'debug' : profile, 'winds.exe');
}

/** The identity of one isolated instance; the prefix is what the probe demands. */
export function makeTestId(slug) {
  const name = slug.toLowerCase().replace(/[^a-z0-9]+/g, '-').replace(/^-|-$/g, '').slice(0, 20) || 'probe';
  return `winds-test-${name}-${randomUUID().slice(0, 8)}`;
}

/** The run folder of a step: the given one, else a dated folder under .scratch. */
export function runFolder(step) {
  if (step.outDir) return step.outDir;
  const stamp = new Date().toISOString().replace(/[-:]/g, '').replace(/\..+/, '').replace('T', '-');
  return join(REPO_ROOT, '.scratch', 'perf-runs', `${stamp}-${step.id}`);
}

// --- running ---------------------------------------------------------------

/** Runs one probe; kills it when it does not quit in time. */
function runProbe(exe, args, testId, timelineMs, active) {
  return launchProduct(exe, args, testId, active, timelineMs + 15000).exited;
}

/** Removes whatever an instance left under its own identity in both data roots. */
function cleanIdentity(testId) {
  for (const root of [process.env.APPDATA, process.env.LOCALAPPDATA]) {
    if (root) rmSync(join(root, 'Winds', 'instances', testId), { recursive: true, force: true });
  }
}

/** Whether either data root still holds the identity directory. */
function identityDirsExist(testId) {
  return [process.env.APPDATA, process.env.LOCALAPPDATA].some(
    (root) => root && existsSync(join(root, 'Winds', 'instances', testId))
  );
}

/** Launches one product-window instance under `testId` and tracks its output. */
function launchProduct(exe, args, testId, active, timeoutMs) {
  const run = { output: '', timedOut: false, done: false };
  const child = spawn(exe, args, {
    env: { ...process.env, WINDS_TEST_ID: testId },
    stdio: ['ignore', 'pipe', 'pipe'],
    // CREATE_NO_WINDOW blocks focus activation on Windows, so an active
    // window must be spawned without windowsHide.
    windowsHide: !active,
  });
  run.child = child;
  const collect = (chunk) => {
    run.output = (run.output + chunk.toString('utf8')).slice(-4000);
  };
  child.stdout.on('data', collect);
  child.stderr.on('data', collect);
  const timer = setTimeout(() => {
    run.timedOut = true;
    child.kill();
  }, timeoutMs);
  run.exited = new Promise((resolve) => {
    let settled = false;
    const finish = (result) => {
      if (settled) return;
      settled = true;
      run.done = true;
      clearTimeout(timer);
      resolve({ ...result, output: run.output, timedOut: run.timedOut });
    };
    child.on('error', (error) => finish({ error: error.message }));
    child.on('close', (code) => finish({ code }));
  });
  return run;
}

async function waitForOutput(run, text, timeoutMs) {
  const deadline = Date.now() + timeoutMs;
  while (Date.now() < deadline && !run.done) {
    if (run.output.includes(text)) return true;
    await new Promise((resolve) => setTimeout(resolve, 25));
  }
  return run.output.includes(text);
}

/** Runs the real product window under one identity and checks its lifecycle. */
async function runProductStep(step, exe, stepsName) {
  const outDir = runFolder(step);
  mkdirSync(outDir, { recursive: true });
  const testId = makeTestId(`${stepsName}-${step.id}`);
  const peerId = makeTestId(`${stepsName}-${step.id}-peer`);
  const args = productArgs(step);
  const timeoutMs = step.holdMs + 15000;
  const runs = [];
  const record = (label, ok, pass, fail) => runs.push({ label, status: ok ? 'pass' : 'fail', detail: ok ? pass : fail });
  const exitNote = (result) => `exit ${result.code}${result.timedOut ? ' (timeout)' : ''}`;
  try {
    const first = launchProduct(exe, args, testId, step.active, timeoutMs);
    const opened = await waitForOutput(first, WINDOW_OPENED, timeoutMs);

    // The same identity must be stopped by the single-instance lock.
    const second = await launchProduct(exe, args, testId, step.active, 10000).exited;
    const blockedOk =
      !second.timedOut && second.code === 0 && second.output.includes(ALREADY_RUNNING) && !second.output.includes(WINDOW_OPENED);
    record('second-same-id', blockedOk, 'blocked by the single-instance lock', exitNote(second));

    // Another identity holds its own lock and opens its own window.
    const peer = await launchProduct(exe, args, peerId, step.active, timeoutMs).exited;
    const peerOk = !peer.timedOut && peer.code === 0 && peer.output.includes(WINDOW_OPENED);
    record('peer-other-id', peerOk, 'opened with its own lock', exitNote(peer));

    const firstDone = await first.exited;
    const firstOk = opened && !firstDone.timedOut && firstDone.code === 0;
    record('first', firstOk, 'window opened and quit normally', exitNote(firstDone));

    // Normal exit is the app's own cleanup path: both directories must already be gone.
    const cleanedOk = !identityDirsExist(testId) && !identityDirsExist(peerId);
    record(
      'exit-cleanup',
      cleanedOk,
      'exited instances removed their own identity directories',
      'identity directories remained after normal exit'
    );

    const failed = runs.filter((run) => run.status !== 'pass').map((run) => run.label);
    const overall = {
      verdict: failed.length ? 'FAIL' : 'PASS',
      reason: failed.length ? `failed: ${failed.join(', ')}` : `${runs.length} checks passed`,
    };
    return { outDir, testId, runs, overall };
  } finally {
    cleanIdentity(testId);
    cleanIdentity(peerId);
  }
}

/** Runs one behavior run: actions, window screenshot and state snapshot. */
async function runBehaviorStep(step, exe, stepsName, updateBaseline) {
  const outDir = runFolder(step);
  mkdirSync(outDir, { recursive: true });
  const testId = makeTestId(`${stepsName}-${step.id}`);
  const actionsPath = join(outDir, 'actions.json');
  let plannedActions = step.actions;
  if (step.fixture !== null) {
    const dataPath = join(fixturesRoot(), step.fixture, 'data');
    if (!existsSync(dataPath)) {
      const check = { label: 'fixture', status: 'incomplete', detail: `the ${step.fixture} fixture is missing; generate it with tools/perf/new-fixture.ps1` };
      const overall = { verdict: 'INCOMPLETE', reason: 'fixture missing' };
      return { outDir, testId, runs: [{ label: 'run1', status: 'incomplete', scaleFactor: null, checks: [check] }], overall };
    }
    plannedActions = [...fixtureNavActions(dataPath), ...(step.actions ?? [])];
  }
  if (plannedActions) {
    writeFileSync(actionsPath, `${JSON.stringify({ version: 1, actions: plannedActions })}\n`);
  }
  const waitMs = (plannedActions ?? []).reduce(
    (total, action) => total + (action.action === 'wait' && Number.isFinite(action.ms) ? action.ms : 0),
    0
  );
  const timeoutMs = 30000 + waitMs + (plannedActions?.length ?? 0) * 100;
  const runs = [];
  let reference = null;
  try {
    for (let run = 1; run <= step.runs; run += 1) {
      const label = `run${run}`;
      const screenshotPath = join(outDir, `${label}.png`);
      const statePath = join(outDir, `${label}.state.json`);
      const diffPath = join(outDir, `${label}.diff.png`);
      for (const stale of [screenshotPath, statePath, diffPath]) rmSync(stale, { force: true });
      const checks = [];
      const add = (name, status, detail) => checks.push({ label: name, status, detail });
      const args = behaviorArgs(
        { ...step, actions: plannedActions },
        { actionsPath, screenshotPath, statePath }
      );
      const result = await launchProduct(exe, args, testId, false, timeoutMs).exited;
      const processOk = !result.timedOut && !result.error && result.code === 0;
      const processDetail = processOk
        ? 'exit 0'
        : result.error
          ? result.error
          : result.timedOut
            ? 'timed out'
            : `exit ${result.code}`;
      add('process', processOk ? 'pass' : 'fail', processDetail);

      let state = null;
      if (existsSync(statePath)) {
        try {
          state = JSON.parse(readFileSync(statePath, 'utf8'));
          add('state-file', 'pass', 'written');
        } catch (error) {
          add('state-file', 'fail', `invalid json: ${error.message}`);
        }
      } else {
        add('state-file', 'incomplete', 'the instance wrote no state file: is it a build with the test-control hooks?');
      }
      if (state && step.expect) {
        const mismatches = expectMismatches(state, step.expect);
        add('expect', mismatches.length ? 'fail' : 'pass', mismatches.length ? mismatches.join('; ') : 'matched');
      }

      let image = null;
      let shotBytes = null;
      const scale = state?.window?.scaleFactor;
      if (existsSync(screenshotPath)) {
        try {
          shotBytes = readFileSync(screenshotPath);
          image = decodePng(shotBytes);
          const scaleNote = typeof scale === 'number' ? ` @ ${scale}x` : '';
          add('screenshot', 'pass', `${image.width}x${image.height}${scaleNote}`);
        } catch (error) {
          add('screenshot', 'fail', `unreadable PNG: ${error.message}`);
        }
      } else {
        add('screenshot', 'incomplete', 'the instance wrote no screenshot: is it a build that can capture the window?');
      }

      if (step.baseline !== null) {
        if (typeof scale !== 'number') {
          add('baseline', 'incomplete', 'no window scale factor is available to pick a baseline');
        } else if (image) {
          const baselinePath = scaledBaselinePath(step.baseline, scale);
          if (updateBaseline && run === 1) {
            mkdirSync(dirname(baselinePath), { recursive: true });
            writeFileSync(baselinePath, shotBytes);
            add('baseline', 'pass', `baseline updated: ${relativeFor(baselinePath)}`);
          } else if (!existsSync(baselinePath)) {
            add('baseline', 'incomplete', `baseline is missing: ${relativeFor(baselinePath)}; record it with --update-baseline`);
          } else {
            try {
              const baselineImage = decodePng(readFileSync(baselinePath));
              const diff = compareImages(baselineImage, image, step);
              if (diff.withinTolerance) {
                add(
                  'baseline',
                  'pass',
                  diff.diffPixels === 0
                    ? `${diff.totalPixels} px match`
                    : `${diff.diffPixels} of ${diff.totalPixels} px differ (limit ${step.maxDiffPixels})`
                );
              } else {
                if (diff.sameSize) {
                  const visual = diffImage(baselineImage, image, step.tolerance);
                  if (visual) writeFileSync(diffPath, encodePng(visual));
                }
                add(
                  'baseline',
                  'fail',
                  diff.sameSize
                    ? `${diff.diffPixels} of ${diff.totalPixels} px differ (max channel delta ${diff.maxChannelDelta}, limit ${step.maxDiffPixels})`
                    : `size differs: baseline ${diff.left.width}x${diff.left.height}, screenshot ${diff.right.width}x${diff.right.height}`
                );
              }
            } catch (error) {
              add('baseline', 'fail', `cannot compare baseline: ${error.message}`);
            }
          }
        }
      }

      if (step.runs > 1 && image) {
        if (!reference) {
          reference = { label, image };
          add('stability', 'pass', `reference is ${label}`);
        } else {
          const diff = compareImages(reference.image, image, step);
          if (diff.withinTolerance) {
            add(
              'stability',
              'pass',
              diff.diffPixels === 0
                ? `identical to ${reference.label}`
                : `${diff.diffPixels} px differ from ${reference.label} (limit ${step.maxDiffPixels})`
            );
          } else {
            add(
              'stability',
              'fail',
              diff.sameSize
                ? `${diff.diffPixels} px differ from ${reference.label} (max channel delta ${diff.maxChannelDelta})`
                : `size differs from ${reference.label}: ${diff.left.width}x${diff.left.height} vs ${diff.right.width}x${diff.right.height}`
            );
          }
        }
      }

      const record = {
        label,
        status: 'pass',
        scaleFactor: typeof scale === 'number' ? scale : null,
        checks,
      };
      const failed = checks.some((check) => check.status === 'fail');
      const incomplete = checks.some((check) => check.status === 'incomplete');
      record.status = failed ? 'fail' : incomplete ? 'incomplete' : 'pass';
      if (!processOk && result.output) record.output = result.output.trim().split('\n').slice(-5).join('\n');
      runs.push(record);
    }
    const failed = runs.flatMap((run) =>
      run.checks.filter((check) => check.status === 'fail').map((check) => `${run.label} ${check.label}`)
    );
    const incomplete = runs.flatMap((run) =>
      run.checks.filter((check) => check.status === 'incomplete').map((check) => `${run.label} ${check.label}`)
    );
    const overall = failed.length
      ? { verdict: 'FAIL', reason: `failed: ${failed.join(', ')}` }
      : incomplete.length
        ? { verdict: 'INCOMPLETE', reason: `incomplete: ${incomplete.join(', ')}` }
        : { verdict: 'PASS', reason: `${runs.length} run(s) passed ${runs[0].checks.length} checks each` };
    return { outDir, testId, runs, overall };
  } finally {
    cleanIdentity(testId);
  }
}

/** Turns a finished probe into a run record: a report, or why there is none. */
function judgeRun(result, tracePath) {
  const tail = result.output.trim().split('\n').slice(-5).join('\n');
  if (result.error) return { status: 'error', detail: result.error, output: tail };
  if (result.timedOut) return { status: 'timeout', exitCode: result.code, output: tail };
  if (result.code !== 0) return { status: 'exit', exitCode: result.code, output: tail };
  if (!existsSync(tracePath)) {
    const detail = 'the instance wrote no trace: is it a build with the frame-timing probe?';
    return { status: 'no-trace', exitCode: result.code, output: tail || '(no output)', detail };
  }
  try {
    const label = basename(tracePath, '.json');
    return { status: 'traced', exitCode: result.code, report: analyzeTrace(parseTrace(readFileSync(tracePath, 'utf8')), label) };
  } catch (error) {
    return { status: 'bad-trace', exitCode: result.code, detail: error.message, output: tail };
  }
}

/** The manifest of a fixture under the perf-fixtures root. */
function fixtureManifest(fixture) {
  const localAppData = process.env.LOCALAPPDATA;
  if (!localAppData) throw new Error('%LOCALAPPDATA% is not set');
  const manifest = join(localAppData, 'Winds', 'perf-fixtures', fixture, 'manifest.json');
  if (!existsSync(manifest)) {
    throw new Error(`the ${fixture} fixture manifest does not exist; generate it with tools/perf/new-fixture.ps1`);
  }
  return manifest;
}

async function runStep(step, exe, stepsName) {
  const manifest = fixtureManifest(step.fixture);
  const outDir = runFolder(step);
  mkdirSync(outDir, { recursive: true });
  const testId = makeTestId(`${stepsName}-${step.id}`);
  const timelineMs = step.warmupMs + step.calibrationMs + step.scenarioMs;
  const runs = [];
  try {
    for (let run = 1; run <= step.runs; run += 1) {
      const tracePath = join(outDir, `run${run}.json`);
      rmSync(tracePath, { force: true });
      // By default the window shows without taking focus and nothing captures
      // the desktop; `active: true` passes --probe-active for the active retest.
      const result = await runProbe(exe, probeArgs(step, manifest, tracePath), testId, timelineMs, step.active);
      runs.push({ label: `run${run}`, ...judgeRun(result, tracePath) });
    }
  } finally {
    cleanIdentity(testId);
  }
  return { outDir, testId, runs };
}

/**
 * Runs the experience probe: the real paged list on its fixed timeline. The
 * first window and each of the three switches may wait up to 30 s on a page
 * load before the probe aborts by itself, so the driver only kills a stuck
 * probe after the timeline plus that budget.
 */
async function runExperienceStep(step, exe, stepsName) {
  const manifest = fixtureManifest(step.fixture);
  const outDir = runFolder(step);
  mkdirSync(outDir, { recursive: true });
  const testId = makeTestId(`${stepsName}-${step.id}`);
  const timelineMs = step.calibrationMs + step.scenarioMs + 4 * 30000 + 15000;
  const runs = [];
  try {
    for (let run = 1; run <= step.runs; run += 1) {
      const tracePath = join(outDir, `run${run}.json`);
      rmSync(tracePath, { force: true });
      // There is no active variant: the probe window never takes focus.
      const result = await runProbe(exe, experienceArgs(step, manifest, tracePath), testId, timelineMs, false);
      runs.push({ label: `run${run}`, ...judgeRun(result, tracePath) });
    }
  } finally {
    cleanIdentity(testId);
  }
  return { outDir, testId, runs };
}

/** The fixture root every perf fixture lives under. */
export function fixturesRoot() {
  const localAppData = process.env.LOCALAPPDATA;
  if (!localAppData) throw new Error('%LOCALAPPDATA% is not set');
  return join(localAppData, 'Winds', 'perf-fixtures');
}

/** Entry count of a fixture manifest; the file must exist and carry a count. */
export function fixtureCount(fixture) {
  const manifestPath = join(fixturesRoot(), fixture, 'manifest.json');
  if (!existsSync(manifestPath)) {
    throw new Error(`the ${fixture} fixture manifest does not exist; generate it with tools/perf/new-fixture.ps1`);
  }
  let manifest;
  try {
    manifest = JSON.parse(readFileSync(manifestPath, 'utf8'));
  } catch (error) {
    throw new Error(`cannot read the ${fixture} fixture manifest: ${error.message}`);
  }
  if (!Number.isInteger(manifest.count) || manifest.count <= 0) {
    throw new Error(`the ${fixture} fixture manifest has no entry count`);
  }
  return manifest.count;
}

/**
 * One memory batch: `MEDIAN_SAMPLES` readings `MEDIAN_GAP_MS` apart, taken by
 * one PowerShell process through its encoded command so no quoting can break.
 */
export function sampleMemoryBatch(pid) {
  const script =
    `$p = Get-Process -Id ${pid}; $lines = @(); ` +
    `foreach ($i in 1..${MEDIAN_SAMPLES}) { $p.Refresh(); Start-Sleep -Milliseconds ${MEDIAN_GAP_MS}; ` +
    `$lines += ('{0};{1}' -f $p.PrivateMemorySize64, $p.WorkingSet64) }; $lines`;
  const encoded = Buffer.from(script, 'utf16le').toString('base64');
  const result = spawnSync('powershell.exe', ['-NoProfile', '-EncodedCommand', encoded], {
    encoding: 'utf8',
    timeout: MEDIAN_SAMPLES * MEDIAN_GAP_MS + 15000,
    windowsHide: true,
  });
  if (result.error) return { samples: [], problem: `cannot run the memory sampler: ${result.error.message}` };
  const samples = [];
  for (const line of String(result.stdout ?? '').split(/\r?\n/)) {
    const sample = parseMemorySample(line);
    if (sample) samples.push(sample);
  }
  if (!samples.length) return { samples, problem: 'the memory sampler returned no readable reading' };
  return { samples, problem: null };
}

/** Enumeration milliseconds of the loaded marker for `total`, or null. */
export function loadedEnumerationMs(output, total) {
  const match = output.match(new RegExp(`${LOADED_MARKER}${total} enumerationMs=(\\d+)`));
  return match ? Number(match[1]) : null;
}

function addMemoryCheck(add, name, batch) {
  if (batch.problem) {
    add(name, 'fail', batch.problem);
    return null;
  }
  const middle = medianPrivateBytes(batch.samples);
  add(name, 'pass', `median ${(middle / 1048576).toFixed(1)} MB over ${batch.samples.length} readings`);
  return middle;
}

/**
 * Runs one arch-scale session: a real product window opens both tier
 * directories in turn while the driver samples process memory, and the
 * increment difference is judged (ADR-0006 architecture layer).
 */
async function runArchScaleStep(step, exe, stepsName) {
  const outDir = runFolder(step);
  mkdirSync(outDir, { recursive: true });
  const testId = makeTestId(`${stepsName}-${step.id}`);
  const statePath = join(outDir, 'run1.state.json');
  rmSync(statePath, { force: true });

  const smallCount = fixtureCount(step.fixtureSmall);
  const largeCount = fixtureCount(step.fixtureLarge);
  if (smallCount !== ARCH_TIERS.small.count) {
    throw new Error(
      `the ${step.fixtureSmall} fixture holds ${smallCount} entries, the recorded small tier is ${ARCH_TIERS.small.count}; regenerate it with tools/perf/new-fixture.ps1`
    );
  }
  if (largeCount !== ARCH_TIERS.large.count) {
    throw new Error(
      `the ${step.fixtureLarge} fixture holds ${largeCount} entries, the recorded large tier is ${ARCH_TIERS.large.count}; generate it with tools/perf/new-fixture.ps1 -Profile arch`
    );
  }
  const root = fixturesRoot();
  const smallPath = join(root, step.fixtureSmall, 'data');
  const largePath = join(root, step.fixtureLarge, 'data');
  const actionsPath = join(outDir, 'actions.json');
  writeFileSync(
    actionsPath,
    `${JSON.stringify({
      version: 1,
      actions: archActions({
        smallPath,
        largePath,
        idleMs: step.idleMs,
        settleMs: step.settleMs,
        loadSmallMs: step.loadSmallMs,
        loadLargeMs: step.loadLargeMs,
      }),
    })}\n`
  );

  const timeoutMs = step.idleMs + step.loadSmallMs + step.loadLargeMs + step.settleMs * 2 + 45000;
  const checks = [];
  const add = (name, status, detail) => checks.push({ label: name, status, detail });
  const memory = { base: [], small: [], large: [] };
  const medians = { base: null, small: null, large: null };
  const enumeration = { smallMs: null, largeMs: null };
  let arch = null;

  const run = launchProduct(
    exe,
    [TEST_ACTIONS_FLAG, actionsPath, TEST_STATE_FLAG, statePath],
    testId,
    false,
    timeoutMs
  );
  try {
    const opened = await waitForOutput(run, WINDOW_OPENED, timeoutMs);
    add('window', opened ? 'pass' : 'fail', opened ? 'opened without focus' : 'the window never opened');
    if (opened) {
      // Sit inside the idle wait but leave the batch room to finish before
      // the first navigation starts.
      await new Promise((resolve) => setTimeout(resolve, Math.max(300, step.idleMs - 2600)));
      if (!run.done) {
        const batch = sampleMemoryBatch(run.child.pid);
        memory.base = batch.samples;
        medians.base = addMemoryCheck(add, 'memory-base', batch);
      }

      const smallPrefix = `${LOADED_MARKER}${smallCount} enumerationMs=`;
      if (await waitForOutput(run, smallPrefix, step.loadSmallMs + step.settleMs + 1000)) {
        enumeration.smallMs = loadedEnumerationMs(run.output, smallCount);
        add('loaded-small', 'pass', `enumeration ${enumeration.smallMs ?? '?'} ms`);
        const batch = sampleMemoryBatch(run.child.pid);
        memory.small = batch.samples;
        medians.small = addMemoryCheck(add, 'memory-small', batch);
      } else {
        add('loaded-small', 'fail', `the small tier never loaded (${smallCount} entries)`);
      }

      const largePrefix = `${LOADED_MARKER}${largeCount} enumerationMs=`;
      if (await waitForOutput(run, largePrefix, step.loadLargeMs + step.settleMs + 1000)) {
        enumeration.largeMs = loadedEnumerationMs(run.output, largeCount);
        add('loaded-large', 'pass', `enumeration ${enumeration.largeMs ?? '?'} ms`);
        const batch = sampleMemoryBatch(run.child.pid);
        memory.large = batch.samples;
        medians.large = addMemoryCheck(add, 'memory-large', batch);
      } else {
        add('loaded-large', 'fail', `the large tier never loaded (${largeCount} entries)`);
      }
    }

    const result = await run.exited;
    const processOk = !result.timedOut && !result.error && result.code === 0;
    add(
      'process',
      processOk ? 'pass' : 'fail',
      result.error ?? (result.timedOut ? 'timed out' : `exit ${result.code}`)
    );

    let state = null;
    if (existsSync(statePath)) {
      try {
        state = JSON.parse(readFileSync(statePath, 'utf8'));
        add('state-file', 'pass', `written; last load ${state.page?.lastLoad?.total ?? '?'} entries`);
      } catch (error) {
        add('state-file', 'fail', `invalid json: ${error.message}`);
      }
    } else {
      add('state-file', 'incomplete', 'the instance wrote no state file: is it a build with the test-control hooks?');
    }

    if (medians.base !== null && medians.small !== null && medians.large !== null) {
      const smallIncrement = medians.small - medians.base;
      const largeIncrement = medians.large - medians.base;
      arch = judgeArchIncrement({ smallBytes: smallIncrement, largeBytes: largeIncrement });
      add(
        'arch',
        arch.verdict === 'SCALE-INDEPENDENT' ? 'pass' : 'fail',
        `${arch.verdict}: ${arch.reasons[0]} (small increment ${(smallIncrement / 1048576).toFixed(1)} MB, large increment ${(largeIncrement / 1048576).toFixed(1)} MB)`
      );
    }

    const failed = checks.filter((check) => check.status === 'fail');
    const incomplete = checks.filter((check) => check.status === 'incomplete');
    const overall = failed.length
      ? { verdict: 'FAIL', reason: `failed: ${failed.map((check) => check.label).join(', ')}` }
      : incomplete.length
        ? { verdict: 'INCOMPLETE', reason: `incomplete: ${incomplete.map((check) => check.label).join(', ')}` }
        : { verdict: 'PASS', reason: `${checks.length} checks passed` };
    return {
      outDir,
      testId,
      runs: [
        {
          label: 'run1',
          status: overall.verdict === 'PASS' ? 'pass' : overall.verdict === 'FAIL' ? 'fail' : 'incomplete',
          checks,
          memory: { medians, samples: memory },
          enumeration,
          arch,
        },
      ],
      overall,
    };
  } finally {
    cleanIdentity(testId);
  }
}

// --- entry point -----------------------------------------------------------

/**
 * Why the criterion cannot judge the loaded steps, or null when it can. A
 * judged step that cannot measure the criterion would spend full runs before
 * the verdict says so, so the mismatch fails before anything launches.
 */
export function criterionGateProblem(criterion, steps) {
  for (const step of steps) {
    if (step.type !== 'frame-timing' && step.type !== 'experience') continue;
    const accepted = step.type === 'experience' ? EXPERIENCE_JUDGEMENT_CRITERIA : JUDGEMENT_CRITERIA;
    if (!accepted.includes(criterion)) {
      return `--criterion ${criterion} does not judge a ${step.type} step; ${step.id} accepts one of ${accepted.join(', ')}`;
    }
  }
  return null;
}

export function parseOptions(argv) {
  const options = {
    stepsPath: null, criterion: null, exe: null, profile: 'dev',
    updateBaseline: false, dryRun: false, json: false,
  };
  for (let index = 0; index < argv.length; index += 1) {
    const arg = argv[index];
    const value = () => {
      if (argv[index + 1] === undefined) throw new Error(`${arg} needs a value\n${USAGE}`);
      return argv[++index];
    };
    if (arg === '--steps') options.stepsPath = value();
    else if (arg === '--criterion') options.criterion = value();
    else if (arg === '--exe') options.exe = value();
    else if (arg === '--profile') options.profile = value();
    else if (arg === '--update-baseline') options.updateBaseline = true;
    else if (arg === '--dry-run') options.dryRun = true;
    else if (arg === '--json') options.json = true;
    else if (arg === '--help' || arg === '-h') options.help = true;
    else throw new Error(`unknown option ${arg}\n${USAGE}`);
  }
  if (options.help) return options;
  if (!options.stepsPath) throw new Error(`--steps is required\n${USAGE}`);
  if (!PROFILES.includes(options.profile)) throw new Error(`--profile must be one of ${PROFILES.join(', ')}`);
  if (options.criterion !== null) assertJudgementCriterion(options.criterion);
  return options;
}

/** Paths stay on this machine: summaries name the run folder relative to the repo. */
function relativeFor(dir) {
  return dir.startsWith(REPO_ROOT) ? dir.slice(REPO_ROOT.length).replace(/^[\\/]/, '').replace(/\\/g, '/') : basename(dir);
}

function printStep(summary, criterion) {
  const mode = summary.step.active ? 'active' : 'inactive';
  console.log(`step ${summary.step.id} (${mode}): ${summary.runs.length} run(s) -> ${summary.step.outDir}`);
  if (summary.runs.some((run) => run.report)) console.log(formatReportHeader());
  for (const run of summary.runs) {
    if (run.report) {
      console.log(formatReportRow(run.report));
      for (const line of formatReportNotes(run.report)) console.log(line);
      // An experience report carries the wall-clock kinds beside the frames;
      // firstWindow and switch are report-only until a budget is decided.
      if (run.report.wallClock) {
        for (const kind of WALL_KINDS) {
          const clock = run.report.wallClock[kind];
          const msOrDash = (ns) => (ns === null ? '-' : `${(ns / 1e6).toFixed(2)} ms`);
          console.log(
            `  ${run.label} wall ${kind}: ${clock.samples} sample(s), p95 ${msOrDash(clock.p95Ns)}, max ${msOrDash(clock.maxNs)}`
          );
        }
      }
    } else if (run.checks) {
      for (const check of run.checks) {
        console.log(`  ${run.label} ${check.label.padEnd(11)} ${check.status} - ${check.detail}`);
      }
      if (run.output) for (const line of run.output.split('\n')) console.log(`    ${line}`);
    } else {
      const code = run.exitCode === undefined ? '' : ` (exit ${run.exitCode})`;
      console.log(`${run.label.padEnd(14)} ${run.status}${code}${run.detail ? ` - ${run.detail}` : ''}`);
      if (run.output) for (const line of run.output.split('\n')) console.log(`    ${line}`);
    }
  }
  const judged = summary.step.type === 'frame-timing' || summary.step.type === 'experience';
  console.log(
    summary.overall
      ? `overall${judged ? ` (${criterion})` : ''}: ${summary.overall.verdict} - ${summary.overall.reason}`
      : `overall: pass --criterion to judge (one of ${EXPERIENCE_JUDGEMENT_CRITERIA.join(', ')})`,
  );
}

export async function main(argv) {
  const options = parseOptions(argv);
  if (options.help) {
    console.log(USAGE);
    return 0;
  }
  const { name, steps } = loadSteps(resolve(options.stepsPath));
  const gateProblem = options.criterion === null ? null : criterionGateProblem(options.criterion, steps);
  if (gateProblem) throw new Error(gateProblem);
  const exe = locateExe(options.exe, options.profile);
  if (options.dryRun) {
    for (const step of steps) {
      if (step.type === 'arch-scale') {
        console.log(
          `arch-scale ${step.id}: tiers ${step.fixtureSmall} -> ${step.fixtureLarge}, ` +
            `idle ${step.idleMs} ms, settle ${step.settleMs} ms, -> ${relativeFor(runFolder(step))}`
        );
        continue;
      }
      if (step.type === 'product-window') {
        console.log(
          `product-window ${step.id}${step.active ? ' [active]' : ''}: hold ${step.holdMs} ms, -> ${relativeFor(runFolder(step))}`
        );
        continue;
      }
      if (step.type === 'behavior') {
        const actions = step.actions ? `${step.actions.length} action(s)` : 'no actions';
        const expect = step.expect ? 'state expect' : 'no state expect';
        const baseline = step.baseline ? `baseline ${relativeFor(step.baseline)}` : 'no baseline';
        console.log(
          `behavior ${step.id}: ${step.runs} run(s), ${actions}, ${expect}, ${baseline}, -> ${relativeFor(runFolder(step))}`
        );
        continue;
      }
      if (step.type === 'experience') {
        console.log(
          `experience ${step.id}: ${step.runs} run(s), fixture ${step.fixture}, ` +
            `${step.calibrationMs}+${step.scenarioMs} ms, -> ${relativeFor(runFolder(step))}`
        );
        continue;
      }
      console.log(
        `${step.type} ${step.id}${step.active ? ' [active]' : ''}: ${step.runs} run(s), fixture ${step.fixture}, ` +
          `${step.warmupMs}+${step.calibrationMs}+${step.scenarioMs} ms, ${step.width}x${step.height}, -> ${relativeFor(runFolder(step))}`
      );
    }
    return 0;
  }
  if (!existsSync(exe)) throw new Error('the probe binary does not exist; build it with cargo build -p winds');

  const summaries = [];
  for (const step of steps) {
    if (step.type === 'arch-scale') {
      const { outDir, testId, runs, overall } = await runArchScaleStep(step, exe, name);
      const summary = { steps: name, step: { ...step, outDir: relativeFor(outDir) }, testId, runs, overall };
      writeFileSync(join(outDir, 'summary.json'), `${JSON.stringify(summary, null, 2)}\n`);
      summaries.push(summary);
      if (!options.json) printStep(summary, options.criterion);
      continue;
    }
    if (step.type === 'product-window') {
      const { outDir, testId, runs, overall } = await runProductStep(step, exe, name);
      const summary = { steps: name, step: { ...step, outDir: relativeFor(outDir) }, testId, runs, overall };
      writeFileSync(join(outDir, 'summary.json'), `${JSON.stringify(summary, null, 2)}\n`);
      summaries.push(summary);
      if (!options.json) printStep(summary, options.criterion);
      continue;
    }
    if (step.type === 'behavior') {
      const { outDir, testId, runs, overall } = await runBehaviorStep(step, exe, name, options.updateBaseline);
      const recorded = {
        ...step,
        outDir: relativeFor(outDir),
        baseline: step.baseline ? relativeFor(step.baseline) : null,
      };
      const summary = { steps: name, step: recorded, testId, runs, overall };
      writeFileSync(join(outDir, 'summary.json'), `${JSON.stringify(summary, null, 2)}\n`);
      summaries.push(summary);
      if (!options.json) printStep(summary, options.criterion);
      continue;
    }
    const { outDir, testId, runs } =
      step.type === 'experience' ? await runExperienceStep(step, exe, name) : await runStep(step, exe, name);
    const reports = runs.filter((run) => run.report).map((run) => run.report);
    const overall = options.criterion === null ? null : judgeRuns(reports, options.criterion, step.runs);
    const summary = { steps: name, step: { ...step, outDir: relativeFor(outDir) }, testId, runs, overall };
    writeFileSync(join(outDir, 'summary.json'), `${JSON.stringify(summary, null, 2)}\n`);
    summaries.push(summary);
    if (!options.json) printStep(summary, options.criterion);
  }
  if (options.json) console.log(JSON.stringify(summaries, null, 2));

  const verdicts = summaries.map((summary) => summary.overall?.verdict ?? 'INCOMPLETE');
  if (verdicts.every((verdict) => verdict === 'PASS')) return 0;
  if (verdicts.includes('FAIL')) return 1;
  return 2;
}

if (process.argv[1] && resolve(process.argv[1]).toLowerCase() === fileURLToPath(import.meta.url).toLowerCase()) {
  main(process.argv.slice(2))
    .then((code) => process.exit(code))
    .catch((error) => {
      console.error(`winds-probe: ${error.message}`);
      process.exit(3);
    });
}
