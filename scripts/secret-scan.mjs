#!/usr/bin/env node
// Scans files for credentials and for developer-machine identity values that
// docs/development/security.md「日志与隐私」forbids in committed content.
// Zero dependencies; the engine lives in lib/secret-scan.mjs. Hits are reported
// masked: this output may be pasted into issues, so the value is never echoed.
// Sources: working-tree files (default), the index (--staged, what the next
// commit will hold), the lines a commit range added (--diff, what a push would
// send) and every commit reachable from any ref (--history, local audit).
import { spawnSync } from 'node:child_process';
import { existsSync, readFileSync } from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import {
  addedLinesFromDiff,
  identityValues,
  maskPath,
  parseCommitLog,
  parseExtraIdentities,
  pngMetadataChunks,
  ruleHint,
  scanCommitMetadata,
  scanPaths,
  scanText,
} from './lib/secret-scan.mjs';

const USAGE = `Usage:
  node scripts/secret-scan.mjs [<file>...]
  node scripts/secret-scan.mjs --staged
  node scripts/secret-scan.mjs --diff <commit range>
  node scripts/secret-scan.mjs --history
  node scripts/secret-scan.mjs --message <message-file>
No arguments: scan every tracked file plus untracked files that are not ignored,
including file names and paths.
--staged: scan the index content and paths of the staged files.
--diff: scan the lines, paths and file names the commits in the range added.
--history: scan every commit reachable from any ref (including remote and pull
refs): commit messages, author/committer metadata, all historical paths, and
each distinct blob once. Local audit only; hooks and CI do not run it.
--message: scan one commit message file's content only (no path scan), for the
commit-msg hook; locations are reported as commit-message.
Extra identity literals come from WINDS_SECRET_SCAN_IDENTITIES (comma or newline
separated) or from lines in .scratch/secret-scan-identities.txt (override the
path with WINDS_SECRET_SCAN_IDENTITIES_FILE); that file must stay untracked.
Lines containing "secret-scan:allow" are exempt.`;

const MAX_BYTES = 4 * 1024 * 1024;
const MAX_HISTORY_BYTES = 512 * 1024 * 1024;
const EXTRA_ENV = 'WINDS_SECRET_SCAN_IDENTITIES';
const EXTRA_FILE_ENV = 'WINDS_SECRET_SCAN_IDENTITIES_FILE';
const DEFAULT_IDENTITY_FILE = path.join('.scratch', 'secret-scan-identities.txt');
const repoRoot = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');

function fail(message) {
  console.error(message);
  process.exit(2);
}

// Runs git in the repository and returns its stdout, or exits when git fails.
function gitOutput(args, encoding) {
  const result = spawnSync('git', args, { cwd: repoRoot, encoding, maxBuffer: MAX_HISTORY_BYTES, windowsHide: true });
  if (result.error || result.status !== 0) {
    fail(`git ${args.join(' ')} failed: ${result.stderr?.toString() || result.error?.message}`);
  }
  return result.stdout;
}

function gitOutputWithInput(args, input, encoding) {
  const result = spawnSync('git', args, {
    cwd: repoRoot,
    encoding,
    input,
    maxBuffer: MAX_HISTORY_BYTES,
    windowsHide: true,
  });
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

// Extra identity literals are local-only configuration: a historical address
// or number that must not appear in committed content again. The default file
// lives under the ignored .scratch/; a tracked file is refused so the literals
// cannot leak into the repository.
function loadExtraIdentities() {
  let text = process.env[EXTRA_ENV] ?? '';
  const configured = process.env[EXTRA_FILE_ENV]?.trim();
  const identityFile = configured ? path.resolve(configured) : path.join(repoRoot, DEFAULT_IDENTITY_FILE);
  if (!existsSync(identityFile)) {
    if (configured) fail('extra identity configuration file not found');
    return parseExtraIdentities(text);
  }
  const relative = path.relative(repoRoot, identityFile).replace(/\\/g, '/');
  if (relative && !relative.startsWith('..') && !path.isAbsolute(relative)) {
    const tracked = spawnSync('git', ['ls-files', '--error-unmatch', '--', relative], {
      cwd: repoRoot,
      stdio: 'ignore',
      windowsHide: true,
    });
    if (tracked.status === 0) {
      fail(`extra identity configuration ${relative} is tracked by git; keep identity literals out of tracked files`);
    }
  }
  try {
    text += `\n${readFileSync(identityFile, 'utf8')}`;
  } catch (error) {
    fail(`cannot read extra identity configuration: ${error.message}`);
  }
  return parseExtraIdentities(text);
}

const args = process.argv.slice(2);
if (args.includes('--help')) {
  console.log(USAGE);
  process.exit(0);
}
const [mode, range] = args[0]?.startsWith('--') ? args : [];
if (mode && !['--staged', '--diff', '--history', '--message'].includes(mode)) fail(`unknown option ${mode}\n${USAGE}`);
if ((mode === '--diff' || mode === '--message') && !range) fail(`missing argument after ${mode}\n${USAGE}`);
if (mode && mode !== '--diff' && args.length > 2) fail(`${mode} takes one argument\n${USAGE}`);
if (mode === '--diff' && args.length > 2) fail(`${mode} takes one range argument\n${USAGE}`);
if ((mode === '--staged' || mode === '--history') && args.length > 1) fail(`${mode} takes no file arguments\n${USAGE}`);
const files = mode ? [] : args;

const identities = identityValues({
  names: gitValues('user.name'),
  emails: gitValues('user.email'),
  username: os.userInfo().username,
  homeDir: os.homedir(),
  hostname: os.hostname(),
  extra: loadExtraIdentities(),
});

let scanned = 0;
let commitCount = 0;
let pathCount = 0;
let historyBlobCount = 0;
const findings = [];

// A location may itself carry a sensitive value (a file name with a token, or
// an absolute path containing a user directory): mask it before printing.
function safePath(pathText) {
  const hits = scanText(pathText, { identities });
  return hits.length > 0 ? maskPath(pathText, hits) : pathText;
}

// Scans one source. Binary and oversized blobs are skipped for text rules:
// they cannot carry text secrets and are not worth the time, but PNG metadata
// is checked first because a metadata chunk is not text-scanned content.
function report({ file, buffer, text, lineNumbers }) {
  const shown = safePath(file);
  if (buffer) {
    if (buffer.length <= MAX_BYTES) {
      for (const chunk of pngMetadataChunks(buffer)) {
        findings.push(`${shown}: [png-metadata] ${chunk} — PNG 文本元数据块，不得提交`);
      }
    }
    if (buffer.length > MAX_BYTES || buffer.subarray(0, 8000).includes(0)) return;
  }
  scanned++;
  // Lines taken from a diff carry their new-side number in the commit that added them.
  for (const hit of scanText(text ?? buffer.toString('utf8'), { identities })) {
    const line = lineNumbers?.[hit.line - 1] ?? hit.line;
    findings.push(
      `${shown}:${line}:${hit.column}: [${hit.rule}] ${hit.sample} — ${ruleHint(hit.rule)}${lineNumbers ? '（区间内新增行）' : ''}`
    );
  }
}

// File names and paths are scanned as strings; the reported location masks the
// matched span so the raw value never reaches stdout or stderr.
function reportPath(pathText) {
  pathCount++;
  const hits = scanPaths([pathText], { identities });
  if (hits.length === 0) return;
  const shown = maskPath(pathText, hits);
  for (const hit of hits) {
    findings.push(`path:${shown}: [${hit.rule}] ${hit.sample} — ${ruleHint(hit.rule)}`);
  }
}

function reportCommit(commit) {
  commitCount++;
  for (const hit of scanCommitMetadata(commit, { identities })) {
    findings.push(
      `commit ${hit.sha.slice(0, 12)} ${hit.field}:${hit.line}:${hit.column}: [${hit.rule}] ${hit.sample} — ${ruleHint(hit.rule)}`
    );
  }
}

// Reads distinct blobs in one git process. Output records are
// "<sha> blob <size>\n<size bytes>\n"; other object types are skipped.
function readBlobs(shas) {
  if (shas.length === 0) return [];
  const output = gitOutputWithInput(['cat-file', '--batch'], `${shas.join('\n')}\n`);
  const blobs = [];
  let offset = 0;
  for (const requested of shas) {
    const newline = output.indexOf(0x0a, offset);
    if (newline < 0) fail(`unexpected git cat-file --batch output after ${requested.slice(0, 12)}`);
    const header = output.toString('utf8', offset, newline).trim();
    const [objectSha, type, sizeText] = header.split(' ');
    if (type !== 'blob') {
      offset = newline + 1;
      continue;
    }
    const size = Number(sizeText);
    const start = newline + 1;
    const end = start + size;
    if (!Number.isFinite(size) || size < 0 || end > output.length) {
      fail(`unexpected git cat-file --batch output for ${requested.slice(0, 12)}`);
    }
    blobs.push({ sha: objectSha, buffer: output.subarray(start, end) });
    offset = end + 1;
  }
  return blobs;
}

function history() {
  const commits = parseCommitLog(gitOutput(['log', '--all', '-z', '--format=%H%x1f%an%x1f%ae%x1f%cn%x1f%ce%x1f%B'], 'utf8'));
  for (const commit of commits) reportCommit(commit);

  const historicalPaths = [...new Set(listNul(gitOutput(['log', '--all', '--format=', '--name-only', '-z'], 'utf8')))];
  for (const file of historicalPaths) reportPath(file);

  const objectShas = [
    ...new Set(
      gitOutput(['rev-list', '--objects', '--all'], 'utf8')
        .split(/\r?\n/)
        .filter(Boolean)
        .map((line) => line.split(' ')[0])
    ),
  ];
  const blobShas = [];
  if (objectShas.length > 0) {
    const types = gitOutputWithInput(
      ['cat-file', '--batch-check=%(objectname) %(objecttype)'],
      `${objectShas.join('\n')}\n`,
      'utf8'
    );
    for (const line of types.split(/\r?\n/)) {
      const [sha, type] = line.trim().split(' ');
      if (type === 'blob') blobShas.push(sha);
    }
  }
  historyBlobCount = blobShas.length;
  for (const blob of readBlobs(blobShas)) {
    report({ file: `blob ${blob.sha.slice(0, 12)}`, buffer: blob.buffer });
  }
}

if (mode === '--staged') {
  for (const file of listNul(gitOutput(['diff', '--cached', '--name-only', '--diff-filter=ACMRT', '-z'], 'utf8'))) {
    reportPath(file);
    report({ file, buffer: gitOutput(['show', `:${file}`]) });
  }
} else if (mode === '--diff') {
  const diff = gitOutput(
    ['-c', 'core.quotepath=false', 'log', '-p', '-U0', '--no-ext-diff', '--diff-merges=first-parent', '--format=', range],
    'utf8'
  );
  const diffPaths = new Set(listNul(gitOutput(['log', '--format=', '--name-only', '-z', range], 'utf8')));
  for (const file of diffPaths) reportPath(file);
  for (const source of addedLinesFromDiff(diff)) {
    if (!diffPaths.has(source.file)) reportPath(source.file);
    report(source);
  }
} else if (mode === '--history') {
  history();
} else if (mode === '--message') {
  // Only the message content is scanned: the path chosen by git can be
  // absolute or live under a user directory and must not trip path rules.
  let buffer;
  try {
    buffer = readFileSync(range);
  } catch (error) {
    fail(`cannot read commit message: ${error.message}`);
  }
  report({ file: 'commit-message', buffer });
} else {
  const tracked =
    files.length > 0
      ? files
      : [...new Set(listNul(gitOutput(['ls-files', '--cached', '--others', '--exclude-standard', '-z'], 'utf8')))];
  for (const file of tracked) {
    reportPath(file);
    let buffer;
    try {
      buffer = readFileSync(file);
    } catch (error) {
      fail(`cannot read ${file}: ${error.message}`);
    }
    report({ file, buffer });
  }
}

for (const finding of findings) console.error(finding);
const summary =
  mode === '--history'
    ? `secret-scan: ${commitCount} commit(s), ${historyBlobCount} blob(s), ${pathCount} path(s), ${findings.length} violation(s).`
    : `secret-scan: ${scanned} file(s), ${findings.length} violation(s).`;
if (findings.length > 0) {
  console.error(summary);
  process.exit(1);
}
console.log(summary);
