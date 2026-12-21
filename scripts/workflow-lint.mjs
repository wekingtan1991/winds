#!/usr/bin/env node
// Checks GitHub Actions workflow files for the mistakes GitHub only reports
// as an opaque startup failure after the push. It is not a YAML parser.
// Zero dependencies; the engine lives in lib/workflow-lint.mjs.
import { readdirSync, readFileSync } from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { nestedMappingLines, unpinnedActions } from './lib/workflow-lint.mjs';

const USAGE = `Usage:
  node scripts/workflow-lint.mjs [<file.yml>...]
No arguments: check every file in .github/workflows/.`;

const args = process.argv.slice(2);
if (args.includes('--help')) {
  console.log(USAGE);
  process.exit(0);
}
const unknown = args.find((arg) => arg.startsWith('--'));
if (unknown) {
  console.error(`unknown option ${unknown}\n${USAGE}`);
  process.exit(2);
}

const repoRoot = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');
const workflowDir = path.join(repoRoot, '.github', 'workflows');
const files = args.length > 0 ? args : readdirSync(workflowDir).filter((name) => /\.ya?ml$/.test(name)).map((name) => path.join('.github', 'workflows', name));

let failed = false;
for (const file of files) {
  let text;
  try {
    text = readFileSync(path.resolve(repoRoot, file), 'utf8');
  } catch (error) {
    console.error(`cannot read ${file}: ${error.message}`);
    failed = true;
    continue;
  }
  for (const line of nestedMappingLines(text)) {
    console.error(`${file}:${line}: two mappings on one line; start the nested mapping on its own line`);
    failed = true;
  }
  for (const { line, ref } of unpinnedActions(text)) {
    console.error(`${file}:${line}: action ${ref} is not pinned to a full commit SHA`);
    failed = true;
  }
}

if (failed) process.exit(1);
console.log(`workflow-lint: ${files.length} file(s) ok.`);
