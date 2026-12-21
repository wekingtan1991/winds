#!/usr/bin/env node
// Toggle `.scratch/dev-hold`: while present, dev-watch skips rebuilds.
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const repoRoot = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');
const holdFile = path.join(repoRoot, '.scratch', 'dev-hold');
const action = process.argv[2];

if (action === 'on') {
  fs.mkdirSync(path.dirname(holdFile), { recursive: true });
  const reason = process.argv.slice(3).join(' ') || 'manual hold';
  fs.writeFileSync(holdFile, `${new Date().toISOString()} ${reason}\n`, 'utf8');
  console.log(`dev-hold: on (${reason})`);
} else if (action === 'off') {
  if (fs.existsSync(holdFile)) {
    fs.rmSync(holdFile);
    console.log('dev-hold: off');
  } else {
    console.log('dev-hold: already off');
  }
} else if (action === 'status') {
  console.log(fs.existsSync(holdFile) ? 'dev-hold: on' : 'dev-hold: off');
} else {
  console.error('Usage: node scripts/dev-hold.mjs on [reason] | off | status');
  process.exit(2);
}
