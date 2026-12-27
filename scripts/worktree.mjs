#!/usr/bin/env node
// Per-ticket worktree helper. `add <票号> <短名>` creates the worktree of a
// ticket next to the main repository and prints the CARGO_TARGET_DIR and
// WINDS_TEST_ID to use there; `remove <票号>` deletes the worktree, its local
// branch and its target once the branch's PR has merged. Logic that needs no
// git lives in scripts/lib/worktree.mjs.
import { spawnSync } from 'node:child_process';
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import {
  CONFIG_FILE,
  TEST_ID_ENV,
  USAGE,
  branchName,
  classifyIgnored,
  gateDir,
  parseArgs,
  parseWorktreeList,
  planSeeding,
  removalBlockers,
  resolveTarget,
  samePath,
  testId,
  worktreePath,
  worktreesRoot,
} from './lib/worktree.mjs';

const OPTIONS = { encoding: 'utf8', maxBuffer: 64 * 1024 * 1024, windowsHide: true };
const SOURCE = { env: '环境变量', config: '本地配置', default: '默认' };

function fail(message, code = 1) {
  console.error(`worktree: ${message}`);
  process.exit(code);
}

// Captured result of a command; a command that cannot start is an error, never a pass.
function run(cmd, args, cwd) {
  const result = spawnSync(cmd, args, { ...OPTIONS, cwd });
  if (result.error) throw new Error(`cannot start ${cmd}: ${result.error.message}`);
  return result;
}

function git(args, cwd) {
  const result = run('git', args, cwd);
  if (result.status !== 0) throw new Error(`git ${args.join(' ')}: ${result.stderr.trim()}`);
  return result.stdout;
}

const lines = (out) => out.split(/\r?\n/).filter(Boolean);

// The gate directory's optional config: `{ "targetRoot": "..." }`.
function readConfig(gate) {
  const file = path.join(gate, CONFIG_FILE);
  if (!fs.existsSync(file)) return {};
  try {
    const config = JSON.parse(fs.readFileSync(file, 'utf8'));
    return config && typeof config === 'object' ? config : {};
  } catch {
    throw new Error(`${file} 不是合法的 JSON`);
  }
}

// Lists the main worktree's ignored paths that are neither whitelisted nor
// known session state, cache or scratch, as a reminder after `add`.
function review(mainRoot) {
  const list = (args) => lines(git(['ls-files', '--others', '--ignored', '--exclude-standard', ...args], mainRoot));
  let entries = list(['--directory']);
  let sorted = classifyIgnored(entries);
  // A collapsed directory may hide more than the excluded root inside it. Files
  // listed again are never directories, so no further expansion can follow.
  if (sorted.expand.length) {
    const listed = sorted.expand.flatMap((dir) => list(['--', dir]));
    entries = entries.filter((entry) => !sorted.expand.includes(entry)).concat(listed);
    sorted = classifyIgnored(entries);
  }
  if (sorted.review.length === 0) {
    console.log('主工作树的忽略文件均已归类，无需复查。');
    return;
  }
  console.log('主工作树里有未归类的忽略文件，确认是否要播种（加入白名单）或归入排除清单：');
  for (const entry of sorted.review) console.log(`  ${entry}`);
}

function add({ ticket, name, mainRoot, target }) {
  const branch = branchName(ticket, name);
  const dir = worktreePath(mainRoot, ticket);
  // Every check comes before the first write: an existing branch or directory is never overwritten.
  if (fs.existsSync(dir)) throw new Error(`目录已存在：${dir}`);
  if (git(['branch', '--list', branch], mainRoot).trim()) throw new Error(`分支已存在：${branch}`);
  const inherited = process.env.CARGO_TARGET_DIR;
  if (inherited && samePath(inherited, target.dir)) {
    throw new Error(`该工作树的 target 等于继承的 CARGO_TARGET_DIR，并行构建会共用一个目录：${target.dir}`);
  }
  git(['fetch', 'origin', 'main'], mainRoot);
  if (git(['ls-remote', '--heads', 'origin', `refs/heads/${branch}`], mainRoot).trim()) {
    throw new Error(`远端已有分支：${branch}`);
  }
  git(['worktree', 'add', '--no-track', '-b', branch, dir, 'origin/main'], mainRoot);
  fs.mkdirSync(path.join(dir, '.scratch'), { recursive: true });
  const isFile = (file) => fs.statSync(path.join(mainRoot, file), { throwIfNoEntry: false })?.isFile() === true;
  for (const file of planSeeding(isFile)) {
    fs.mkdirSync(path.dirname(path.join(dir, file)), { recursive: true });
    fs.copyFileSync(path.join(mainRoot, file), path.join(dir, file));
  }
  console.log(`已建分支 ${branch} 与工作树 ${dir}（基于 origin/main）。`);
  console.log(`在该工作树运行 cargo 与应用前先设置（target 根目录来源：${SOURCE[target.source]}）：`);
  console.log(`  CARGO_TARGET_DIR=${target.dir}`);
  console.log(`  ${TEST_ID_ENV}=${testId(ticket)}`);
  if (inherited) console.log('注意：当前环境继承了 CARGO_TARGET_DIR，在该工作树内须显式覆盖。');
  review(mainRoot);
}

// Pull requests whose head is the branch. A failing gh refuses the removal:
// only the PR state proves that a squash-merged branch may go.
function pullRequests(branch, cwd) {
  const result = run('gh', ['pr', 'list', '--head', branch, '--state', 'all', '--json', 'state'], cwd);
  let prs;
  try {
    prs = JSON.parse(result.stdout);
  } catch {
    prs = null;
  }
  if (result.status !== 0 || !Array.isArray(prs)) throw new Error(`查不到 ${branch} 的 PR（gh pr list 失败）`);
  return prs;
}

function remove({ ticket, mainRoot, target }) {
  const dir = worktreePath(mainRoot, ticket);
  const worktree = parseWorktreeList(git(['worktree', 'list', '--porcelain'], mainRoot)).find((entry) =>
    samePath(entry.worktree, dir)
  );
  if (!worktree) throw new Error(`没有该票的工作树：${dir}`);
  const branch = (worktree.branch ?? '').replace(/^refs\/heads\//, '');
  const blockers = removalBlockers({
    worktreesRoot: worktreesRoot(mainRoot),
    worktree: dir,
    dirty: git(['status', '--porcelain'], dir).trim() !== '',
    prs: branch ? pullRequests(branch, mainRoot) : [],
    targetRoot: target.root,
    target: target.dir,
  });
  if (blockers.length) {
    throw new Error(`不删除 ${dir}：\n${blockers.map((reason) => `  - ${reason}`).join('\n')}`);
  }
  git(['worktree', 'remove', dir], mainRoot);
  git(['branch', '-D', branch], mainRoot);
  fs.rmSync(target.dir, { recursive: true, force: true });
  console.log(`已移除工作树 ${dir}、本地分支 ${branch} 与 target ${target.dir}。`);
}

function main(command) {
  const localAppData = process.env.LOCALAPPDATA;
  if (!localAppData) throw new Error('LOCALAPPDATA 未设置，无法定位 parallel-gate 目录');
  // The main worktree is the first record; the script may run from any worktree.
  const mainRoot = parseWorktreeList(git(['worktree', 'list', '--porcelain']))[0].worktree;
  const context = {
    ...command,
    mainRoot,
    target: resolveTarget({
      ticket: command.ticket,
      env: process.env,
      localAppData,
      config: readConfig(gateDir(localAppData)),
    }),
  };
  if (command.command === 'add') add(context);
  else remove(context);
}

let command;
try {
  command = parseArgs(process.argv.slice(2));
} catch {
  fail(USAGE, 2);
}
try {
  main(command);
} catch (error) {
  fail(error.message);
}
