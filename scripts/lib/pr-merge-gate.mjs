// Pure decision engine for the automatic PR merge gate. No I/O here:
// scripts/pr-merge-gate.mjs gathers PR data from gh/git, runs the entry
// subcommands and renders the report; this module parses the markers,
// evaluates every gate and decides lock/authorization eligibility.
// Fail-closed: missing or malformed input always produces a blocker.

export const REQUIRED_CHECKS = Object.freeze([
  'windows-check',
  'macos-target-clippy',
  'commit-lint',
  'docs-lint',
]);
export const BLOCKING_MERGE_STATES = Object.freeze(['CONFLICTING', 'DIRTY', 'UNKNOWN']);
export const FORBIDDEN_MERGE_FLAGS = Object.freeze(['--auto', '--admin', '--delete-branch']);
export const META_TAG = 'winds-meta';
export const REVIEW_TAG = 'winds-review';
export const LOCK_FILE = 'merge.lock';
export const AUTH_FILE = 'merge-authorization.json';

const TICKET = /^[A-Z]+-\d+$/;
const SHA = /^[0-9a-f]{40}$/i;
const upper = (value) => (typeof value === 'string' ? value.toUpperCase() : '');
const isObject = (value) => value !== null && typeof value === 'object' && !Array.isArray(value);
const tagPattern = (tag) => new RegExp(`<!--\\s*${tag}:\\s*(\\{[\\s\\S]*?\\})\\s*-->`, 'g');

/** Parse the single `winds-meta` marker in a PR body; throws when absent or malformed. */
export function parseWindsMeta(body) {
  if (typeof body !== 'string') throw new Error('缺少 winds-meta 标记');
  const matches = [...body.matchAll(tagPattern(META_TAG))];
  if (matches.length !== 1) throw new Error('winds-meta 标记缺失或重复');
  let parsed;
  try {
    parsed = JSON.parse(matches[0][1]);
  } catch {
    throw new Error('winds-meta 标记不是合法 JSON');
  }
  if (!isObject(parsed)) throw new Error('winds-meta 标记不是对象');
  const keys = Object.keys(parsed).sort();
  if (keys.join(',') !== 'dependsOn,ticket') throw new Error('winds-meta 字段不合法');
  if (!TICKET.test(parsed.ticket)) throw new Error('winds-meta 的 ticket 不合法');
  if (!Array.isArray(parsed.dependsOn) || !parsed.dependsOn.every(isPrNumber)) {
    throw new Error('winds-meta 的 dependsOn 不合法');
  }
  return { ticket: parsed.ticket, dependsOn: parsed.dependsOn.map(Number) };
}

/** Parse the single `winds-review` marker in a review comment; throws when absent or malformed. */
export function parseWindsReview(body) {
  if (typeof body !== 'string') throw new Error('评审正文缺少 winds-review 标记');
  const matches = [...body.matchAll(tagPattern(REVIEW_TAG))];
  if (matches.length !== 1) throw new Error('winds-review 标记缺失或重复');
  let parsed;
  try {
    parsed = JSON.parse(matches[0][1]);
  } catch {
    throw new Error('winds-review 标记不是合法 JSON');
  }
  if (!isObject(parsed)) throw new Error('winds-review 标记不是对象');
  const keys = Object.keys(parsed).sort();
  if (keys.join(',') !== 'head,verdict') throw new Error('winds-review 字段不合法');
  if (typeof parsed.verdict !== 'string' || !SHA.test(parsed.head)) {
    throw new Error('winds-review 的 verdict 或 head 不合法');
  }
  return { verdict: parsed.verdict, head: parsed.head.toLowerCase() };
}

function isPrNumber(value) {
  return (typeof value === 'number' && Number.isInteger(value) && value > 0) ||
    (typeof value === 'string' && /^\d+$/.test(value));
}

/** Ticket identifiers mentioned in a branch name or PR title. */
export function ticketIn(text) {
  return typeof text === 'string' ? [...new Set(text.match(/\b[A-Z]+-\d+\b/g) ?? [])] : [];
}

function hasTicket(text, ticket) {
  return ticketIn(text).includes(ticket);
}

/**
 * Evaluate gates 1-7 from normalized gh/git data. Each blocker is tagged with
 * its gate number. `preMergeHeadSha` is the fresh head read inside the global
 * lock (gate 7).
 */
export function evaluateGate(input) {
  const blockers = [];
  const block = (gate, reason) => blockers.push(`闸门 ${gate}：${reason}`);
  const pr = isObject(input?.pr) ? input.pr : {};
  const head = typeof pr.headRefOid === 'string' ? pr.headRefOid.toLowerCase() : '';
  const title = typeof pr.title === 'string' ? pr.title : '';
  const body = typeof pr.body === 'string' ? pr.body : '';
  const repo = typeof input?.repo === 'string' ? input.repo.toLowerCase() : '';
  const headRepo = typeof pr.headRepository === 'string' ? pr.headRepository.toLowerCase() : '';

  // Gate 1: open, not draft, base main, from this repository.
  if (upper(pr.state) !== 'OPEN') block(1, 'PR 不是 OPEN');
  if (pr.isDraft !== false) block(1, 'PR 是 Draft');
  if (pr.baseRefName !== 'main') block(1, 'PR 的 base 不是 main');
  if (!repo || headRepo !== repo) block(1, 'PR 不是来自本仓库分支');

  // Gate 2: winds-meta integrity, ticket consistency and merged dependencies.
  let meta = null;
  try {
    meta = parseWindsMeta(body);
  } catch (error) {
    block(2, error.message);
  }
  if (meta) {
    if (!hasTicket(pr.headRefName, meta.ticket)) block(2, 'winds-meta 的 ticket 与分支名不一致');
    if (!hasTicket(title, meta.ticket)) block(2, 'winds-meta 的 ticket 与 PR 标题不一致');
    const deps = Array.isArray(input?.dependencies) ? input.dependencies : [];
    for (const number of meta.dependsOn) {
      const dep = deps.find((item) => isObject(item) && Number(item.number) === number);
      if (!dep || upper(dep.state) !== 'MERGED') block(2, `依赖 PR #${number} 未合入或状态缺失`);
    }
  }

  // Gate 3: a passing review bound to the current head; server commit_id is
  // authoritative, the marker carries the verdict. The latest bound review wins.
  if (!SHA.test(head)) {
    block(3, 'PR head SHA 缺失或格式错');
  } else {
    const bound = (Array.isArray(input?.reviews) ? input.reviews : [])
      .filter((review) => isObject(review))
      .filter((review) => {
        const commit = typeof review.commitId === 'string' ? review.commitId.toLowerCase() : '';
        const markedHead = typeof review.head === 'string' ? review.head.toLowerCase() : '';
        return (commit || markedHead) === head;
      })
      .map((review) => {
        try {
          const parsed = parseWindsReview(review.body);
          return parsed.head === head ? parsed.verdict : null;
        } catch {
          return null;
        }
      })
      .filter((verdict) => verdict !== null);
    const latest = bound.at(-1);
    if (latest === undefined) block(3, '当前 head 上没有绑定且带通过标记的评审结论');
    else if (latest !== 'pass') block(3, '当前 head 上最新评审结论未通过');
  }

  // Gate 4: freshness against origin/main, from an explicit algorithm.
  if (!Number.isInteger(input?.behindBy) || input.behindBy !== 0) {
    block(4, 'PR 相对最新 origin/main 不是 behind_by == 0');
  }

  // Gate 5: the four checks on the current head must all be COMPLETED+SUCCESS;
  // a skip is never accepted.
  const checks = Array.isArray(input?.checks) ? input.checks : [];
  for (const name of REQUIRED_CHECKS) {
    const run = checks.filter((item) => isObject(item) && item.name === name).at(-1);
    const status = upper(run?.status);
    const conclusion = upper(run?.conclusion);
    if (status === 'COMPLETED' && conclusion === 'SUCCESS') continue;
    block(5, conclusion === 'SKIPPED' ? `${name} 被跳过` : `${name} 未完成且成功`);
  }

  // Gate 6: mergeable and not in a blocking merge state.
  if (upper(pr.mergeable) !== 'MERGEABLE') block(6, 'PR 的 mergeable 不是 MERGEABLE');
  if (BLOCKING_MERGE_STATES.includes(upper(pr.mergeStateStatus)) || !upper(pr.mergeStateStatus)) {
    block(6, 'PR 的 mergeStateStatus 处于阻断或未知状态');
  }

  // Gate 7: re-check head immediately before merging.
  const preMerge = typeof input?.preMergeHeadSha === 'string' ? input.preMergeHeadSha.toLowerCase() : '';
  if (!SHA.test(preMerge) || preMerge !== head) block(7, '合并前复查的 head SHA 已变化或缺失');

  return { ok: blockers.length === 0, blockers };
}

/** The exact merge invocation: squash with head-commit pinning, no shortcuts. */
export function mergeCommand(prNumber, headSha) {
  if (!isPrNumber(prNumber) || !SHA.test(headSha ?? '')) throw new Error('PR 号或 head SHA 不合法');
  return ['gh', 'pr', 'merge', String(prNumber), '--squash', '--match-head-commit', headSha];
}

/** True only when GitHub reports the PR as MERGED after the invocation. */
export const mergeSucceeded = (state) => upper(state) === 'MERGED';

/**
 * Pure part of the global lock decision. An existing, non-stale lock blocks;
 * only a lock older than `staleMs` may be reclaimed by the caller.
 */
export function lockDecision({ exists, ageMs = Infinity, staleMs = 0, pidAlive }) {
  if (!exists) return { allowed: true, stale: false, reason: null };
  if (pidAlive === true) return { allowed: false, stale: false, reason: '全局合并锁被存活进程占用' };
  if (pidAlive === false || (Number.isFinite(ageMs) && Number.isFinite(staleMs) && ageMs > staleMs)) {
    return { allowed: true, stale: true, reason: null };
  }
  return { allowed: false, stale: false, reason: '全局合并锁被占用' };
}

/** Parse a lock file's JSON payload (`{ pid, startedAt }`); returns null when invalid. */
export function parseLockOwner(text) {
  try {
    const parsed = JSON.parse(text);
    if (isObject(parsed) && Number.isInteger(parsed.pid) && parsed.pid > 0) return { pid: parsed.pid };
  } catch {
    // Malformed lock files fall back to age-only staleness handling.
  }
  return null;
}

/**
 * Per-ticket merge authorization decision. The authorization file lives only
 * on the local machine, binds one ticket and carries an ISO `expiresAt` time.
 */
export function authorizationDecision({ auth, ticket, nowMs }) {
  if (!isObject(auth)) return { ok: false, reason: '缺少本地合并授权文件' };
  if (typeof ticket !== 'string' || !TICKET.test(ticket) || auth.ticket !== ticket) {
    return { ok: false, reason: '本地授权票号与当前 PR 票号不一致' };
  }
  const expiresMs = typeof auth.expiresAt === 'string' ? Date.parse(auth.expiresAt) : NaN;
  if (!Number.isFinite(expiresMs) || expiresMs <= nowMs) {
    return { ok: false, reason: '本地合并授权已过期' };
  }
  return { ok: true, reason: null };
}
