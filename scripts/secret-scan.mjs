#!/usr/bin/env node
// Scans files for credentials and for developer-machine identity values that
// docs/development/security.md「日志与隐私」forbids in committed content.
// Zero dependencies; the engine lives in lib/secret-scan.mjs. Hits are reported
// masked: this output may be pasted into issues, so the value is never echoed.
// Three sources: working-tree files (default), the index (--staged, what the
// next commit will hold) and the lines a commit range added (--diff, what a
// push would send).
import { spawnSync } from 'node:child_process';
import { readFileSync } from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { addedLinesFromDiff, identityValues, ruleHint, scanText } from './lib/secret-scan.mjs';

const USAGE = `Usage:
  node scripts/secret-scan.mjs [<file>...]
  node scripts/secret-scan.mjs --staged
  node scripts/secret-scan.mjs --diff <commit range>
No arguments: scan every tracked file plus untracked files that are not ignored.
--staged: scan the index content of the staged files (what the next commit holds).
--diff: scan the lines the commits in the range added (what a push would send).
Lines containing "secret-scan:allow" are exempt.`;

const MAX_BYTES = 4 * 1024 * 1024;
const repoRoot = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');

function fail(message) {
  console.error(message);
  process.exit(2);
}

// Runs git in the repository and returns its stdout, or exits when git fails.
function gitOutput(args, encoding) {
  const result = spawnSync('git', args, { cwd: repoRoot, encoding, maxBuffer: 64 * 1024 * 1024, windowsHide: true });
  if (result.error || result.status !== 0) {
    fail(`git ${args.join(' ')} failed: ${result.stderr?.toString() || result.error?.message}`);
  }
  return result.stdout;
}

// All values git knows for a key, across every config scope.
function gitValues(key) {
  const result = spawnSync('git', ['config', '--get-all', key], { encoding: 'utf8', windowsHide: true });
  return result.status === 0 ? result.stdout.split(/\r?\n/).map((s) => s.trim()).filter(Boolean) : [];
}

const listNul = (out) => out.split('\0').filter(Boolean);

const args = process.argv.slice(2);
if (args.includes('--help')) {
  console.log(USAGE);
  process.exit(0);
}
const [mode, range] = args[0]?.startsWith('--') ? args : [];
if (mode && mode !== '--staged' && mode !== '--diff') fail(`unknown option ${mode}\n${USAGE}`);
if (mode === '--diff' && !range) fail(`missing range after --diff\n${USAGE}`);
if (mode && args.length > (mode === '--diff' ? 2 : 1)) fail(`${mode} takes no file arguments\n${USAGE}`);
const files = mode ? [] : args;

const identities = identityValues({
  names: gitValues('user.name'),
  emails: gitValues('user.email'),
  username: os.userInfo().username,
  homeDir: os.homedir(),
  hostname: os.hostname(),
});

let scanned = 0;
const hits = [];

// Scans one source. Binary and oversized blobs are skipped silently: they
// cannot carry text secrets and are not worth the time.
function report({ file, buffer, text, lineNumbers }) {
  if (buffer && (buffer.length > MAX_BYTES || buffer.subarray(0, 8000).includes(0))) return;
  scanned++;
  // Lines taken from a diff carry their new-side number in the commit that added them.
  for (const hit of scanText(text ?? buffer.toString('utf8'), { identities })) {
    hits.push({ file, ...hit, line: lineNumbers?.[hit.line - 1] ?? hit.line, added: Boolean(lineNumbers) });
  }
}

if (mode === '--staged') {
  for (const file of listNul(gitOutput(['diff', '--cached', '--name-only', '--diff-filter=ACMRT', '-z'], 'utf8'))) {
    report({ file, buffer: gitOutput(['show', `:${file}`]) });
  }
} else if (mode === '--diff') {
  const diff = gitOutput(
    ['-c', 'core.quotepath=false', 'log', '-p', '-U0', '--no-ext-diff', '--diff-merges=first-parent', '--format=', range],
    'utf8'
  );
  for (const source of addedLinesFromDiff(diff)) report(source);
} else {
  const tracked =
    files.length > 0
      ? files
      : [...new Set(listNul(gitOutput(['ls-files', '--cached', '--others', '--exclude-standard', '-z'], 'utf8')))];
  for (const file of tracked) {
    let buffer;
    try {
      buffer = readFileSync(file);
    } catch (error) {
      fail(`cannot read ${file}: ${error.message}`);
    }
    report({ file, buffer });
  }
}

for (const hit of hits) {
  console.error(
    `${hit.file}:${hit.line}:${hit.column}: [${hit.rule}] ${hit.sample} — ${ruleHint(hit.rule)}${hit.added ? '（区间内新增行）' : ''}`
  );
}
if (hits.length > 0) {
  console.error(`secret-scan: ${scanned} file(s), ${hits.length} violation(s).`);
  process.exit(1);
}
console.log(`secret-scan: ${scanned} file(s), 0 violation(s).`);
