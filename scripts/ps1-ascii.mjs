#!/usr/bin/env node
// Checks that PowerShell scripts are pure ASCII (PS 5.1 reads BOM-less .ps1
// files as ANSI). Zero dependencies; the engine lives in lib/ps1-lint.mjs.
import { readFileSync } from 'node:fs';
import { findNonAscii } from './lib/ps1-lint.mjs';

const args = process.argv.slice(2);
if (args.includes('--help')) {
  console.log('Usage: node scripts/ps1-ascii.mjs <file.ps1> [<file.ps1>...]');
  process.exit(0);
}
if (args.length === 0) {
  console.error('Usage: node scripts/ps1-ascii.mjs <file.ps1> [<file.ps1>...]');
  process.exit(2);
}

let failed = false;
for (const file of args) {
  let text;
  try {
    text = readFileSync(file, 'utf8');
  } catch (error) {
    console.error(`cannot read ${file}: ${error.message}`);
    failed = true;
    continue;
  }
  for (const hit of findNonAscii(text)) {
    console.error(`${file}:${hit.line}:${hit.column}: non-ASCII character (snippet: ${hit.snippet})`);
    failed = true;
  }
}

if (failed) process.exit(1);
console.log(`ps1-ascii: ${args.length} file(s) ok.`);
