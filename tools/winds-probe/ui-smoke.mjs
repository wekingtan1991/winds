#!/usr/bin/env node
// Window probe: runs a JSON steps file against isolated instances of winds.
// Steps file: { "version": 1, "steps": [ ... ] }; step types are
// "frame-timing" and "product-window".
// A frame-timing step runs a `winds --perf-probe` build under a generated
// `winds-test-<...>` identity: it shows its window without taking focus, writes
// one trace per run and quits by itself. Step fields (defaults in parentheses):
//   id ("frame-timing"), fixture ("typical-500"), runs (3), warmupMs (1000),
//   calibrationMs (2500), scenarioMs (10000), width (1200), height (800),
//   active (false), outDir (.scratch/perf-runs/<stamp>-<id> in the repo).
// Traces are judged by scripts/lib/frame-timing.mjs. The overall verdict needs
// --criterion: only frameWork, drawDuration and dirtyToPresent are accepted;
// presentInterval is observation only (ADR-0006, as in tools/perf/frame-timing.mjs).
// `active: true` passes --probe-active so the window takes focus; per ADR-0006
// that session is a measurement failure, reserved for observation / retests.
// A product-window step drives the real product host under one isolated
// identity: the window opens and quits by itself, a second launch with the same
// identity is stopped by the single-instance lock, another identity opens
// its own window, and normally exited instances have already removed their own
// identity directories (the driver still cleans up in `finally` for killed
// runs). Fields: id ("product-window"), holdMs (2000), active (false),
// outDir. It never takes part in the --criterion verdict.
//
// Usage: node tools/winds-probe/ui-smoke.mjs --steps <steps-file> [--criterion <name>]
//        [--exe <path>] [--profile dev|quick|release] [--dry-run] [--json]
// Exit code: 0 PASS, 1 FAIL, 2 MEASURE-FAIL or INCOMPLETE, 3 usage or step error.
import { randomUUID } from 'node:crypto';
import { spawn, spawnSync } from 'node:child_process';
import { existsSync, mkdirSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { basename, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';
import { CRITERIA, analyzeTrace, judgeRuns, parseTrace } from '../../scripts/lib/frame-timing.mjs';
import { formatReportHeader, formatReportNotes, formatReportRow } from '../perf/frame-timing.mjs';

const REPO_ROOT = fileURLToPath(new URL('../..', import.meta.url)).replace(/[\\/]$/, '');
const PROBE_FLAG = '--perf-probe';
const PROFILES = ['dev', 'quick', 'release'];

/** The criteria an overall verdict may use; presentInterval is observation only. */
export const JUDGEMENT_CRITERIA = Object.freeze(CRITERIA.filter((criterion) => criterion !== 'presentInterval'));

const DEFAULTS = Object.freeze({
  id: 'frame-timing', fixture: 'typical-500', runs: 3, warmupMs: 1000,
  calibrationMs: 2500, scenarioMs: 10000, width: 1200, height: 800,
});
const PRODUCT_DEFAULTS = Object.freeze({ id: 'product-window', holdMs: 2000 });
const ACTIVE_FLAG = '--probe-active';
const WINDOW_OPENED = 'winds: product window opened';
const ALREADY_RUNNING = 'winds: another instance is already running';
const ID_PATTERN = /^[a-z0-9][a-z0-9-]{0,40}$/;

const USAGE =
  'Usage: node tools/winds-probe/ui-smoke.mjs --steps <steps-file> [--criterion <name>]\n' +
  '       [--exe <path>] [--profile dev|quick|release] [--dry-run] [--json]\n' +
  `  --criterion  one of ${JUDGEMENT_CRITERIA.join(', ')}; required for an overall verdict;\n` +
  '               presentInterval is observation only and cannot be used as a criterion';

/** Throws unless `criterion` is one of the three judgement criteria. */
export function assertJudgementCriterion(criterion) {
  if (JUDGEMENT_CRITERIA.includes(criterion)) return criterion;
  if (criterion === 'presentInterval') {
    throw new Error(`${criterion} is observation only (ADR-0006); choose one of ${JUDGEMENT_CRITERIA.join(', ')}`);
  }
  throw new Error(`unknown criterion ${JSON.stringify(criterion)}; expected one of ${JUDGEMENT_CRITERIA.join(', ')}`);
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
  if (raw?.type === 'product-window') return normalizeProductStep(raw, index);
  const where = `step ${index + 1}`;
  if (raw?.type !== 'frame-timing') {
    throw new Error(
      `${where}: unsupported step type ${JSON.stringify(raw?.type)}; ` +
        'only "frame-timing" and "product-window" are implemented'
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

/** Command-line arguments for one isolated product-window launch. */
export function productArgs(step) {
  const args = ['--probe-exit-ms', String(step.holdMs)];
  if (step.active) args.push(ACTIVE_FLAG);
  return args;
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
  return new Promise((done) => {
    let output = '';
    let timedOut = false;
    const child = spawn(exe, args, {
      env: { ...process.env, WINDS_TEST_ID: testId },
      stdio: ['ignore', 'pipe', 'pipe'],
      // CREATE_NO_WINDOW blocks focus activation on Windows, so an active
      // probe must be spawned without windowsHide.
      windowsHide: !active,
    });
    const collect = (chunk) => {
      output = (output + chunk.toString('utf8')).slice(-2000);
    };
    child.stdout.on('data', collect);
    child.stderr.on('data', collect);
    const timer = setTimeout(() => {
      timedOut = true;
      child.kill();
    }, timelineMs + 15000);
    child.on('error', (error) => {
      clearTimeout(timer);
      done({ timedOut, error: error.message, output });
    });
    child.on('close', (code) => {
      clearTimeout(timer);
      done({ timedOut, code, output });
    });
  });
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

async function runStep(step, exe, stepsName) {
  const localAppData = process.env.LOCALAPPDATA;
  if (!localAppData) throw new Error('%LOCALAPPDATA% is not set');
  const manifest = join(localAppData, 'Winds', 'perf-fixtures', step.fixture, 'manifest.json');
  if (!existsSync(manifest)) {
    throw new Error(`the ${step.fixture} fixture manifest does not exist; generate it with tools/perf/new-fixture.ps1`);
  }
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

// --- entry point -----------------------------------------------------------

export function parseOptions(argv) {
  const options = { stepsPath: null, criterion: null, exe: null, profile: 'dev', dryRun: false, json: false };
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
    } else {
      const code = run.exitCode === undefined ? '' : ` (exit ${run.exitCode})`;
      console.log(`${run.label.padEnd(14)} ${run.status}${code}${run.detail ? ` - ${run.detail}` : ''}`);
      if (run.output) for (const line of run.output.split('\n')) console.log(`    ${line}`);
    }
  }
  console.log(
    summary.overall
      ? `overall${summary.step.type === 'product-window' ? '' : ` (${criterion})`}: ${summary.overall.verdict} - ${summary.overall.reason}`
      : `overall: pass --criterion to judge (one of ${JUDGEMENT_CRITERIA.join(', ')})`,
  );
}

export async function main(argv) {
  const options = parseOptions(argv);
  if (options.help) {
    console.log(USAGE);
    return 0;
  }
  const { name, steps } = loadSteps(resolve(options.stepsPath));
  const exe = locateExe(options.exe, options.profile);
  if (options.dryRun) {
    for (const step of steps) {
      if (step.type === 'product-window') {
        console.log(
          `product-window ${step.id}${step.active ? ' [active]' : ''}: hold ${step.holdMs} ms, -> ${relativeFor(runFolder(step))}`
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
    if (step.type === 'product-window') {
      const { outDir, testId, runs, overall } = await runProductStep(step, exe, name);
      const summary = { steps: name, step: { ...step, outDir: relativeFor(outDir) }, testId, runs, overall };
      writeFileSync(join(outDir, 'summary.json'), `${JSON.stringify(summary, null, 2)}\n`);
      summaries.push(summary);
      if (!options.json) printStep(summary, options.criterion);
      continue;
    }
    const { outDir, testId, runs } = await runStep(step, exe, name);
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
