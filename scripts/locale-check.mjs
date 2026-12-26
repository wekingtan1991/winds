#!/usr/bin/env node
// Checks locale catalogs against docs/development/i18n.md. Zero dependencies.
// Usage: node scripts/locale-check.mjs [locales/<locale>/<name>.json ...]
// With no arguments all catalogs under locales/ are checked.
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { checkCatalogs } from './lib/locale-check.mjs';

const repoRoot = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');
const localesRoot = path.join(repoRoot, 'locales');
const args = process.argv.slice(2);

if (args.includes('--help') || args.includes('-h')) {
  console.log('Usage: node scripts/locale-check.mjs [locales/<locale>/<name>.json ...]');
  console.log('Checks catalog format, placeholder syntax and source/translation key parity.');
  process.exit(0);
}

function discover() {
  const files = [];
  const locales = [];
  for (const entry of fs.readdirSync(localesRoot, { withFileTypes: true })) {
    if (!entry.isDirectory()) continue;
    locales.push(entry.name);
    const dir = path.join(localesRoot, entry.name);
    for (const file of fs.readdirSync(dir, { withFileTypes: true })) {
      if (file.isFile() && file.name.endsWith('.json')) {
        files.push(`locales/${entry.name}/${file.name}`);
      }
    }
  }
  return { files: files.sort(), locales: locales.sort() };
}

function relOf(input) {
  const resolved = path.isAbsolute(input) ? input : path.resolve(repoRoot, input);
  const rel = path.relative(repoRoot, resolved).replace(/\\/g, '/');
  const parts = rel.split('/');
  if (parts.length !== 3 || parts[0] !== 'locales' || !parts[2].endsWith('.json')) {
    throw new Error(`not a locale catalog: ${input}`);
  }
  return rel;
}

let targets;
let expectedLocales;
try {
  const discovered = discover();
  expectedLocales = discovered.locales;
  if (args.length === 0) {
    targets = discovered.files;
  } else {
    const explicit = args.map(relOf);
    for (const rel of explicit) {
      if (!expectedLocales.includes(rel.split('/')[1])) {
        throw new Error(`unknown locale directory: ${rel.split('/')[1]}`);
      }
    }
    const set = new Set(explicit);
    for (const rel of explicit) {
      const [, , name] = rel.split('/');
      for (const locale of expectedLocales) {
        const counterpart = `locales/${locale}/${name}`;
        if (fs.existsSync(path.join(repoRoot, ...counterpart.split('/')))) set.add(counterpart);
      }
    }
    targets = [...set].sort();
  }
} catch (error) {
  console.error(`locale-check: ${error.message}`);
  console.error('Usage: node scripts/locale-check.mjs [locales/<locale>/<name>.json ...]');
  process.exit(2);
}

if (targets.length === 0) {
  console.error('locale-check: no locale catalogs found');
  process.exit(2);
}

const catalogs = {};
for (const rel of targets) {
  catalogs[rel] = fs.readFileSync(path.join(repoRoot, ...rel.split('/')), 'utf8');
}
const violations = checkCatalogs(catalogs, expectedLocales);
for (const violation of violations) {
  console.error(`${violation.file}:${violation.line}: [${violation.rule}] ${violation.message}`);
}
console.log(`locale-check: ${targets.length} file(s), ${violations.length} violation(s).`);
process.exit(violations.length > 0 ? 1 : 0);
