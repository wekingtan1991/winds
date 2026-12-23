#!/usr/bin/env node
// Nightly-only external-link check for docs/**/*.md and root README.md.
// Zero dependencies; never runs in the per-change verify mapping.
// Usage: node scripts/external-links.mjs [--dry-run] [--timeout <ms>] [--retries <n>]
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import {
  backoffMs,
  classifyStatus,
  DEFAULT_RETRIES,
  DEFAULT_TIMEOUT_MS,
  dedupeLinks,
  EXCLUSIONS,
  extractLinks,
  formatReport,
  isRetryable,
  matchExclusion,
} from './lib/external-links.mjs';

const repoRoot = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');
const args = process.argv.slice(2);

const usage = () => {
  console.log('Usage: node scripts/external-links.mjs [--dry-run] [--timeout <ms>] [--retries <n>]');
  console.log('Checks https:// links in docs/**/*.md and README.md; reports position, host and status only.');
};

let dryRun = false;
let timeoutMs = DEFAULT_TIMEOUT_MS;
let retries = DEFAULT_RETRIES;
for (let i = 0; i < args.length; i++) {
  const arg = args[i];
  if (arg === '--help' || arg === '-h') { usage(); process.exit(0); }
  if (arg === '--dry-run') { dryRun = true; continue; }
  if (arg === '--timeout' || arg === '--retries') {
    const value = Number(args[++i]);
    if (!Number.isInteger(value) || value < 0) {
      console.error(`Invalid value for ${arg}`);
      usage();
      process.exit(2);
    }
    if (arg === '--timeout') timeoutMs = value;
    else retries = value;
    continue;
  }
  console.error(`Unknown option: ${arg}`);
  usage();
  process.exit(2);
}

function collectDocs() {
  const files = ['README.md'];
  const walk = (dir) => {
    for (const entry of fs.readdirSync(dir, { withFileTypes: true })) {
      const full = path.join(dir, entry.name);
      if (entry.isDirectory()) walk(full);
      else if (entry.isFile() && entry.name.endsWith('.md') && entry.name !== 'AGENTS.md') {
        files.push(path.relative(repoRoot, full).replace(/\\/g, '/'));
      }
    }
  };
  walk(path.join(repoRoot, 'docs'));
  return files.map((rel) => ({
    path: rel,
    text: fs.readFileSync(path.join(repoRoot, ...rel.split('/')), 'utf8'),
  }));
}

const sleep = (ms) => new Promise((resolve) => setTimeout(resolve, ms));

async function probe(link) {
  for (let attempt = 0; ; attempt++) {
    try {
      let res = await fetch(link.url, {
        method: 'HEAD',
        redirect: 'follow',
        signal: AbortSignal.timeout(timeoutMs),
      });
      if ([403, 405, 501].includes(res.status)) {
        await res.body?.cancel();
        res = await fetch(link.url, {
          method: 'GET',
          redirect: 'follow',
          signal: AbortSignal.timeout(timeoutMs),
        });
      }
      const status = res.status;
      const retryAfter = res.headers.get('retry-after');
      await res.body?.cancel();
      if (isRetryable(status, null) && attempt < retries) {
        await sleep(backoffMs(attempt, retryAfter));
        continue;
      }
      return { status, error: null };
    } catch (error) {
      const isTimeout = error?.name === 'TimeoutError' || error?.name === 'AbortError';
      if (isTimeout && attempt < retries) {
        await sleep(backoffMs(attempt, null));
        continue;
      }
      return { status: isTimeout ? 'TIMEOUT' : 'ERR', error: isTimeout ? 'timeout' : 'network' };
    }
  }
}

const links = dedupeLinks(extractLinks(collectDocs()));
const results = [];
for (const link of links) {
  const exclusion = matchExclusion(link.url, EXCLUSIONS);
  if (exclusion) {
    results.push({ ...link, category: 'excluded', status: 'EXCLUDED', reason: exclusion.reason });
  } else if (dryRun) {
    results.push({ ...link, category: 'ok', status: 'DRY-RUN' });
  } else {
    const outcome = await probe(link);
    results.push({ ...link, ...outcome, category: classifyStatus(outcome) });
  }
}

const report = formatReport(results);
console.log(report.text);
process.exit(dryRun || report.counts.broken + report.counts['retry-exhausted'] === 0 ? 0 : 1);
