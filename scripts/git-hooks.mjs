#!/usr/bin/env node
// Git hook runner. The shims in .githooks/ call it with the hook name and
// forward their arguments; all logic lives here and in lib/git-hooks.mjs.
//   commit-msg <message-file>  lint the message before it enters history
//   pre-commit                 scan the index for secrets, syntax-check staged scripts
//   pre-push                   verify the outgoing range, refuse non-docs pushes to main
// Enable once per clone: git config core.hooksPath .githooks
import { spawnSync } from 'node:child_process';
import { readFileSync } from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { isDocsOnly, parsePushUpdates, syntaxCheckFiles } from './lib/git-hooks.mjs';
import { findNonAscii } from './lib/ps1-lint.mjs';

const USAGE = `Usage: node scripts/git-hooks.mjs <pre-commit|commit-msg|pre-push> [<message-file>]
Called by the shims in .githooks/. Enable once per clone: git config core.hooksPath .githooks`;

const SCRIPTS = path.dirname(fileURLToPath(import.meta.url));
const script = (name) => path.join(SCRIPTS, name);
const MAIN = 'refs/heads/main';
const BASE = 'origin/main';
// Added, copied, modified, renamed and type-changed entries: a deleted path
// has no content left to check.
const CHANGED = ['--diff-filter=ACMRT', '-z', '--name-only'];
const GIT_OPTIONS = { encoding: 'utf8', maxBuffer: 64 * 1024 * 1024, windowsHide: true };

// Git runs hooks from the repository root; a manual call may come from elsewhere.
process.chdir(path.resolve(SCRIPTS, '..'));

function fail(message) {
  console.error(message);
  process.exit(2);
}

// Runs a command with inherited output; stdin is `input`, closed when unset.
// Returns the exit code; a command that cannot start counts as a failure.
function run(cmd, args, input) {
  const result = spawnSync(cmd, args, { stdio: ['pipe', 'inherit', 'inherit'], input, shell: false });
  if (result.error) console.error(`git-hooks: cannot start ${cmd}: ${result.error.message}`);
  return result.error ? 1 : (result.status ?? 1);
}

// Captured git output; a failing command is an error, never a silent pass.
function git(args) {
  const result = spawnSync('git', args, GIT_OPTIONS);
  if (result.error || result.status !== 0) {
    throw new Error(`git ${args.join(' ')} failed: ${result.stderr || result.error?.message}`);
  }
  return result.stdout;
}

const listFiles = (out) => out.split('\0').filter(Boolean);
const exists = (ref) => spawnSync('git', ['rev-parse', '-q', '--verify', ref], { windowsHide: true }).status === 0;

// `node --check` gets the exact staged content from stdin, so a file that is
// only partly staged is checked as it will be committed. Stdin is parsed as
// CommonJS unless told otherwise, which would report every `import` as a
// syntax error; the glue scripts are ES modules.
function syntaxOk(file, source) {
  const result = spawnSync('node', ['--no-warnings', '--input-type=module', '--check'], { ...GIT_OPTIONS, input: source });
  if (result.status === 0) return true;
  // Without the stack trace: the location and the error are what the committer needs.
  const detail = result.stderr.split('\n').filter((line) => line && !/^\s/.test(line) && !line.startsWith('Node.js '));
  console.error(`${file}: ${detail.join('\n') || `node --check exited with ${result.status}`}`);
  return false;
}

function commitMsg(messageFile) {
  if (!messageFile) fail(USAGE);
  // A merge commit carries a generated message that does not follow the convention.
  if (exists('MERGE_HEAD')) return 0;
  let code = run('node', [script('commit-lint.mjs'), messageFile]);
  // The message is committed metadata too: scan it for tokens and identity
  // values before it becomes history. Author email is only a warning, handled
  // by commit-lint above. The dedicated mode reads only the message content:
  // git may pass an absolute path under a user directory for the file.
  if (run('node', [script('secret-scan.mjs'), '--message', messageFile])) code = code || 1;
  return code;
}

function preCommit() {
  const { mjs, ps1 } = syntaxCheckFiles(listFiles(git(['diff', '--cached', ...CHANGED])));
  let code = run('node', [script('secret-scan.mjs'), '--staged']);
  for (const file of mjs) {
    if (!syntaxOk(file, git(['show', `:${file}`]))) code = code || 1;
  }
  // Positions refer to the staged content.
  for (const file of ps1) {
    for (const { line, column } of findNonAscii(git(['show', `:${file}`]))) {
      console.error(`${file}:${line}:${column}: .ps1 must stay pure ASCII`);
      code = code || 1;
    }
  }
  return code;
}

function prePush() {
  for (const { localSha, remoteRef, remoteSha } of parsePushUpdates(readFileSync(0, 'utf8'))) {
    // A new branch has no remote sha: what the push sends is everything since it left main.
    let base = remoteSha;
    if (/^0+$/.test(remoteSha)) {
      if (!exists(BASE)) {
        throw new Error(`new branch has no base ${BASE}: run git fetch origin main first (the first push to an empty remote needs --no-verify)`);
      }
      base = git(['merge-base', localSha, BASE]).trim();
    }
    const files = listFiles(git(['diff', ...CHANGED, base, localSha]));
    if (remoteRef === MAIN && !isDocsOnly(files)) {
      console.error('git-hooks: 拒绝直推 main：本次推送包含非文档改动。');
      console.error('  文档改动仅限 docs/**、根 README.md、GLOSSARY.md 与各级 AGENTS.md；代码改动请推送分支并开 PR。');
      console.error('  确需直推时用 --no-verify，并在提交说明里写明原因。');
      return 1;
    }
    if (files.length > 0 && run('node', [script('verify.mjs'), ...files])) return 1;
    if (run('node', [script('secret-scan.mjs'), '--diff', `${base}..${localSha}`])) return 1;
  }
  return 0;
}

const hook = process.argv[2];
try {
  if (hook === 'commit-msg') process.exitCode = commitMsg(process.argv[3]);
  else if (hook === 'pre-commit') process.exitCode = preCommit();
  else if (hook === 'pre-push') process.exitCode = prePush();
  else fail(USAGE);
} catch (error) {
  console.error(`git-hooks: ${error.message}`);
  process.exitCode = 1;
}
