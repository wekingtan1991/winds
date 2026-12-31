#!/usr/bin/env node
// Lints commit messages and PR titles for Conventional Commits compliance.
// Zero dependencies; the rules live in scripts/lib/commit-lint.mjs.
import { spawnSync } from 'node:child_process';
import { readFileSync } from 'node:fs';
import {
  authorEmailWarning,
  extractEmail,
  isMergeMessage,
  validateCommitMessage,
  validateSubject,
} from './lib/commit-lint.mjs';

const USAGE = `Usage:
  node scripts/commit-lint.mjs <message-file> [<message-file>...]
  node scripts/commit-lint.mjs --git-log <range>
  node scripts/commit-lint.mjs --stdin
  node scripts/commit-lint.mjs --title <subject>
  node scripts/commit-lint.mjs --title-env <VAR>`;

function fail(message) {
  console.error(message);
  process.exit(2);
}

function readMessageFile(file) {
  let text;
  try {
    text = readFileSync(file, 'utf8');
  } catch (error) {
    fail(`cannot read ${file}: ${error.message}`);
  }
  return { name: file, text, kind: 'message', skipMerges: false, checkAuthorEmail: true };
}

// Returns the messages in a git range as an array of strings.
function collectGitLog(range) {
  const result = spawnSync('git', ['log', '--format=%x00%B', range], {
    encoding: 'utf8',
    maxBuffer: 16 * 1024 * 1024,
    windowsHide: true,
  });
  if (result.error) fail(`git log failed: ${result.error.message}`);
  if (result.status !== 0) fail(`git log failed:\n${result.stderr}`);
  return result.stdout.split('\u0000').map((text) => text.trim()).filter(Boolean);
}

// Author addresses of the non-merge commits in a range; merge commits are
// skipped here just as they are skipped by the message lint.
function collectAuthorEmails(range) {
  const result = spawnSync('git', ['log', '--no-merges', '--format=%ae', range], {
    encoding: 'utf8',
    maxBuffer: 16 * 1024 * 1024,
    windowsHide: true,
  });
  if (result.error) fail(`git log failed: ${result.error.message}`);
  if (result.status !== 0) fail(`git log failed:\n${result.stderr}`);
  return result.stdout.split(/\r?\n/).map((email) => email.trim()).filter(Boolean);
}

// The address the commit-msg hook is about to stamp on the commit.
function currentAuthorEmail() {
  const ident = spawnSync('git', ['var', 'GIT_AUTHOR_IDENT'], { encoding: 'utf8', windowsHide: true });
  if (ident.status === 0) return extractEmail(ident.stdout);
  const config = spawnSync('git', ['config', '--get', 'user.email'], { encoding: 'utf8', windowsHide: true });
  return config.status === 0 ? config.stdout.trim() : '';
}

// Warnings never change the exit code. GitHub Actions renders `::warning::`
// as an annotation; a local terminal gets a plain stderr line.
function emitWarning(message) {
  if (process.env.GITHUB_ACTIONS === 'true') console.log(`::warning::${message}`);
  else console.error(`commit-lint: 警告：${message}`);
}

const args = process.argv.slice(2);
const items = []; // { name, text, kind: 'message' | 'subject', skipMerges, checkAuthorEmail? }
const authorEmails = [];

for (let i = 0; i < args.length; i++) {
  const arg = args[i];
  if (arg === '--help') {
    console.log(USAGE);
    process.exit(0);
  } else if (arg === '--git-log') {
    const range = args[++i];
    if (!range) fail(`missing range after --git-log\n${USAGE}`);
    const name = `git log ${range}`;
    for (const text of collectGitLog(range)) {
      items.push({ name, text, kind: 'message', skipMerges: true });
    }
    authorEmails.push(...collectAuthorEmails(range));
  } else if (arg === '--stdin') {
    items.push({ name: 'stdin', text: readFileSync(0, 'utf8'), kind: 'message', skipMerges: false });
  } else if (arg === '--title') {
    const title = args[++i];
    if (title === undefined) fail(`missing subject after --title\n${USAGE}`);
    items.push({ name: 'title', text: title, kind: 'subject', skipMerges: false });
  } else if (arg === '--title-env') {
    const name = args[++i];
    if (!name) fail(`missing variable name after --title-env\n${USAGE}`);
    const title = process.env[name];
    if (!title) fail(`environment variable ${name} is empty or unset`);
    items.push({ name: `title (${name})`, text: title, kind: 'subject', skipMerges: false });
  } else if (arg.startsWith('--')) {
    fail(`unknown option ${arg}\n${USAGE}`);
  } else {
    items.push(readMessageFile(arg));
  }
}

if (items.length === 0) fail(USAGE);

let checked = 0;
const problems = [];
for (const item of items) {
  if (item.skipMerges && isMergeMessage(item.text)) continue;
  checked++;
  const violations =
    item.kind === 'subject' ? validateSubject(item.text) : validateCommitMessage(item.text);
  for (const violation of violations) {
    problems.push(`${item.name}: [${violation.rule}] ${violation.message}`);
  }
}

if (problems.length > 0) {
  console.error('commit-lint failed:');
  for (const problem of problems) console.error(`  - ${problem}`);
  process.exit(1);
}
if (items.some((item) => item.checkAuthorEmail)) authorEmails.push(currentAuthorEmail());
const warning = authorEmailWarning(authorEmails);
if (warning) emitWarning(warning);
console.log(`commit-lint: ${checked} message(s) ok.`);
