#!/usr/bin/env node
// Lints docs/**/*.md and the root README.md against
// docs/development/docs-style.md. Zero dependencies.
// Usage: node scripts/docs-lint.mjs [file...]
// With no arguments the whole scope is checked; AGENTS.md files are out of
// scope everywhere (agent rules live outside the documentation corpus).
// Exit code 1 on any violation.
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { lintDoc, headingSlugs } from './lib/docs-lint.mjs';
import { REGISTRY_FILE, checkWorkspace } from './scenario-registry.mjs';

const repoRoot = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');
const args = process.argv.slice(2);
if (args.includes('--help') || args.includes('-h')) {
  console.log('Usage: node scripts/docs-lint.mjs [file...]');
  console.log('Checks docs/**/*.md and the root README.md; rules mirror docs/development/docs-style.md.');
  process.exit(0);
}

function collectScope() {
  const files = ['README.md'];
  const walk = (dir) => {
    for (const entry of fs.readdirSync(dir, { withFileTypes: true })) {
      const full = path.join(dir, entry.name);
      const rel = path.relative(repoRoot, full).replace(/\\/g, '/');
      if (entry.isDirectory()) {
        walk(full);
      } else if (entry.isFile() && entry.name.endsWith('.md') && entry.name !== 'AGENTS.md') {
        files.push(rel);
      }
    }
  };
  walk(path.join(repoRoot, 'docs'));
  return files;
}

const scope = new Set(collectScope());
const requested = args.length ? args.map((arg) => arg.replace(/\\/g, '/')) : [...scope];
const targets = [];
for (const file of requested) {
  if (scope.has(file)) targets.push(file);
  else console.error(`[skip] ${file}: outside the docs lint scope`);
}

const existsCache = new Map();
const slugCache = new Map();
const resolvers = {
  exists(rel) {
    if (!existsCache.has(rel)) {
      existsCache.set(rel, fs.existsSync(path.join(repoRoot, ...rel.split('/'))));
    }
    return existsCache.get(rel);
  },
  slugs(rel) {
    if (!slugCache.has(rel)) {
      const full = path.join(repoRoot, ...rel.split('/'));
      slugCache.set(rel, fs.existsSync(full) ? headingSlugs(fs.readFileSync(full, 'utf8')) : new Set());
    }
    return slugCache.get(rel);
  },
};

let violations = 0;
for (const file of targets) {
  const full = path.join(repoRoot, ...file.split('/'));
  const text = fs.readFileSync(full, 'utf8');
  for (const v of lintDoc({ path: file, text }, resolvers)) {
    violations++;
    console.error(`${file}:${v.line}: [${v.rule}] ${v.message}`);
  }
}
// The 22-scenario registry is checked on every call so CI's docs-lint job and
// the verify mapping both cover structure completeness and test drift.
for (const v of checkWorkspace(repoRoot)) {
  violations++;
  console.error(`${v.file || REGISTRY_FILE}:${v.line}: [${v.rule}] ${v.message}`);
}
console.log(`docs-lint: ${targets.length} file(s), ${violations} violation(s).`);
process.exit(violations > 0 ? 1 : 0);
