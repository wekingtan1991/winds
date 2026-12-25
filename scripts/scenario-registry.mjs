#!/usr/bin/env node
// File-system adapter for the 22-scenario registry check.
// Usage: node scripts/scenario-registry.mjs (also called by docs-lint.mjs)
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { checkRegistry } from './lib/scenario-registry.mjs';

export const REGISTRY_FILE = 'docs/development/performance/scenarios.md';
export const BASELINE_FILE = 'docs/specs/feature-baseline.md';
const RUST_ROOTS = ['crates', 'src-gpui'];

function walk(dir, out = []) {
  if (!fs.existsSync(dir)) return out;
  for (const entry of fs.readdirSync(dir, { withFileTypes: true })) {
    const full = path.join(dir, entry.name);
    if (entry.isDirectory()) walk(full, out);
    else if (entry.isFile() && entry.name.endsWith('.rs')) out.push(full);
  }
  return out;
}

/** Check the workspace registry and return violations in docs-lint shape. */
export function checkWorkspace(repoRoot) {
  const rustSources = RUST_ROOTS.flatMap((root) => walk(path.join(repoRoot, root))).map((file) => ({
    file: path.relative(repoRoot, file).replace(/\\/g, '/'),
    text: fs.readFileSync(file, 'utf8'),
  }));
  return checkRegistry({
    registryText: fs.readFileSync(path.join(repoRoot, ...REGISTRY_FILE.split('/')), 'utf8'),
    baselineText: fs.readFileSync(path.join(repoRoot, ...BASELINE_FILE.split('/')), 'utf8'),
    rustSources,
    exists: (rel) => fs.existsSync(path.join(repoRoot, ...rel.split('/'))),
  });
}

if (process.argv[1] && path.resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  if (process.argv.slice(2).length > 0) {
    console.error('Usage: node scripts/scenario-registry.mjs');
    process.exit(2);
  }
  const repoRoot = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');
  const violations = checkWorkspace(repoRoot);
  for (const v of violations) {
    console.error(`${v.file || REGISTRY_FILE}:${v.line}: [${v.rule}] ${v.message}`);
  }
  console.log(`scenario-registry: ${violations.length} violation(s).`);
  process.exit(violations.length > 0 ? 1 : 0);
}
