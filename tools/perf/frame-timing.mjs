#!/usr/bin/env node
// Frame-timing verdicts for probe traces. The method and the thresholds live
// in scripts/lib/frame-timing.mjs; this entry point only prints them.
//
// Usage:
//   node tools/perf/frame-timing.mjs <trace.json> [...] [--criterion <name>] [--runs N] [--json]
//
// Every criterion is reported for every run. The overall verdict needs
// --criterion: which definition of "frame timing" the acceptance line means is
// a decision recorded in ADR-0001 and ADR-0006, not a default of this tool.
// `presentInterval` is observation only (ADR-0006).
//
// Exit code: 0 PASS, 1 FAIL, 2 MEASURE-FAIL or INCOMPLETE, 3 usage error.
import { readFileSync } from 'node:fs';
import { basename, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';
import { CRITERIA, WALL_CRITERIA, analyzeTrace, assertCriterion, judgeRuns, parseTrace } from '../../scripts/lib/frame-timing.mjs';

// The criteria an overall verdict may use; presentInterval is observation
// only. pageFill judges experience traces: a synthetic trace measured no page
// fills, so its page-fill verdict is a measurement failure.
const JUDGEMENT_CRITERIA = [...CRITERIA.filter((criterion) => criterion !== 'presentInterval'), ...WALL_CRITERIA];

const USAGE =
  'Usage: node tools/perf/frame-timing.mjs <trace.json> [...] [--criterion <name>] [--runs N] [--json]\n' +
  `  --criterion  one of ${JUDGEMENT_CRITERIA.join(', ')}; required for the overall verdict; presentInterval is observation only\n` +
  '  --runs       consecutive runs the overall verdict needs (default 3)\n' +
  '  --json       print the reports and the overall verdict as json';

/** Milliseconds with two decimals, right-aligned; a dash when absent. */
export function ms(ns) {
  return ns === null || ns === undefined ? '     -' : (ns / 1e6).toFixed(2).padStart(6);
}

const ABBREV = { PASS: 'pass', FAIL: 'FAIL', 'MEASURE-FAIL': 'meas' };

/** One line per run; labels are names, never paths. */
export function formatReportRow(report) {
  const { calibration, scenario } = report;
  const metrics = scenario.metrics;
  return [
    report.label.padEnd(14),
    calibration.method.padEnd(13),
    `${calibration.hz} Hz`.padStart(6),
    ms(report.limitNs),
    String(scenario.frames).padStart(6),
    scenario.framesPerSecond.toFixed(1).padStart(6),
    ms(metrics.frameWork.p95Ns),
    ms(metrics.drawDuration.p95Ns),
    ms(metrics.dirtyToPresent.p95Ns),
    ms(metrics.presentInterval.p95Ns),
    String(scenario.droppedIntervals).padStart(5),
    CRITERIA.map((criterion) => ABBREV[report.verdicts[criterion]]).join(' '),
  ].join(' ');
}

export function formatReportHeader() {
  return ['run'.padEnd(14), 'calibration'.padEnd(13), 'refresh'.padStart(6), 'limit'.padStart(6), 'frames'.padStart(6), 'fps'.padStart(6), 'work'.padStart(6), 'draw'.padStart(6), 'd2p'.padStart(6), 'itv'.padStart(6), 'drop'.padStart(5), 'work draw d2p itv'].join(' ');
}

export function formatReportNotes(report) {
  const lines = [];
  for (const reason of report.calibration.reasons) lines.push(`  calibration: ${reason}`);
  for (const problem of report.validity.problems) lines.push(`  problem: ${problem}`);
  for (const warning of report.validity.warnings) lines.push(`  note: ${warning}`);
  return lines;
}

/** Reads and analyzes traces; a trace that cannot be read stops the run. */
export function loadReports(paths) {
  const reports = [];
  for (const path of paths) {
    const label = basename(path).replace(/\.json$/i, '');
    reports.push(analyzeTrace(parseTrace(readFileSync(path, 'utf8')), label));
  }
  return reports;
}

export function main(argv) {
  const paths = [];
  let criterion = null;
  let runs = 3;
  let json = false;
  for (let index = 0; index < argv.length; index += 1) {
    const arg = argv[index];
    if (arg === '--criterion') criterion = argv[++index];
    else if (arg === '--runs') runs = Number(argv[++index]);
    else if (arg === '--json') json = true;
    else if (arg === '--help' || arg === '-h') {
      console.log(USAGE);
      return 0;
    } else if (arg === undefined || arg.startsWith('--')) throw new Error(`unknown option ${arg ?? argv[index - 1]}`);
    else paths.push(arg);
  }
  if (!paths.length) throw new Error(`no traces given\n${USAGE}`);
  if (criterion !== null) assertCriterion(criterion);
  if (criterion === 'presentInterval') throw new Error('presentInterval is observation only (ADR-0006); choose a judgement criterion');

  const reports = loadReports(paths);
  const overall = criterion === null ? null : judgeRuns(reports, criterion, runs);
  if (json) {
    console.log(JSON.stringify({ criterion, reports, overall }, null, 2));
  } else {
    console.log(formatReportHeader());
    for (const report of reports) {
      console.log(formatReportRow(report));
      for (const line of formatReportNotes(report)) console.log(line);
    }
    if (overall) console.log(`overall (${criterion}, last ${runs} run${runs === 1 ? '' : 's'}): ${overall.verdict} - ${overall.reason}`);
    else console.log(`overall: pass --criterion to judge (one of ${JUDGEMENT_CRITERIA.join(', ')})`);
  }
  if (!overall) return 2;
  return { PASS: 0, FAIL: 1, 'MEASURE-FAIL': 2, INCOMPLETE: 2 }[overall.verdict];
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
    console.error(`frame-timing: ${error.code ? 'cannot read trace' : error.message}`);
    process.exit(3);
  }
}
