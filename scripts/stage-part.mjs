#!/usr/bin/env node
// Inspect or stage selected diff hunks of one file. Zero dependencies.
import { spawnSync } from 'node:child_process';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const repoRoot = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');
const args = process.argv.slice(2);

if (args.length === 0 || args.includes('--help')) {
  console.error('Usage: node scripts/stage-part.mjs <file> [hunk,ids...]');
  process.exit(args.length === 0 ? 2 : 0);
}

const file = args[0];
const diff = spawnSync('git', ['diff', '--unified=0', '--', file], {
  cwd: repoRoot,
  encoding: 'utf8',
});
if (diff.error) {
  console.error(diff.error.message);
  process.exit(1);
}
if (diff.status !== 0) {
  console.error(diff.stderr.trim());
  process.exit(diff.status ?? 1);
}
if (!diff.stdout.trim()) {
  console.error(`No unstaged diff for ${file}.`);
  process.exit(1);
}

const lines = diff.stdout.split(/\r?\n/);
const header = [];
const hunks = [];
let current = null;
for (const line of lines) {
  if (line.startsWith('@@')) {
    if (current) hunks.push(current);
    current = { header: line, body: [] };
  } else if (current) {
    current.body.push(line);
  } else if (line.length > 0) {
    header.push(line);
  }
}
if (current) hunks.push(current);

for (const [index, hunk] of hunks.entries()) {
  const added = hunk.body.filter((line) => line.startsWith('+')).length;
  console.log(`#${index} ${hunk.header}  (${added} added)`);
}

if (args.length < 2) process.exit(0);

const selected = args
  .slice(1)
  .join(',')
  .split(',')
  .filter(Boolean)
  .map(Number);
if (selected.some((n) => !Number.isInteger(n) || n < 0 || n >= hunks.length)) {
  console.error(`Invalid hunk index; choose from 0..${hunks.length - 1}`);
  process.exit(2);
}

const patch = [
  header.join('\n'),
  ...selected.map((i) => `${hunks[i].header}\n${hunks[i].body.join('\n')}`),
  '',
].join('\n');
const apply = spawnSync('git', ['apply', '--cached', '--whitespace=nowarn', '-'], {
  cwd: repoRoot,
  input: patch,
  encoding: 'utf8',
});
if (apply.status !== 0) {
  console.error(apply.stderr.trim() || `git apply failed with status ${apply.status}`);
  process.exit(apply.status ?? 1);
}
console.log(`Staged hunks ${selected.join(', ')} of ${file}.`);
