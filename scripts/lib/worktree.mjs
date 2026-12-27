// Pure logic for the per-ticket worktree helper. No I/O here:
// scripts/worktree.mjs runs git and gh; this module parses the arguments,
// derives paths, plans the seeding of ignored files, sorts ignored paths and
// decides whether a worktree may be removed.

import path from 'node:path';

export const USAGE = 'Usage: node scripts/worktree.mjs add <票号> <短名> | remove <票号>';

/** Environment variable naming the root of the per-ticket target directories. */
export const TARGET_ROOT_ENV = 'WINDS_PARALLEL_TARGET_ROOT';
/** Environment variable naming the isolated test identity of an instance. */
export const TEST_ID_ENV = 'WINDS_TEST_ID';
/** Name of the optional config file in the gate directory. */
export const CONFIG_FILE = 'config.json';
/** Sibling directory of the main repository holding every worktree. */
export const WORKTREES_DIR = 'winds-worktrees';

// Ignored paths a new worktree does without, as [root, category]: session
// state, caches and the scratch area. Any other ignored path is listed for
// review, so a new local file is not silently missed.
const EXCLUDED = Object.freeze([
  ['.zcode/plans', '会话状态'],
  ['.box-agent', '会话状态'],
  ['.workbuddy', '会话状态'],
  ['target', '缓存'],
  ['node_modules', '缓存'],
  ['.scratch', '临时区'],
]);

/** Ignored files copied from the main worktree into a new one, as repo-relative paths. Empty until one is needed. */
export const SEED_WHITELIST = Object.freeze([]);

const TICKET = /^[A-Z]+-\d+$/;
const SHORT_NAME = /^[a-z0-9]+(?:-[a-z0-9]+)*$/;
// Absolute, separator-normalized and (on Windows) case-folded, for comparison.
const key = (p) => {
  const resolved = path.resolve(p);
  return process.platform === 'win32' ? resolved.toLowerCase() : resolved;
};
const inside = (entry, root) => entry === root || entry.startsWith(`${root}/`);
const isText = (value) => typeof value === 'string' && value.trim() !== '';

/**
 * Parse `add <票号> <短名>` and `remove <票号>`. The ticket comes back in
 * upper case and must keep `WINDS_TEST_ID` within its length limit; the branch
 * `<票号>-<短名>` follows the naming in docs/coding-standards.md「Commit 规范」.
 * @throws the usage text when the arguments do not fit
 */
export function parseArgs(argv) {
  const [command, rawTicket, name, ...extra] = argv;
  const ticket = rawTicket?.toUpperCase() ?? '';
  const usage = () => {
    throw new Error(USAGE);
  };
  if (extra.length || !TICKET.test(ticket) || ticket.length > 40) usage();
  if (command === 'remove' && name === undefined) return { command, ticket };
  if (command !== 'add' || !SHORT_NAME.test(name ?? '')) usage();
  return { command, ticket, name };
}

export const branchName = (ticket, name) => `${ticket}-${name}`;

export const testId = (ticket) => `winds-test-${ticket.toLowerCase()}`;

/** The directory holding every worktree: a sibling of the main worktree. */
export const worktreesRoot = (mainRoot) => path.join(path.dirname(path.resolve(mainRoot)), WORKTREES_DIR);

export const worktreePath = (mainRoot, ticket) => path.join(worktreesRoot(mainRoot), ticket);

/** True when `child` lies strictly below `root`; the root itself and a sibling sharing its prefix do not count. */
export const isUnder = (root, child) => key(child).startsWith(key(root) + path.sep);

export const samePath = (a, b) => key(a) === key(b);

/**
 * Parse `git worktree list --porcelain`: one object per record with the keys
 * git names (`worktree`, `HEAD`, `branch`, `bare`, ...). The first record is
 * the main worktree.
 */
export function parseWorktreeList(porcelain) {
  return porcelain
    .trim()
    .split(/\r?\n\r?\n/)
    .filter(Boolean)
    .map((record) =>
      Object.fromEntries(
        record.split(/\r?\n/).map((line) => {
          const space = line.indexOf(' ');
          return space === -1 ? [line, ''] : [line.slice(0, space), line.slice(space + 1)];
        })
      )
    );
}

/** The directory under %LOCALAPPDATA% holding the gate's lock, config and per-ticket targets. */
export const gateDir = (localAppData) => path.join(localAppData, 'Winds', 'parallel-gate');

/**
 * The `CARGO_TARGET_DIR` a ticket's worktree must use, apart from the main
 * worktree's. The root comes from the environment, then from the gate
 * directory's config (`{ "targetRoot": "..." }`), then from the gate directory
 * itself, so no machine path is ever written into the repository.
 * @returns {{ root: string, dir: string, source: 'env' | 'config' | 'default' }}
 */
export function resolveTarget({ ticket, env = {}, localAppData, config = {} }) {
  const fromEnv = env[TARGET_ROOT_ENV];
  const fromConfig = config.targetRoot;
  const source = isText(fromEnv) ? 'env' : isText(fromConfig) ? 'config' : 'default';
  const root = path.resolve(
    source === 'env' ? fromEnv : source === 'config' ? fromConfig : path.join(gateDir(localAppData), 'targets')
  );
  return { root, dir: path.join(root, ticket), source };
}

/**
 * Sort the output of `git ls-files --others --ignored --exclude-standard
 * --directory` (a directory ends with a slash). Entries on the whitelist are
 * skipped; the rest land in `excluded` with their category, in `review`, or in
 * `expand`, which holds the given entries verbatim: a collapsed directory that
 * contains an excluded root may hide more, so the caller lists its files again
 * without `--directory`. Those files are never directories, so one more pass
 * over the result settles everything.
 */
export function classifyIgnored(entries, whitelist = SEED_WHITELIST) {
  const excluded = [];
  const review = [];
  const expand = [];
  for (const raw of entries) {
    const entry = raw.replace(/\\/g, '/').replace(/\/$/, '');
    if (whitelist.includes(entry)) continue;
    const rule = EXCLUDED.find(([root]) => inside(entry, root));
    if (rule) {
      excluded.push({ entry, category: rule[1] });
    } else if (raw.endsWith('/') && EXCLUDED.some(([root]) => inside(root, entry))) {
      expand.push(raw);
    } else {
      review.push(entry);
    }
  }
  return { excluded, review, expand };
}

/**
 * The whitelisted files to seed, limited to those that are files in the main
 * worktree (`isFile` answers that for a repo-relative path).
 * @param {(file: string) => boolean} isFile
 */
export function planSeeding(isFile, whitelist = SEED_WHITELIST) {
  return whitelist.filter(isFile);
}

/**
 * The reasons a worktree must not be removed; empty when it may be. After a
 * squash merge the branch is not an ancestor of `main`, so only the PR state
 * proves that the branch landed, and a path outside its root is never deleted.
 */
export function removalBlockers({ worktreesRoot, worktree, dirty, prs, targetRoot, target }) {
  const blockers = [];
  if (!isUnder(worktreesRoot, worktree)) blockers.push(`工作树不在 ${WORKTREES_DIR} 下：${worktree}`);
  if (dirty) blockers.push('工作树有未提交改动');
  if (!Array.isArray(prs) || !prs.some((pr) => pr.state === 'MERGED')) blockers.push('该分支没有已合入的 PR');
  if (!isUnder(targetRoot, target)) blockers.push(`target 不在其根目录下：${target}`);
  return blockers;
}
