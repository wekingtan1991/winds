#!/usr/bin/env node
// Maps changed files to the smallest sufficient check set. Zero dependencies.
// The mapping itself is the pure plan() in scripts/lib/verify.mjs.
import { spawnSync } from 'node:child_process';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { plan } from './lib/verify.mjs';

const repoRoot = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');
const args = process.argv.slice(2);

if (args.includes('--help')) {
  console.log('Usage: node scripts/verify.mjs [--plan] <file...>');
  process.exit(0);
}
const planOnly = args.includes('--plan');
const files = args.filter((arg) => arg !== '--plan');

if (files.length === 0) {
  console.error('Usage: node scripts/verify.mjs [--plan] <file...>');
  process.exit(2);
}

let steps;
try {
  steps = plan(files);
} catch (error) {
  console.error(error.message);
  process.exit(2);
}

const describe = (step) =>
  step.type === 'command' ? `${step.cmd} ${step.args.join(' ')}` : step.message;

for (const step of steps) {
  if (step.type === 'note') {
    console.log(`[note] ${step.message}   <- ${step.files.join(', ')}`);
    continue;
  }
  console.log(`[${planOnly ? 'plan' : 'run'}] ${describe(step)}   <- ${step.files.join(', ')}`);
}

const commands = steps.filter((step) => step.type === 'command');
if (commands.length === 0) {
  console.log('No automated checks mapped for the given files (see the notes above).');
  process.exit(0);
}
if (planOnly) process.exit(0);

for (const step of commands) {
  const result = spawnSync(step.cmd, step.args, {
    cwd: repoRoot,
    stdio: 'inherit',
    shell: false,
  });
  if (result.error) {
    console.error(`[fail] ${describe(step)}: ${result.error.message}`);
    process.exit(1);
  }
  if (result.status !== 0) {
    console.error(`[fail] ${describe(step)} exited with ${result.status}`);
    process.exit(result.status ?? 1);
  }
}

console.log('All mapped checks passed.');
