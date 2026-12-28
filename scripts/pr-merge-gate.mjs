#!/usr/bin/env node
// Production CLI entry for the PR merge gate. Thin I/O wrapper around
// scripts/lib/pr-merge-gate.mjs; all decisions stay in the pure module.
// Subcommands:
//   check <PR号>                                  evaluate gates, print JSON report (no merge)
//   authorize <票号> [--ttl-minutes <N>]            write a per-ticket local merge authorization
//   review <PR号> <pass|changes-requested> <正文文件> publish a COMMENT review bound to current head
//   merge <PR号>                                  under global lock, re-verify and squash-merge
import { spawnSync } from 'node:child_process';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import {
  AUTH_FILE,
  LOCK_FILE,
  authorizationDecision,
  evaluateGate,
  lockDecision,
  mergeCommand,
  mergeSucceeded,
  parseLockOwner,
  parseWindsMeta,
} from './lib/pr-merge-gate.mjs';
import { gateDir } from './lib/worktree.mjs';

const USAGE = `Usage:
  node scripts/pr-merge-gate.mjs check <PR号>
  node scripts/pr-merge-gate.mjs authorize <票号> [--ttl-minutes <分钟>]
  node scripts/pr-merge-gate.mjs review <PR号> <pass|changes-requested> <正文文件>
  node scripts/pr-merge-gate.mjs merge <PR号>`;

const OPTIONS = { encoding: 'utf8', maxBuffer: 64 * 1024 * 1024, windowsHide: true, shell: false };
const TICKET = /^[A-Z]+-\d+$/;
const LOCK_STALE_MS = 10 * 60 * 1000;
const HEARTBEAT_MS = 15 * 1000;
const DEFAULT_AUTH_TTL_MINUTES = 120;

class ExitSignal extends Error {
  constructor(exitCode) {
    super(`exit:${exitCode}`);
    this.exitCode = exitCode;
  }
}

function printUsageError(message) {
  if (message) console.error(`pr-merge-gate: ${message}`);
  console.error(USAGE);
  throw new ExitSignal(2);
}

function run(cmd, args) {
  const result = spawnSync(cmd, args, OPTIONS);
  if (result.error) throw new Error(`cannot start ${cmd}: ${result.error.message}`);
  return result;
}

function okOutput(cmd, args) {
  const result = run(cmd, args);
  if (result.status !== 0) {
    throw new Error(`${cmd} ${args.join(' ')} failed: ${String(result.stderr).trim()}`);
  }
  return String(result.stdout).trim();
}

const ghJson = (args) => JSON.parse(okOutput('gh', args));
const isPrNumber = (value) => /^\d+$/.test(value ?? '') && Number(value) > 0;
const isTicket = (value) => typeof value === 'string' && TICKET.test(value);

function gatePaths() {
  const localAppData = process.env.LOCALAPPDATA || path.join(os.homedir(), 'AppData', 'Local');
  const dir = gateDir(localAppData);
  fs.mkdirSync(dir, { recursive: true });
  return { dir, lock: path.join(dir, LOCK_FILE), auth: path.join(dir, AUTH_FILE), audit: path.join(dir, 'audit.jsonl') };
}

function writeJsonAtomic(file, value) {
  const tmp = `${file}.${process.pid}.tmp`;
  fs.writeFileSync(tmp, `${JSON.stringify(value, null, 2)}\n`, 'utf8');
  fs.renameSync(tmp, file);
}

function readJsonIfExists(file) {
  if (!fs.existsSync(file)) return null;
  try {
    return JSON.parse(fs.readFileSync(file, 'utf8'));
  } catch {
    return null;
  }
}

function appendAudit(file, entry) {
  fs.appendFileSync(file, `${JSON.stringify({ at: new Date().toISOString(), ...entry })}\n`, 'utf8');
}

function pidAlive(pid) {
  if (!Number.isInteger(pid) || pid <= 0) return undefined;
  if (pid === process.pid) return true;
  try {
    process.kill(pid, 0);
    return true;
  } catch (error) {
    return error?.code === 'ESRCH' ? false : true;
  }
}

function acquireLock(lockPath) {
  for (let attempt = 0; attempt < 3; attempt++) {
    try {
      const fd = fs.openSync(lockPath, 'wx');
      fs.writeFileSync(fd, JSON.stringify({ pid: process.pid, startedAt: new Date().toISOString() }), 'utf8');
      fs.closeSync(fd);
      const heartbeat = setInterval(() => {
        try {
          const now = new Date();
          fs.utimesSync(lockPath, now, now);
        } catch {
          // Lock path removed externally; gate 7 still pins the merge head.
        }
      }, HEARTBEAT_MS);
      heartbeat.unref();
      return () => {
        clearInterval(heartbeat);
        try {
          const raw = fs.readFileSync(lockPath, 'utf8');
          if (parseLockOwner(raw)?.pid === process.pid) fs.rmSync(lockPath, { force: true });
        } catch {
          // Lock already gone; nothing left to release.
        }
      };
    } catch (error) {
      if (error?.code !== 'EEXIST') throw error;
      const exists = fs.existsSync(lockPath);
      const ageMs = exists ? Date.now() - fs.statSync(lockPath).mtimeMs : Infinity;
      let owner = null;
      try {
        owner = parseLockOwner(fs.readFileSync(lockPath, 'utf8'));
      } catch {
        // Lock vanished between stat and read: retry acquisition.
        continue;
      }
      const decision = lockDecision({
        exists: true,
        ageMs,
        staleMs: LOCK_STALE_MS,
        pidAlive: owner ? pidAlive(owner.pid) : undefined,
      });
      if (!decision.allowed) throw new Error(`${decision.reason}（${lockPath}）`);
      // Move the stale lock to a private tombstone before deleting it so a
      // concurrent reclaimer cannot delete a lock that another process just
      // re-created at lockPath.
      const tomb = `${lockPath}.stale.${process.pid}`;
      try {
        fs.renameSync(lockPath, tomb);
      } catch {
        // Lock vanished or was replaced between read and rename: retry.
        continue;
      }
      const sameOwner = (() => {
        try {
          const nowPid = parseLockOwner(fs.readFileSync(tomb, 'utf8'))?.pid ?? null;
          return nowPid === (owner?.pid ?? null);
        } catch {
          return false;
        }
      })();
      if (sameOwner) {
        try { fs.rmSync(tomb, { force: true }); } catch { /* next loop retries creation */ }
      } else {
        // Someone replaced the lock with a different owner's lock: restore it
        // if lockPath is still free and back off instead of breaking in.
        if (!fs.existsSync(lockPath)) {
          try { fs.renameSync(tomb, lockPath); } catch { /* lockPath re-taken */ }
        }
        throw new Error(`全局合并锁被其它进程接管（${lockPath}）`);
      }
    }
  }
  throw new Error('全局合并锁回收竞争失败');
}

function apiArray(endpoint, key) {
  const parsed = JSON.parse(okOutput('gh', ['api', '--paginate', '--slurp', endpoint]));
  const chunks = Array.isArray(parsed) ? parsed : [];
  return chunks.flatMap((chunk) => (key ? chunk?.[key] ?? [] : chunk ?? []));
}

function loadPr(prNumber) {
  const pr = ghJson([
    'pr', 'view', String(prNumber),
    '--json', 'number,state,isDraft,baseRefName,headRefName,headRefOid,title,body,mergeable,mergeStateStatus,headRepository,headRepositoryOwner',
  ]);
  const repoName = typeof pr.headRepository === 'string' ? pr.headRepository : pr.headRepository?.name;
  return {
    number: pr.number,
    state: pr.state,
    isDraft: pr.isDraft,
    baseRefName: pr.baseRefName,
    headRefName: pr.headRefName,
    headRefOid: pr.headRefOid,
    title: pr.title,
    body: pr.body,
    mergeable: pr.mergeable,
    mergeStateStatus: pr.mergeStateStatus,
    headRepository: `${pr.headRepositoryOwner?.login ?? ''}/${repoName ?? ''}`,
  };
}

function loadRepoSlug() {
  return okOutput('gh', ['repo', 'view', '--json', 'nameWithOwner', '-q', '.nameWithOwner']);
}

function collectGateInput(prNumber, pr, preMergeHeadSha, meta) {
  const repo = loadRepoSlug();
  const head = pr.headRefOid;
  const compare = ghJson(['api', `repos/${repo}/compare/main...${head}`]);
  const reviews = apiArray(`repos/${repo}/pulls/${prNumber}/reviews`, null)
    .slice()
    .sort((a, b) => Number(a.id) - Number(b.id))
    .map((r) => ({ commitId: r.commit_id, body: r.body }));
  const checks = apiArray(`repos/${repo}/commits/${head}/check-runs?per_page=100`, 'check_runs')
    .slice()
    .sort((a, b) => Number(a.id) - Number(b.id))
    .map((c) => ({ name: c.name, status: c.status, conclusion: c.conclusion }));
  const dependencies = (meta?.dependsOn ?? []).map((number) => {
    try {
      return ghJson(['pr', 'view', String(number), '--json', 'number,state']);
    } catch {
      return { number, state: 'UNKNOWN' };
    }
  });
  return { repo, behindBy: compare.behind_by, reviews, checks, dependencies, preMergeHeadSha, pr };
}

// Report and unwind via ExitSignal instead of process.exit() so enclosing
// `finally` blocks (notably lock release in runMerge) always run first.
function reportAndStop(report, exitCode) {
  process.stdout.write(`${JSON.stringify(report, null, 2)}\n`);
  if (exitCode !== 0) {
    for (const blocker of report.blockers ?? []) console.error(`blocker: ${blocker}`);
  }
  throw new ExitSignal(exitCode);
}

function runCheck(prNumber) {
  const pr = loadPr(prNumber);
  const meta = parseWindsMeta(pr.body);
  const input = collectGateInput(prNumber, pr, pr.headRefOid, meta);
  const result = evaluateGate(input);
  reportAndStop({ mode: 'check', ok: result.ok, pr: prNumber, head: pr.headRefOid, blockers: result.blockers }, result.ok ? 0 : 1);
}

function runAuthorize(ticket, ttlMinutes) {
  const now = Date.now();
  const paths = gatePaths();
  writeJsonAtomic(paths.auth, {
    ticket,
    createdAt: new Date(now).toISOString(),
    expiresAt: new Date(now + ttlMinutes * 60 * 1000).toISOString(),
  });
  reportAndStop({ ok: true, ticket, expiresAt: new Date(now + ttlMinutes * 60 * 1000).toISOString() }, 0);
}

function runReview(prNumber, verdict, bodyFile) {
  if (!fs.existsSync(bodyFile)) printUsageError(`评审正文文件不存在：${bodyFile}`);
  const head = ghJson(['pr', 'view', String(prNumber), '--json', 'headRefOid']).headRefOid;
  const raw = fs.readFileSync(bodyFile, 'utf8').replace(/<!--\s*winds-review:[\s\S]*?-->/g, '').trim();
  const lines = raw ? raw.split(/\r?\n/) : [verdict];
  const first = lines[0].trim();
  const body = `${first || verdict}\n<!-- winds-review: {"verdict":"${verdict}","head":"${head}"} -->\n${lines.slice(1).join('\n').trim()}\n`;
  const repo = loadRepoSlug();
  const created = ghJson([
    'api', '-X', 'POST', `repos/${repo}/pulls/${prNumber}/reviews`,
    '-f', 'event=COMMENT', '-f', `commit_id=${head}`, '-f', `body=${body}`,
  ]);
  // Use the created review's own server-returned commit_id; querying only the
  // newest review overall can misattribute a concurrently posted review.
  const serverCommit = String(created?.commit_id ?? '').toLowerCase();
  const ok = Boolean(created?.id) && serverCommit === head.toLowerCase();
  reportAndStop({
    ok,
    reviewId: created?.id ?? null,
    commitId: serverCommit,
    expectedHead: head,
    verdict,
  }, ok ? 0 : 1);
}

function runMerge(prNumber) {
  const paths = gatePaths();
  const initialPr = loadPr(prNumber);
  let initialMeta;
  try {
    initialMeta = parseWindsMeta(initialPr.body);
  } catch (error) {
    reportAndStop({ mode: 'merge', ok: false, blockers: [`闸门 2：${error.message}`] }, 1);
  }
  const preAuth = authorizationDecision({
    auth: readJsonIfExists(paths.auth),
    ticket: initialMeta.ticket,
    nowMs: Date.now(),
  });
  if (!preAuth.ok) reportAndStop({ mode: 'merge', ok: false, blockers: [preAuth.reason] }, 1);

  let release;
  try {
    release = acquireLock(paths.lock);
  } catch (error) {
    reportAndStop({ mode: 'merge', ok: false, blockers: [error.message] }, 1);
  }
  try {
    // Gather fresh PR data under the lock, then read head once more at the gate boundary.
    const pr = loadPr(prNumber);
    const meta = parseWindsMeta(pr.body);
    const lockedAuth = authorizationDecision({
      auth: readJsonIfExists(paths.auth),
      ticket: meta.ticket,
      nowMs: Date.now(),
    });
    const preMergeHeadSha = ghJson(['pr', 'view', String(prNumber), '--json', 'headRefOid']).headRefOid;
    const input = collectGateInput(prNumber, pr, preMergeHeadSha, meta);
    const result = evaluateGate(input);
    const blockers = [...result.blockers];
    if (!lockedAuth.ok) blockers.push(lockedAuth.reason);

    if (blockers.length > 0) {
      appendAudit(paths.audit, { pr: prNumber, head: pr.headRefOid, ticket: meta.ticket, result: 'blocked', blockers });
      reportAndStop({ mode: 'merge', ok: false, pr: prNumber, head: pr.headRefOid, blockers }, 1);
    }

    const args = mergeCommand(prNumber, pr.headRefOid);
    const mergedRun = run('gh', args.slice(1));
    if (mergedRun.status !== 0) {
      const reason = `gh pr merge failed: ${String(mergedRun.stderr).trim()}`;
      appendAudit(paths.audit, { pr: prNumber, head: pr.headRefOid, ticket: meta.ticket, result: 'merge-error', reason });
      reportAndStop({ mode: 'merge', ok: false, pr: prNumber, head: pr.headRefOid, blockers: [reason] }, 1);
    }
    const finalState = okOutput('gh', ['pr', 'view', String(prNumber), '--json', 'state', '-q', '.state']);
    const confirmed = mergeSucceeded(finalState);
    appendAudit(paths.audit, {
      pr: prNumber,
      head: pr.headRefOid,
      ticket: meta.ticket,
      result: confirmed ? 'merged' : 'unconfirmed',
    });
    if (confirmed && readJsonIfExists(paths.auth)?.ticket === meta.ticket) {
      fs.rmSync(paths.auth, { force: true });
    }
    reportAndStop({
      mode: 'merge',
      ok: confirmed,
      merged: confirmed,
      pr: prNumber,
      head: pr.headRefOid,
      blockers: confirmed ? [] : [`合并调用后 PR 状态为 ${finalState}，未确认 MERGED`],
    }, confirmed ? 0 : 1);
  } finally {
    release();
  }
}

const args = process.argv.slice(2);
if (args.includes('--help') || args.includes('-h')) {
  console.log(USAGE);
  process.exit(0);
}
const [command, target, ...rest] = args;
try {
  if (command === 'check' && isPrNumber(target) && rest.length === 0) runCheck(Number(target));
  else if (command === 'authorize' && isTicket(target)) {
    let ttl = DEFAULT_AUTH_TTL_MINUTES;
    if (rest.length) {
      if (rest.length !== 2 || rest[0] !== '--ttl-minutes' || !/^\d+$/.test(rest[1]) || Number(rest[1]) <= 0) {
        printUsageError('authorize 仅接受 --ttl-minutes <正整数分钟>');
      }
      ttl = Number(rest[1]);
    }
    runAuthorize(target, ttl);
  } else if (command === 'review' && isPrNumber(target) && ['pass', 'changes-requested'].includes(rest[0]) && rest.length === 2) {
    runReview(Number(target), rest[0], rest[1]);
  } else if (command === 'merge' && isPrNumber(target) && rest.length === 0) {
    runMerge(Number(target));
  } else {
    printUsageError('参数不符合子命令要求');
  }
} catch (error) {
  if (error instanceof ExitSignal) {
    process.exitCode = error.exitCode;
  } else {
    const message = error?.message ?? String(error);
    process.exitCode = 1;
    process.stdout.write(`${JSON.stringify({ ok: false, blockers: [message] }, null, 2)}\n`);
    console.error(`blocker: ${message}`);
  }
}
