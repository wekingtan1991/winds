#!/usr/bin/env node
// Scans files for credentials and for developer-machine identity values that
// docs/development/security.md「日志与隐私」forbids in committed content.
// Zero dependencies; the engine lives in lib/secret-scan.mjs. Hits are reported
// masked: this output may be pasted into issues, so the value is never echoed.
import { spawnSync } from 'node:child_process';
import { readFileSync } from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { identityValues, ruleHint, scanText } from './lib/secret-scan.mjs';

const USAGE = `Usage:
  node scripts/secret-scan.mjs [<file>...]
No arguments: scan every tracked file plus untracked files that are not ignored.
Lines containing "secret-scan:allow" are exempt.`;

const MAX_BYTES = 4 * 1024 * 1024;
const repoRoot = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');

function fail(message) {
  console.error(message);
  process.exit(2);
}

// All values git knows for a key, across every config scope.
function gitValues(key) {
  const result = spawnSync('git', ['config', '--get-all', key], { encoding: 'utf8', windowsHide: true });
  return result.status === 0 ? result.stdout.split(/\r?\n/).map((s) => s.trim()).filter(Boolean) : [];
}

function trackedFiles() {
  const result = spawnSync('git', ['ls-files', '--cached', '--others', '--exclude-standard'], {
    cwd: repoRoot,
    encoding: 'utf8',
    windowsHide: true,
  });
  if (result.error || result.status !== 0) {
    fail(`git ls-files failed: ${result.stderr || result.error?.message}`);
  }
  return [...new Set(result.stdout.split(/\r?\n/).filter(Boolean))];
}

const args = process.argv.slice(2);
if (args.includes('--help')) {
  console.log(USAGE);
  process.exit(0);
}
const unknown = args.find((arg) => arg.startsWith('--'));
if (unknown) fail(`unknown option ${unknown}\n${USAGE}`);

const files = args.length > 0 ? args : trackedFiles();
const identities = identityValues({
  names: gitValues('user.name'),
  emails: gitValues('user.email'),
  username: os.userInfo().username,
  homeDir: os.homedir(),
  hostname: os.hostname(),
});

let scanned = 0;
const hits = [];
for (const file of files) {
  let buffer;
  try {
    buffer = readFileSync(file);
  } catch (error) {
    fail(`cannot read ${file}: ${error.message}`);
  }
  // Binary files cannot carry text secrets, and very large files are not worth
  // the time; both are skipped silently.
  if (buffer.length > MAX_BYTES || buffer.subarray(0, 8000).includes(0)) continue;
  scanned++;
  for (const hit of scanText(buffer.toString('utf8'), { identities })) {
    hits.push({ file, ...hit });
  }
}

for (const hit of hits) {
  console.error(`${hit.file}:${hit.line}:${hit.column}: [${hit.rule}] ${hit.sample} — ${ruleHint(hit.rule)}`);
}
if (hits.length > 0) {
  console.error(`secret-scan: ${scanned} file(s), ${hits.length} violation(s).`);
  process.exit(1);
}
console.log(`secret-scan: ${scanned} file(s), 0 violation(s).`);
