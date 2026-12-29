#!/usr/bin/env node
// Rolling baseline and regression verdict for the frame-timing layers of
// ADR-0006 (docs/adr/0006-performance-methodology.md). The verdict logic
// lives in scripts/lib/perf-judge.mjs; this entry point runs sessions and
// keeps the baseline records.
//
// A baseline record holds the median p95 of one criterion over a session of
// at least five probe runs on this machine, with the fixture, build profile,
// operating system and machine it belongs to. It stays in a local fixed
// location and never enters the repository. A check session is judged with a
// three-state verdict: REGRESSED (a regression red: exclude baseline failure,
// then fix and open a tracking ticket), STABLE (the session rolls the
// baseline forward automatically) or INVALID (the baseline is missing or does
// not match the context; reset it, and nothing counts as red or green until
// then). A session outside the noise band is a measurement failure.
//
// Usage:
//   node tools/perf/regression.mjs generate --criterion <name> [options]
//   node tools/perf/regression.mjs check    --criterion <name> [options]
//   node tools/perf/regression.mjs reset    --criterion <name> [options]
//   node tools/perf/regression.mjs judge    --criterion <name> --traces <a.json,b.json> [options]
//
// Options:
//   --profile dev|quick|release  build profile the baseline belongs to (dev)
//   --fixture <name>             fixture profile (typical-500)
//   --runs <n>                   probe runs of one session (5, at least 5,
//                                at most 8; top-up runs extend an unstable
//                                session to 8 before it fails)
//   --traces <a.json,...>        judge only: existing traces instead of a
//                                session (judge command only)
//   --exe <path>                 probe executable override
//   --json                       print the result as json
//
// Exit codes: 0 STABLE (check/judge) or recorded (generate/reset),
// 1 REGRESSED, 2 INVALID or MEASURE-FAIL, 3 usage error.
import { existsSync, mkdirSync, readFileSync, writeFileSync } from 'node:fs';
import os from 'node:os';
import { join, resolve } from 'node:path';
import { spawnSync } from 'node:child_process';
import { fileURLToPath } from 'node:url';
import { assertCriterion, analyzeTrace, parseTrace } from '../../scripts/lib/frame-timing.mjs';
import {
  ARCH_TIERS,
  BASELINE_VERSION,
  baselineContextProblems,
  baselineFileStem,
  createBaseline,
  engineIdentity,
  judgeRegression,
  median,
  relativeRange,
  sessionUsable,
  updateBaseline,
} from '../../scripts/lib/perf-judge.mjs';
import { fixtureCount, fixturesRoot, locateExe } from '../winds-probe/ui-smoke.mjs';

const REPO_ROOT = fileURLToPath(new URL('../..', import.meta.url)).replace(/[\\/]$/, '');
const PROFILES = ['dev', 'quick', 'release'];
const JUDGEMENT_CRITERIA = ['frameWork', 'drawDuration', 'dirtyToPresent'];
const MAX_SESSION_RUNS = 8;

const USAGE =
  'Usage: node tools/perf/regression.mjs <generate|check|reset|judge> --criterion <name> [options]\n' +
  `  --criterion  one of ${JUDGEMENT_CRITERIA.join(', ')}; presentInterval is observation only\n` +
  '  --profile    dev|quick|release (default dev)\n' +
  '  --fixture    fixture profile (default typical-500)\n' +
  '  --runs       session runs, 5 to 8 (default 5; unstable sessions top up to 8)\n' +
  '  --traces     comma-separated trace paths (judge only)\n' +
  '  --exe        probe executable override\n' +
  '  --json       print the result as json';

/** The local fixed location of the baseline records. */
export function baselinesRoot() {
  const localAppData = process.env.LOCALAPPDATA;
  if (!localAppData) throw new Error('%LOCALAPPDATA% is not set');
  return join(localAppData, 'Winds', 'perf-baselines');
}

/**
 * The machine identity a baseline binds to. Baselines stay local and private;
 * the identity is what makes "same machine" checkable.
 */
export function machineIdentity() {
  const query = spawnSync(
    'reg',
    ['query', 'HKLM\\SOFTWARE\\Microsoft\\Cryptography', '/v', 'MachineGuid'],
    { encoding: 'utf8', windowsHide: true }
  );
  const match = query.status === 0 ? String(query.stdout).match(/MachineGuid\s+REG_SZ\s+(\S+)/) : null;
  return { machine: match ? match[1] : 'unknown', os: os.release(), arch: os.arch() };
}

/** Fixture seed from the generated manifest. */
function fixtureSeed(fixture) {
  const manifestPath = join(fixturesRoot(), fixture, 'manifest.json');
  if (!existsSync(manifestPath)) {
    throw new Error(`the ${fixture} fixture manifest does not exist; generate it with tools/perf/new-fixture.ps1`);
  }
  const manifest = JSON.parse(readFileSync(manifestPath, 'utf8'));
  if (!Number.isInteger(manifest.seed)) {
    throw new Error(`the ${fixture} fixture manifest has no seed`);
  }
  return manifest.seed;
}

export function parseOptions(argv) {
  const options = {
    command: null, criterion: null, profile: 'dev', fixture: ARCH_TIERS.small.fixture,
    runs: 5, traces: null, exe: null, json: false,
  };
  const commands = ['generate', 'check', 'reset', 'judge'];
  for (let index = 0; index < argv.length; index += 1) {
    const arg = argv[index];
    const value = () => {
      if (argv[index + 1] === undefined) throw new Error(`${arg} needs a value\n${USAGE}`);
      return argv[++index];
    };
    if (options.command === null && commands.includes(arg)) options.command = arg;
    else if (arg === '--criterion') options.criterion = value();
    else if (arg === '--profile') options.profile = value();
    else if (arg === '--fixture') options.fixture = value();
    else if (arg === '--runs') options.runs = Number(value());
    else if (arg === '--traces') options.traces = value();
    else if (arg === '--exe') options.exe = value();
    else if (arg === '--json') options.json = true;
    else if (arg === '--help' || arg === '-h') options.help = true;
    else throw new Error(`unknown argument ${arg}\n${USAGE}`);
  }
  if (options.help) return options;
  if (!options.command) throw new Error(`the command is required: ${commands.join(', ')}\n${USAGE}`);
  if (!options.criterion) throw new Error(`--criterion is required for the overall verdict\n${USAGE}`);
  assertCriterion(options.criterion);
  if (options.criterion === 'presentInterval') {
    throw new Error('presentInterval is observation only (ADR-0006); choose a judgement criterion');
  }
  if (!JUDGEMENT_CRITERIA.includes(options.criterion)) {
    throw new Error(`--criterion must be one of ${JUDGEMENT_CRITERIA.join(', ')}`);
  }
  if (!PROFILES.includes(options.profile)) throw new Error(`--profile must be one of ${PROFILES.join(', ')}`);
  if (!Number.isInteger(options.runs) || options.runs < 5 || options.runs > MAX_SESSION_RUNS) {
    throw new Error(`--runs must be between 5 and ${MAX_SESSION_RUNS}`);
  }
  return options;
}

/** Reads the baseline record for `key`, or null when none exists. */
export function loadBaseline(key) {
  const path = join(baselinesRoot(), baselineFileStem(key));
  if (!existsSync(path)) return null;
  try {
    return JSON.parse(readFileSync(path, 'utf8'));
  } catch {
    return { version: 0, status: 'unreadable', key: null, identity: null, engine: null, history: [] };
  }
}

/** Writes a baseline record through its exact file name. */
export function saveBaseline(record, key) {
  const root = baselinesRoot();
  mkdirSync(root, { recursive: true });
  writeFileSync(join(root, baselineFileStem(key)), `${JSON.stringify(record, null, 2)}\n`);
}

/** p95 of `criterion` for one trace file, or null when the trace is missing. */
export function traceP95(path, criterion) {
  if (!existsSync(path)) return null;
  return analyzeTrace(parseTrace(readFileSync(path, 'utf8')), 'session').scenario.metrics[criterion].p95Ns;
}

function stamp() {
  return new Date().toISOString().replace(/[-:]/g, '').replace(/\..+/, '').replace('T', '-');
}

/**
 * Runs one probe session through the window probe and returns the criterion
 * p95 values. An unstable session is topped up once to the session maximum
 * before it counts as a measurement failure.
 */
export function runSession(options) {
  const exe = locateExe(options.exe, options.profile);
  if (!existsSync(exe)) throw new Error('the probe binary does not exist; build it with cargo build -p winds');
  const samplesNs = [];
  let runsLeft = options.runs;
  let runIndex = 0;
  while (true) {
    const runDir = join(REPO_ROOT, '.scratch', 'perf-runs', `${stamp()}-regression-${runIndex}`);
    mkdirSync(runDir, { recursive: true });
    const stepsPath = join(runDir, 'steps.json');
    const steps = `{"version":1,"steps":[{"type":"frame-timing","id":"regression","fixture":"${options.fixture}","runs":${runsLeft},"outDir":"${runDir.split('\\').join('/')}"}]}`;
    writeFileSync(stepsPath, steps);
    const probeArgs = [
      join(REPO_ROOT, 'tools', 'winds-probe', 'ui-smoke.mjs'),
      '--steps', stepsPath,
      '--profile', options.profile,
    ];
    if (options.exe) probeArgs.push('--exe', options.exe);
    const result = spawnSync('node', probeArgs, { stdio: 'inherit', windowsHide: true });
    // Without --criterion the probe stays a data run and exits 2 by design.
    if (result.error || (result.status !== 0 && result.status !== 2)) {
      return {
        samplesNs,
        usable: { ok: false, reason: `the probe session failed with exit code ${result.status ?? 'spawn error'}` },
      };
    }
    for (let run = 1; run <= runsLeft; run += 1) {
      const p95 = traceP95(join(runDir, `run${run}.json`), options.criterion);
      if (p95 === null) {
        return { samplesNs, usable: { ok: false, reason: `run${run} produced no trace` } };
      }
      samplesNs.push(p95);
    }
    const usable = sessionUsable(samplesNs);
    if (usable.ok || samplesNs.length >= MAX_SESSION_RUNS) {
      return { samplesNs, usable };
    }
    runIndex += 1;
    runsLeft = MAX_SESSION_RUNS - samplesNs.length;
  }
}

function contextOf(options) {
  return {
    key: {
      fixture: options.fixture,
      count: fixtureCount(options.fixture),
      seed: fixtureSeed(options.fixture),
      buildProfile: options.profile,
      criterion: options.criterion,
    },
    identity: machineIdentity(),
    engine: engineIdentity(),
  };
}

function printVerdict(options, context, session, verdict, record, updated) {
  const key = baselineFileStem(context.key);
  if (options.json) {
    console.log(
      JSON.stringify(
        {
          command: options.command,
          criterion: options.criterion,
          profile: options.profile,
          fixture: options.fixture,
          baseline: key,
          samplesNs: session?.samplesNs ?? [],
          medianNs: session && session.samplesNs.length ? Math.round(median(session.samplesNs)) : null,
          verdict: verdict?.verdict ?? null,
          reasons: verdict?.reasons ?? [],
          updated: Boolean(updated),
          recordVersion: record?.version ?? null,
          baselineVersion: BASELINE_VERSION,
        },
        null,
        2
      )
    );
    return;
  }
  console.log(`baseline ${key}`);
  if (session) {
    const middle = session.samplesNs.length ? (median(session.samplesNs) / 1e6).toFixed(2) : '-';
    const range = session.samplesNs.length ? (relativeRange(session.samplesNs) * 100).toFixed(1) + '%' : '-';
    console.log(`session: ${session.samplesNs.length} run(s), median of p95 ${middle} ms, range ${range}`);
  }
  if (verdict) {
    for (const reason of verdict.reasons) console.log(`  ${reason}`);
  }
  if (updated) console.log('  the baseline rolled forward to this session (STABLE).');
}

function fail(message) {
  console.error(`regression: ${message}`);
  return 3;
}

export function main(argv) {
  const options = parseOptions(argv);
  if (options.help) {
    console.log(USAGE);
    return 0;
  }
  const context = contextOf(options);

  if (options.command === 'judge') {
    if (!options.traces) throw new Error('judge needs --traces\n' + USAGE);
    const samplesNs = options.traces
      .split(',')
      .map((path) => path.trim())
      .filter(Boolean)
      .map((path) => traceP95(resolve(path), options.criterion));
    if (samplesNs.some((p95) => p95 === null)) {
      throw new Error('one of the traces is missing or unreadable');
    }
    const record = loadBaseline(context.key);
    const verdict = judgeRegression({ record, samplesNs, context });
    if (verdict.verdict === 'STABLE' && record) {
      saveBaseline(updateBaseline(record, { samplesNs, atUtc: new Date().toISOString() }), context.key);
    }
    printVerdict(options, context, { samplesNs }, verdict, record, verdict.verdict === 'STABLE');
    return { REGRESSED: 1, STABLE: 0, INVALID: 2, 'MEASURE-FAIL': 2 }[verdict.verdict];
  }

  const record = loadBaseline(context.key);
  if (options.command === 'generate' && record && baselineContextProblems(record, context).length === 0) {
    return fail(
      'an active baseline already exists for this context; use reset to replace it or check to judge against it'
    );
  }

  const session = runSession(options);
  if (!session.usable.ok) {
    printVerdict(options, context, session, { verdict: 'MEASURE-FAIL', reasons: [session.usable.reason] }, record, false);
    return 2;
  }

  if (options.command === 'check') {
    const verdict = judgeRegression({ record, samplesNs: session.samplesNs, context });
    if (verdict.verdict === 'STABLE' && record) {
      saveBaseline(updateBaseline(record, { samplesNs: session.samplesNs, atUtc: new Date().toISOString() }), context.key);
    }
    if (verdict.verdict === 'INVALID') {
      verdict.reasons.push(`reset the baseline with: node tools/perf/regression.mjs reset --criterion ${options.criterion} --profile ${options.profile}`);
    }
    if (verdict.verdict === 'REGRESSED') {
      verdict.reasons.push('a regression red is opened as a tracking ticket after baseline failure is excluded (ADR-0006).');
    }
    printVerdict(options, context, session, verdict, record, verdict.verdict === 'STABLE');
    return { REGRESSED: 1, STABLE: 0, INVALID: 2, 'MEASURE-FAIL': 2 }[verdict.verdict];
  }

  const previous = record && record.medianNs !== undefined ? { medianNs: record.medianNs, status: record.status ?? 'unknown' } : null;
  const trigger = options.command === 'reset' ? 'reset' : 'generate';
  const next = createBaseline({
    key: context.key,
    identity: context.identity,
    engine: context.engine,
    samplesNs: session.samplesNs,
    atUtc: new Date().toISOString(),
    trigger,
    previous,
  });
  saveBaseline(next, context.key);
  printVerdict(options, context, session, { verdict: 'STABLE', reasons: [`baseline recorded (${trigger}).`] }, next, false);
  return 0;
}

/** Whether this module was started as the entry point. */
function isEntryPoint(entry) {
  if (!entry) return false;
  return resolve(entry).toLowerCase() === fileURLToPath(import.meta.url).toLowerCase();
}

if (isEntryPoint(process.argv[1])) {
  try {
    process.exit(main(process.argv.slice(2)));
  } catch (error) {
    console.error(`regression: ${error.message}`);
    process.exit(3);
  }
}
