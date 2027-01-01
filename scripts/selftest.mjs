#!/usr/bin/env node
// Self-test for the zero-dependency script logic: the docs-lint engine
// (scripts/lib/docs-lint.mjs), the commit-lint engine (scripts/lib/commit-lint.mjs),
// the secret-scan engine (scripts/lib/secret-scan.mjs), the verify mapping
// (scripts/lib/verify.mjs) and the frame-timing engine (scripts/lib/frame-timing.mjs).
// Also enforces reverse completeness: every registered lint rule must be
// exercised by at least one assertion here. Run: node scripts/selftest.mjs
import path from 'node:path';
import {
  authorEmailWarning,
  extractEmail,
  isMergeMessage,
  isNoreplyEmail,
  nonNoreplyEmails,
  validateCommitMessage,
  validateSubject,
} from './lib/commit-lint.mjs';
import { lintDoc, slugify, headingSlugs, RULES, CONFIG } from './lib/docs-lint.mjs';
import {
  backoffMs,
  classifyStatus,
  dedupeLinks,
  extractLinks,
  formatReport,
  isRetryable,
  matchExclusion,
  MAX_BACKOFF_MS,
} from './lib/external-links.mjs';
import {
  analyzeTrace,
  assertCriterion,
  calibrate,
  CRITERIA,
  EXPERIENCE_TRACE_KIND,
  FALLBACK_REFRESH_NS,
  judgeRuns,
  MIN_PAGE_FILL_SAMPLES,
  pairFrames,
  parseTrace,
  PAGE_FILL_TAIL_NS,
  percentile,
  phaseAt,
  summarize,
  TOLERANCE_NS,
  WALL_KINDS,
  wallClockSummary,
} from './lib/frame-timing.mjs';
import { checkCatalogs, parseTemplate, RULES as LOCALE_RULES } from './lib/locale-check.mjs';
import {
  ARCH_TIERS,
  ARCH_WARNING_DELTA_BYTES,
  BASELINE_VERSION,
  baselineContextProblems,
  baselineFileStem,
  createBaseline,
  judgeArchIncrement,
  judgeRegression,
  median,
  MIN_COMPARE_SAMPLES,
  NOISE_BAND,
  relativeRange,
  REGRESSION_TOLERANCE,
  sessionUsable,
  updateBaseline,
} from './lib/perf-judge.mjs';
import { findNonAscii } from './lib/ps1-lint.mjs';
import { checkRegistry, collectRustTests, parseBaseline, parseRegistry } from './lib/scenario-registry.mjs';
import { isDocsOnly, parsePushUpdates, syntaxCheckFiles } from './lib/git-hooks.mjs';
import {
  addedLinesFromDiff,
  ALLOW_MARKER,
  identityValues,
  mask,
  maskPath,
  parseCommitLog,
  parseExtraIdentities,
  pngMetadataChunks,
  RULES as SECRET_RULES,
  scanCommitMetadata,
  scanPaths,
  scanText,
} from './lib/secret-scan.mjs';
import { plan } from './lib/verify.mjs';
import { nestedMappingLines, unpinnedActions } from './lib/workflow-lint.mjs';
import {
  TARGET_ROOT_ENV,
  branchName,
  classifyIgnored,
  isUnder,
  parseArgs,
  parseWorktreeList,
  planSeeding,
  removalBlockers,
  resolveTarget,
  testId,
  worktreePath,
  worktreesRoot,
} from './lib/worktree.mjs';
import {
  FORBIDDEN_MERGE_FLAGS,
  REQUIRED_CHECKS,
  authorizationDecision,
  evaluateGate,
  lockDecision,
  mergeCommand,
  mergeSucceeded,
  parseLockOwner,
  parseWindsMeta,
  parseWindsReview,
  ticketIn,
} from './lib/pr-merge-gate.mjs';
import {
  JUDGEMENT_CRITERIA,
  archActions,
  behaviorArgs,
  criterionGateProblem,
  expectMismatches,
  experienceArgs,
  fixtureNavActions,
  loadedEnumerationMs,
  medianPrivateBytes,
  normalizeStep,
  parseLoadedMarker,
  parseMemorySample,
  parseOptions as parseProbeOptions,
  probeArgs,
  productArgs,
  scaledBaselinePath,
} from '../tools/winds-probe/ui-smoke.mjs';
import { compareImages, decodePng, diffImage, encodePng } from './lib/pixel-compare.mjs';
import { insert_long_path_aware, inspect_manifest } from './manifest-longpath.mjs';

let passed = 0;
const failures = [];
const coveredRules = new Set();

function check(name, cond, detail) {
  if (cond) {
    passed++;
  } else {
    failures.push(`${name}${detail ? ` — ${detail}` : ''}`);
  }
}

function lint(docPath, text, files = {}) {
  const resolvers = {
    exists: (rel) => rel === docPath || Object.hasOwn(files, rel),
    slugs: (rel) => (Object.hasOwn(files, rel) ? headingSlugs(files[rel]) : new Set()),
  };
  const violations = lintDoc({ path: docPath, text }, resolvers);
  for (const v of violations) coveredRules.add(v.rule);
  return violations;
}

function countOf(violations, rule) {
  return violations.filter((v) => v.rule === rule).length;
}

/** Assert that a document produces exactly `expected` violations of `rule`. */
function expectRule(name, rule, docPath, text, expected, files) {
  coveredRules.add(rule);
  const got = countOf(lint(docPath, text, files), rule);
  check(name, got === expected, `expected ${expected} violation(s) of ${rule}, got ${got}`);
}

// --- slugify (GitHub-compatible anchors, CJK preserved) ---------------------
check('slug: chinese heading', slugify('分步') === '分步', slugify('分步'));
check('slug: numbered heading', slugify('1. 五层总表') === '1-五层总表', slugify('1. 五层总表'));
check('slug: ascii+CJK lowercased', slugify('L0 内环') === 'l0-内环', slugify('L0 内环'));
check('slug: dots stripped', slugify('Node.js') === 'nodejs', slugify('Node.js'));
check('slug: punctuation to double dash', slugify('A — B') === 'a--b', slugify('A — B'));

// --- lead -------------------------------------------------------------------
expectRule('lead: ok page', 'lead', 'docs/a.md', '# 标题\n\n这是导语。\n\n## 小节\n\n正文。\n', 0);
expectRule('lead: missing after H1', 'lead', 'docs/a.md', '# 标题\n\n## 小节\n\n正文。\n', 1);
expectRule('lead: too long', 'lead', 'docs/a.md', `# 标题\n\n${'字'.repeat(CONFIG.leadMaxChars + 1)}\n`, 1);
expectRule('lead: at limit', 'lead', 'docs/a.md', `# 标题\n\n${'字'.repeat(CONFIG.leadMaxChars)}\n`, 0);
expectRule('lead: list before lead', 'lead', 'docs/a.md', '# 标题\n\n- 条目\n\n正文。\n', 1);
expectRule('lead: alert before lead', 'lead', 'docs/a.md', '# 标题\n\n> [!NOTE]\n> 内容\n\n正文。\n', 1);

// --- headings ---------------------------------------------------------------
expectRule('headings: single H1 ok', 'headings', 'docs/a.md', '# 标题\n\n导语。\n\n## 小节\n\n正文。\n', 0);
expectRule('headings: two H1', 'headings', 'docs/a.md', '# 一\n\n导语。\n\n# 二\n', 1);
expectRule('headings: starts at H2', 'headings', 'docs/a.md', '## 一\n\n导语。\n', 2);
expectRule('headings: level skip', 'headings', 'docs/a.md', '# 标题\n\n导语。\n\n### 三级\n', 1);
expectRule('headings: depth beyond 4', 'headings', 'docs/a.md', '# 标题\n\n导语。\n\n## 二\n\n### 三\n\n#### 四\n\n##### 五\n', 1);
expectRule('headings: duplicate name', 'headings', 'docs/a.md', '# 标题\n\n导语。\n\n## 同名\n\n## 同名\n', 1);
expectRule('headings: trailing punctuation', 'headings', 'docs/a.md', '# 标题\n\n导语。\n\n## 结尾。\n', 1);
expectRule('headings: link inside heading', 'headings', 'docs/a.md', '# 标题\n\n导语。\n\n## 看[文档](b.md)\n', 1);
expectRule('headings: whole-bold heading', 'headings', 'docs/a.md', '# 标题\n\n导语。\n\n## **加粗**\n', 1);
expectRule('headings: mixed numbering', 'headings', 'docs/a.md', '# 标题\n\n导语。\n\n## 1. 甲\n\n## 乙\n', 1);
expectRule('headings: numbering gap', 'headings', 'docs/a.md', '# 标题\n\n导语。\n\n## 1. 甲\n\n## 3. 丙\n', 1);
expectRule('headings: numbered steps ok', 'headings', 'docs/a.md', '# 标题\n\n导语。\n\n## 1. 甲\n\n## 2. 乙\n\n## 3. 丙\n', 0);
expectRule('headings: H1 excluded from sibling numbering', 'headings', 'docs/a.md', '# 标题\n\n导语。\n\n## 1. 甲\n\n### 裸小节\n\n## 2. 乙\n', 0);

// --- wording ----------------------------------------------------------------
expectRule('wording: pronoun in prose', 'wording', 'docs/a.md', '# 标题\n\n你可以这样操作。\n', 1);
expectRule('wording: colloquial term', 'wording', 'docs/a.md', '# 标题\n\n这个任务很容易搞定。\n', 1);
expectRule('wording: repeated word counts', 'wording', 'docs/a.md', '# 标题\n\n其实这个其实那个。\n', 2);
expectRule('wording: fenced code exempt', 'wording', 'docs/a.md', '# 标题\n\n导语。\n\n```text\n你\n```\n', 0);
expectRule('wording: inline code exempt', 'wording', 'docs/a.md', '# 标题\n\n运行 `echo 你好` 命令。\n', 0);

// --- links ------------------------------------------------------------------
const LINK_FILES = { 'docs/b.md': '# 目标\n\n正文。\n' };
expectRule('links: ok relative', 'links', 'docs/a.md', '# 标题\n\n导语见[目标](b.md)。\n', 0, LINK_FILES);
expectRule('links: missing file', 'links', 'docs/a.md', '# 标题\n\n见[页面](missing.md)。\n', 1, LINK_FILES);
expectRule('links: ok anchor', 'links', 'docs/a.md', '# 标题\n\n见[目标](b.md#目标)。\n', 0, LINK_FILES);
expectRule('links: missing anchor', 'links', 'docs/a.md', '# 标题\n\n见[目标](b.md#不存在)。\n', 1, LINK_FILES);
expectRule('links: self anchor ok', 'links', 'docs/a.md', '# 标题\n\n导语。\n\n## 分步\n\n见[分步](#分步)。\n', 0);
expectRule('links: self anchor missing', 'links', 'docs/a.md', '# 标题\n\n导语。\n\n见[无](#不存在)。\n', 1);
expectRule('links: banned text 这里', 'links', 'docs/a.md', '# 标题\n\n说明见[这里](b.md)。\n', 1, LINK_FILES);
expectRule('links: external skipped for existence', 'links', 'docs/a.md', '# 标题\n\n见 [Diátaxis](https://diataxis.fr/)。\n', 0);
expectRule('links: fenced code exempt', 'links', 'docs/a.md', '# 标题\n\n导语。\n\n```text\n[页面](missing.md)\n```\n', 0);
expectRule('links: inline code exempt', 'links', 'docs/a.md', '# 标题\n\n示例 `[页面](missing.md)` 不算链接。\n', 0);
expectRule('links: parent-relative path', 'links', 'docs/guide/c.md', '# 标题\n\n见[目标](../b.md)。\n', 0, { 'docs/b.md': '# 目标\n' });
expectRule('dup-link: twice in one paragraph', 'dup-link', 'docs/a.md', '# 标题\n\n先看[目标](b.md)，再看[目标](b.md)。\n', 1, LINK_FILES);
expectRule('dup-link: separate paragraphs ok', 'dup-link', 'docs/a.md', '# 标题\n\n先看[目标](b.md)。\n\n再看[目标](b.md)。\n', 0, LINK_FILES);

// --- table ------------------------------------------------------------------
const TBL_HEAD = '| 项 | 说明 |\n| --- | --- |\n';
expectRule('table: 3 data rows ok', 'table', 'docs/a.md', `# 标题\n\n导语。\n\n${TBL_HEAD}| a | b |\n| c | d |\n| e | f |\n`, 0);
expectRule('table: 2 data rows rejected (header not counted)', 'table', 'docs/a.md', `# 标题\n\n导语。\n\n${TBL_HEAD}| a | b |\n| c | d |\n`, 1);
expectRule('table: 0 data row rejected', 'table', 'docs/a.md', `# 标题\n\n导语。\n\n${TBL_HEAD}`, 1);
expectRule('table: 2 consecutive short tables counted separately', 'table', 'docs/a.md', `${TBL_HEAD}| a | b |\n| c | d |\n\n${TBL_HEAD}| e | f |\n| g | h |\n`, 2);
expectRule('table: fenced code table exempt', 'table', 'docs/a.md', '# 标题\n\n导语。\n\n```text\n| a |\n| --- |\n| 1 |\n```\n', 0);
expectRule('table: non-table pipe line ignored', 'table', 'docs/a.md', '# 标题\n\n导语。\n\n| 单独一行不是表 |\n', 0);
expectRule('table: disable suppresses within range', 'table', 'docs/a.md', `<!-- docs-lint disable=table 特批对照 -->\n${TBL_HEAD}| a | b |\n<!-- docs-lint enable=table -->\n`, 0);

// --- filename ---------------------------------------------------------------
expectRule('filename: bad file name', 'filename', 'docs/Bad_Name.md', '# 标题\n\n导语。\n', 1);
expectRule('filename: bad dir name', 'filename', 'docs/Guide/x.md', '# 标题\n\n导语。\n', 1);
expectRule('filename: README exempt', 'filename', 'docs/README.md', '# 标题\n\n导语。\n', 0);
expectRule('filename: root README out of rule', 'filename', 'README.md', '# 标题\n\n导语。\n', 0);

// --- disable-comment --------------------------------------------------------
expectRule('disable: without reason flagged', 'disable-comment', 'docs/a.md', '<!-- docs-lint disable=wording -->\n\n# 标题\n\n你可以这样操作。\n', 1);
expectRule('disable: unknown rule id', 'disable-comment', 'docs/a.md', '<!-- docs-lint disable=nonexistent 原因 -->\n\n# 标题\n\n导语。\n', 1);
expectRule('disable: suppresses within range', 'wording', 'docs/a.md', '<!-- docs-lint disable=wording 引用禁词原文 -->\n\n# 标题\n\n你可以这样操作。\n\n<!-- docs-lint enable=wording -->\n\n你不再被豁免。\n', 1);

// --- verify plan() ----------------------------------------------------------
function stepSummary(files) {
  return plan(files).map((step) =>
    step.type === 'command' ? `${step.cmd} ${step.args.join(' ')}` : `note:${step.message.slice(0, 12)}`
  );
}
const SECRET = 'node scripts/secret-scan.mjs';
const isSecretStep = (step) => step.type === 'command' && step.args[0] === 'scripts/secret-scan.mjs';
const withoutSecret = (files) => plan(files).filter((step) => !isSecretStep(step));
check(
  'plan: every call starts with the whole-tree secret scan',
  ['AGENTS.md', 'docs/a.md', 'scripts/a.mjs', 'start.bat', 'crates/winds-core/src/lib.rs'].every(
    (file) => stepSummary([file])[0] === SECRET
  )
);
check(
  'plan: docs file maps to docs-lint + manual note',
  JSON.stringify(stepSummary(['docs/a.md'])) ===
    JSON.stringify([SECRET, 'node scripts/docs-lint.mjs docs/a.md', 'note:文档改动：docs-li']),
  JSON.stringify(stepSummary(['docs/a.md']))
);
check(
  'plan: multiple docs files share one docs-lint call',
  JSON.stringify(stepSummary(['docs/a.md', 'docs/b.md'])) ===
    JSON.stringify([SECRET, 'node scripts/docs-lint.mjs docs/a.md docs/b.md', 'note:文档改动：docs-li']),
  JSON.stringify(stepSummary(['docs/a.md', 'docs/b.md']))
);
check(
  'plan: AGENTS.md maps to note only',
  withoutSecret(['AGENTS.md']).every((step) => step.type === 'note') && withoutSecret(['AGENTS.md']).length === 1,
  JSON.stringify(stepSummary(['AGENTS.md']))
);
check(
  'plan: docs/AGENTS.md maps to note only',
  withoutSecret(['docs/AGENTS.md']).length === 1 && withoutSecret(['docs/AGENTS.md'])[0].type === 'note',
  JSON.stringify(stepSummary(['docs/AGENTS.md']))
);
check(
  'plan: GLOSSARY.md maps to glossary note',
  withoutSecret(['GLOSSARY.md']).length === 1 && withoutSecret(['GLOSSARY.md'])[0].type === 'note',
  JSON.stringify(stepSummary(['GLOSSARY.md']))
);
check(
  'plan: script maps to node --check + selftest',
  JSON.stringify(stepSummary(['scripts/foo.mjs'])) ===
    JSON.stringify([SECRET, 'node --check scripts/foo.mjs', 'node scripts/selftest.mjs']),
  JSON.stringify(stepSummary(['scripts/foo.mjs']))
);
check(
  'plan: two scripts dedupe selftest',
  JSON.stringify(stepSummary(['scripts/a.mjs', 'scripts/b.mjs'])) ===
    JSON.stringify([SECRET, 'node --check scripts/a.mjs', 'node --check scripts/b.mjs', 'node scripts/selftest.mjs']),
  JSON.stringify(stepSummary(['scripts/a.mjs', 'scripts/b.mjs']))
);
check(
  'plan: ps1 maps to ps1-ascii',
  JSON.stringify(stepSummary(['tools/x.ps1'])) === JSON.stringify([SECRET, 'node scripts/ps1-ascii.mjs tools/x.ps1']),
  JSON.stringify(stepSummary(['tools/x.ps1']))
);
check(
  'plan: workflow maps to workflow-lint',
  JSON.stringify(stepSummary(['.github/workflows/ci.yml'])) ===
    JSON.stringify([SECRET, 'node scripts/workflow-lint.mjs .github/workflows/ci.yml']),
  JSON.stringify(stepSummary(['.github/workflows/ci.yml']))
);
const MODULE_CYCLES = 'node scripts/module-cycles.mjs';
check(
  'plan: rust crate maps to module-cycles + cargo test',
  JSON.stringify(stepSummary(['crates/winds-core/src/lib.rs'])) ===
    JSON.stringify([SECRET, MODULE_CYCLES, 'cargo test -p winds-core']),
  JSON.stringify(stepSummary(['crates/winds-core/src/lib.rs']))
);
check(
  'plan: src-gpui maps to module-cycles + cargo check -p winds',
  JSON.stringify(stepSummary(['src-gpui/main.rs'])) ===
    JSON.stringify([SECRET, MODULE_CYCLES, 'cargo check -p winds']),
  JSON.stringify(stepSummary(['src-gpui/main.rs']))
);
check(
  'plan: mixed crate and src-gpui files run module-cycles once',
  JSON.stringify(stepSummary(['crates/winds-core/src/lib.rs', 'src-gpui/src/host.rs', 'src-gpui/src/platform/instance.rs'])) ===
    JSON.stringify([
      SECRET,
      MODULE_CYCLES,
      'cargo test -p winds-core',
      'cargo check -p winds',
    ]),
  JSON.stringify(stepSummary(['crates/winds-core/src/lib.rs', 'src-gpui/src/host.rs', 'src-gpui/src/platform/instance.rs']))
);
check(
  'plan: module-cycles script maps to syntax check, selftest and module-cycles',
  JSON.stringify(stepSummary(['scripts/module-cycles.mjs'])) ===
    JSON.stringify([
      SECRET,
      'node --check scripts/module-cycles.mjs',
      'node scripts/selftest.mjs',
      MODULE_CYCLES,
    ]),
  JSON.stringify(stepSummary(['scripts/module-cycles.mjs']))
);
check(
  'plan: docs and locale files do not trigger module-cycles',
  [stepSummary(['docs/a.md']), stepSummary(['locales/zh-CN/ui.json'])].every(
    (steps) => !steps.includes(MODULE_CYCLES)
  )
);
check(
  'plan: Cargo.toml maps to workspace check',
  JSON.stringify(stepSummary(['Cargo.toml'])) === JSON.stringify([SECRET, 'cargo check --workspace']),
  JSON.stringify(stepSummary(['Cargo.toml']))
);
check(
  'plan: locale json maps to locale-check',
  JSON.stringify(stepSummary(['locales/zh-CN/x.json'])) ===
    JSON.stringify([SECRET, 'node scripts/locale-check.mjs locales/zh-CN/x.json']),
  JSON.stringify(stepSummary(['locales/zh-CN/x.json']))
);
check(
  'plan: locales markdown maps to note only',
  withoutSecret(['locales/zh-CN/README.md']).length === 1 && withoutSecret(['locales/zh-CN/README.md'])[0].type === 'note',
  JSON.stringify(stepSummary(['locales/zh-CN/README.md']))
);
check(
  'plan: unmapped path maps to note only',
  withoutSecret(['start.bat']).length === 1 && withoutSecret(['start.bat'])[0].type === 'note',
  JSON.stringify(stepSummary(['start.bat']))
);
check(
  'plan: hook shim maps to note only',
  withoutSecret(['.githooks/pre-commit']).length === 1 && withoutSecret(['.githooks/pre-commit'])[0].type === 'note',
  JSON.stringify(stepSummary(['.githooks/pre-commit']))
);
let threw = false;
try {
  plan(['crates/unknown/src/lib.rs']);
} catch {
  threw = true;
}
check('plan: unknown crate throws', threw);

// --- commit-lint engine -----------------------------------------------------
function expectCommit(name, fn, text, rule, expected) {
  const got = fn(text).filter((violation) => violation.rule === rule).length;
  check(name, got === expected, `expected ${expected} ${rule} violation(s), got ${got}`);
}

expectCommit(
  'commit: valid message',
  validateCommitMessage,
  'feat(core): 支持分页枚举\n\n正文说明。\n',
  'format',
  0
);
expectCommit('commit: valid message without body', validateCommitMessage, 'feat(core): 支持分页枚举', 'breaking', 0);
expectCommit('commit: unknown type', validateCommitMessage, 'build: 重新组织依赖', 'format', 1);
expectCommit('commit: missing colon', validateCommitMessage, 'feat(core) 支持分页', 'format', 1);
expectCommit('commit: empty subject', validateCommitMessage, 'feat(core):', 'format', 1);
expectCommit('commit: no scope ok', validateCommitMessage, 'fix: 修复选区越界', 'format', 0);
expectCommit('commit: bang without footer', validateCommitMessage, 'feat!: 重构数据契约\n\n说明。\n', 'breaking', 1);
expectCommit(
  'commit: footer without bang',
  validateCommitMessage,
  'feat: 重构数据契约\n\nBREAKING CHANGE: 字段改名\n',
  'breaking',
  1
);
expectCommit(
  'commit: bang with footer ok',
  validateCommitMessage,
  'feat!: 重构数据契约\n\nBREAKING CHANGE: 字段改名\n',
  'breaking',
  0
);
expectCommit('commit: CRLF normalized', validateCommitMessage, 'feat(core): 支持分页\r\n\r\n正文。\r\n', 'format', 0);
expectCommit('subject: valid PR title', validateSubject, 'feat(gpui): 文件列表虚拟化', 'format', 0);
expectCommit('subject: plain title rejected', validateSubject, '更新一些文件', 'format', 1);
check('merge: merge commit detected', isMergeMessage('Merge pull request #3 from a/b\n\n正文') === true);
check('merge: normal commit not merge', isMergeMessage('feat: 正常提交') === false);

const noreplyAddress = ['123+builder', 'users.noreply.github.com'].join('@');
const privateAddress = ['zhangsan', 'example.com'].join('@');
const warningText = authorEmailWarning([privateAddress, privateAddress, noreplyAddress]);
check(
  'email: only addresses outside users.noreply.github.com are non-noreply',
  isNoreplyEmail(noreplyAddress) &&
    isNoreplyEmail(noreplyAddress.toUpperCase()) &&
    !isNoreplyEmail(privateAddress) &&
    !isNoreplyEmail('') &&
    nonNoreplyEmails([noreplyAddress, privateAddress, privateAddress]).join() === privateAddress
);
check(
  'email: non-noreply warning counts distinct addresses and never echoes them',
  authorEmailWarning([noreplyAddress]) === null &&
    warningText !== null &&
    warningText.includes('1 个') &&
    !warningText.includes(privateAddress) &&
    !warningText.includes('zhangsan')
);
check(
  'email: git identity address is extracted',
  extractEmail(`Zhang San <${privateAddress}> 1700000000 +0800`) === privateAddress &&
    extractEmail(`Zhang San <${noreplyAddress}> 1700000000 +0800`) === noreplyAddress &&
    extractEmail('no brackets') === ''
);

// --- ps1-ascii engine -------------------------------------------------------
check('ps1: ascii ok', findNonAscii('param([string]$Path)\r\nWrite-Host $Path\r\n').length === 0);
const ps1Hits = findNonAscii('# 清理临时目录\nWrite-Host "完成"\n');
check(
  'ps1: non-ascii per line',
  ps1Hits.length === 2 && ps1Hits[0].line === 1 && ps1Hits[1].line === 2,
  JSON.stringify(ps1Hits)
);
check('ps1: column reported', findNonAscii('x y 中文')[0].column === 5);

// --- secret-scan engine -----------------------------------------------------
// Fixtures are assembled at run time so no literal in this file trips the scanner.
// Each case is [name, text or thunk, rule, expected hits, identities?]; most rows put
// one matchable and one harmless value in the same text and expect exactly one hit.
const cat = (...parts) => parts.join('');
const alphabet = Array.from({ length: 62 }, (_, i) => String.fromCharCode(i < 26 ? 65 + i : i < 52 ? 71 + i : i - 4));
const noisy = Array.from({ length: 40 }, (_, i) => alphabet[(i * 17 + 5) % 62]).join('');
const SECRET_CASES = [

  ['private key', () => cat('-----BEGIN ', 'RSA ', 'PRIVATE KEY-----', ' / ', '-----BEGIN CERTIFICATE-----'), 'private-key', 1],
  ['github token', () => cat('gh', 'p_', 'A'.repeat(36), ' ok ', 'ghp_short'), 'github-token', 1],
  ['github fine-grained token', () => cat('github_pat_', 'a'.repeat(24)), 'github-token', 1],
  ['openai-style key', () => cat('s', 'k-', 'x'.repeat(24), ' task-list-items-are-fine'), 'openai-style-key', 1],
  ['aws key', () => cat('AK', 'IA', 'ABCDEF0123456789', ' AKIA-short'), 'aws-access-key', 1],
  ['linear key', () => cat('lin', '_api_', 'a'.repeat(20), ' lin_api_short'), 'linear-key', 1],
  ['zhipu key', () => cat('0123456789abcdef'.repeat(2), '.abcdefghijklmnop 0123456789abcdef.abcdefghijklmnop'), 'zhipu-key', 1],
  ['jwt', () => cat('eyJ', 'a'.repeat(10), '.', 'b'.repeat(10), '.', 'c'.repeat(10), ' eyJshort.x.y'), 'jwt', 1],
  ['url credentials', () => cat('postgres://', 'user', ':', 'pass', '@db.example.com/x https://example.com/path'), 'url-credentials', 1],
  ['token in query', () => cat('https://example.com/cb?token=', 'a'.repeat(12), '&x=1 https://example.com/cb?token='), 'secret-in-query', 1],
  ['literal assignment', () => cat(['password', ' = "', 'hunter2hunter2', '"'].join(''), ' | password = process.env.PASSWORD'), 'secret-assignment', 1],
  ['high-entropy run', () => cat(noisy, ' winds_view_logic_selection_state_manager'), 'high-entropy', 1],
  ['hex digest is not noisy', () => '0123456789abcdef'.repeat(4), 'high-entropy', 0],

  // Privacy red line.
  ['identity value', 'author: zhangsan-dev', 'identity-literal', 1, ['zhangsan-dev']],
  ['identity not requested', 'author: zhangsan-dev', 'identity-literal', 0],
  ['identity needs a boundary', 'zhangsan-developer', 'identity-literal', 0, ['zhangsan-dev']],
  ['profile path', () => ['C:', '\\', 'Users', '\\', 'someone', '\\', 'Documents', ' ', '%LOCALAPPDATA%', '\\', 'Winds'].join(''), 'profile-path', 1],
  ['unc path', () => ['\\\\', 'FILESRV01', '\\', 'share ', '//example.com/x'].join(''), 'unc-path', 1],
  ['mac address', () => cat(['00', '1A', '2B', '3C', '4D', '5E'].join(':'), ' at 12:30:00'), 'mac-address', 1],
  ['ipv4', () => cat([203, 0, 113, 7].join('.'), ' loopback 127.0.0.1 version 1.99.0'), 'ipv4-address', 1],
  ['ipv6', () => cat(['2001', '0db8', '85a3', '0000', '0000', '8a2e', '0370', '7334'].join(':'), ' fe80::1'), 'ipv6-address', 1],
  ['phone', () => cat(['138', '0013', '8000'].join(''), ' ', ['138', '0013', '800'].join('')), 'phone-cn', 1],
  ['longer number is not a phone', () => ['138', '0013', '8000', '1'].join(''), 'phone-cn', 0],
  ['digits inside a checksum are not a phone', () => cat('checksum = "7eff00be299a', '1', '8769011411', 'c9def0d827e8f2d7bf0c3dbf53633147a8867fd1f"'), 'phone-cn', 0],
  ['id card', () => cat('110101', '1990', '03', '07', '001', 'X 11010119900307001'), 'id-card-cn', 1],
  ['domain sid', () => cat('S-1-5-21-', '1001', '-2002', '-3003', ' S-1-5-18'), 'windows-sid', 1],
  ['machine name', () => cat('DESKTOP-', 'ABC12345', ' desktop-abc12345 x86_64-pc-windows-msvc'), 'machine-name', 1],
  ['product key', () => cat('ABCDE', '-FGHIJ', '-KLMNO', '-PQRST', '-UVW12'), 'product-key', 1],
  ['letter-only groups are not a key', () => cat('ABCDE', '-FGHIJ', '-KLMNO', '-PQRST', '-UVWXY'), 'product-key', 0],
];

const coveredSecretRules = new Set();
for (const [name, text, rule, expected, identities] of SECRET_CASES) {
  const got = scanText(typeof text === 'function' ? text() : text, { identities }).filter((hit) => hit.rule === rule).length;
  if (got > 0) coveredSecretRules.add(rule);
  check(`secret: ${name}`, got === expected, `expected ${expected} ${rule} hit(s), got ${got}`);
}
check('secret: allow marker exempts the line', scanText(cat(ALLOW_MARKER, ' token: ', 'gh', 'p_', 'A'.repeat(36))).length === 0);
const tokenHits = scanText(cat('gh', 'p_', noisy.slice(0, 36)));
check('secret: one span reported once', tokenHits.length === 1 && tokenHits[0].rule === 'github-token', JSON.stringify(tokenHits));

check('secret: sample is masked', mask('abcdefghijklmnop') === '16 字符');
const positioned = scanText(cat('x', ' DESKTOP-', 'ABC12345'))[0];
check('secret: position is 1-based', positioned?.line === 1 && positioned?.column === 3, JSON.stringify(positioned));
const identities = identityValues({
  names: ['Zhang San-dev', 'root'],
  emails: ['12345678+zhangsan@example.com'],
  username: 'zs',
  homeDir: ['C:', '\\', 'Users', '\\', 'zs'].join(''),
  hostname: 'dev',
});
check(
  'secret: identity values filtered',
  JSON.stringify(identities) ===
    JSON.stringify(['12345678+zhangsan@example.com', 'Zhang San-dev', '12345678', 'zhangsan']),
  JSON.stringify(identities)
);

// Path strings, commit metadata, extra local identities and PNG metadata.
const runtimeToken = () => cat('gh', 'p_', 'A'.repeat(36));
const tokenFileName = `docs/${runtimeToken()}.txt`;
const fileNameHits = scanPaths([tokenFileName, 'docs/clean-name.md'], { identities: ['zhangsan-dev'] });
check(
  'secret: file name with a token is hit and clean names are not',
  fileNameHits.length === 1 &&
    fileNameHits[0].path === tokenFileName &&
    fileNameHits[0].rule === 'github-token' &&
    fileNameHits[0].length === 40 &&
    fileNameHits[0].sample === '40 字符',
  JSON.stringify(fileNameHits)
);
const maskedFileName = maskPath(tokenFileName, fileNameHits);
check(
  'secret: masked path replaces the hit with its length only',
  maskedFileName === 'docs/<40 字符>.txt' && !maskedFileName.includes(cat('gh', 'p_')),
  maskedFileName
);
const userDirName = ['C:', '\\', 'Users', '\\', 'someone', '\\', 'notes.txt'].join('');
const userDirPathHits = scanPaths([userDirName]);
check(
  'secret: file name carrying a user directory path is hit and masked',
  userDirPathHits.some((hit) => hit.rule === 'profile-path') &&
    !maskPath(userDirName, userDirPathHits).includes('someone'),
  JSON.stringify(userDirPathHits)
);

const commitHits = scanCommitMetadata(
  {
    sha: 'a'.repeat(40),
    authorName: 'zhangsan-dev',
    authorEmail: cat(['138', '0013', '8000'].join(''), '@example.com'),
    committerName: 'Winds Bot',
    committerEmail: noreplyAddress,
    message: `feat: add ${runtimeToken()}\n\nbody`,
  },
  { identities: ['zhangsan-dev'] }
);
check(
  'secret: commit metadata scans message, author and committer fields',
  commitHits.some((hit) => hit.field === 'message' && hit.rule === 'github-token' && hit.line === 1) &&
    commitHits.some((hit) => hit.field === 'author-name' && hit.rule === 'identity-literal') &&
    commitHits.some((hit) => hit.field === 'author-email' && hit.rule === 'phone-cn') &&
    commitHits.every((hit) => hit.sha === 'a'.repeat(40) && hit.sample.endsWith('字符')),
  JSON.stringify(commitHits)
);
const cleanCommit = {
  sha: 'b'.repeat(40),
  authorName: 'Winds Bot',
  authorEmail: noreplyAddress,
  committerName: 'Winds Bot',
  committerEmail: noreplyAddress,
  message: 'feat: add a scanner',
};
check('secret: clean commit metadata has no hit', scanCommitMetadata(cleanCommit).length === 0);
const parsedCommits = parseCommitLog(
  `${[
    ['a'.repeat(40), 'Zhang San', privateAddress, 'Winds Bot', noreplyAddress, 'subject\n\nbody'].join('\x1f'),
    ['b'.repeat(40), 'Bot', noreplyAddress, 'Bot', noreplyAddress, 'second'].join('\x1f'),
  ].join('\0')}\0`
);
check(
  'secret: git log records parse into sha, identities and full message',
  parsedCommits.length === 2 &&
    parsedCommits[0].sha === 'a'.repeat(40) &&
    parsedCommits[0].authorName === 'Zhang San' &&
    parsedCommits[0].authorEmail === privateAddress &&
    parsedCommits[0].committerName === 'Winds Bot' &&
    parsedCommits[0].committerEmail === noreplyAddress &&
    parsedCommits[0].message === 'subject\n\nbody' &&
    parsedCommits[1].message === 'second',
  JSON.stringify(parsedCommits)
);

const extraParsed = parseExtraIdentities(`old-address@example.com\r\n\nlegacy-handle, 12345678; `);
const extendedIdentities = identityValues({
  extra: '12345678+legacy@example.com\nlegacy-handle',
});
check(
  'secret: extra identity literals parse from env or file text and stay exact',
  extraParsed.join() === 'old-address@example.com,legacy-handle,12345678' &&
    extendedIdentities.includes('12345678+legacy@example.com') &&
    extendedIdentities.includes('legacy-handle') &&
    !extendedIdentities.includes('legacy') &&
    !extendedIdentities.includes('12345678') &&
    identityValues({ extra: 'root\nab' }).length === 0,
  JSON.stringify({ extraParsed, extendedIdentities })
);

const pngChunk = (type, data = Buffer.alloc(0)) => {
  const length = Buffer.alloc(4);
  length.writeUInt32BE(data.length);
  return Buffer.concat([length, Buffer.from(type, 'latin1'), data, Buffer.alloc(4)]);
};
const pngSignature = Buffer.from([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a]);
const pngWith = (...types) =>
  Buffer.concat([
    pngSignature,
    pngChunk('IHDR'),
    ...types.map((type) => pngChunk(type, Buffer.from('payload'))),
    pngChunk('IDAT'),
    pngChunk('IEND'),
  ]);
check(
  'png: clean PNG and non-PNG buffers report no metadata chunk',
  pngMetadataChunks(pngWith()).length === 0 && pngMetadataChunks(Buffer.from('not a png')).length === 0
);
check(
  'png: tEXt, iTXt, zTXt and eXIf chunks are each detected',
  ['tEXt', 'iTXt', 'zTXt', 'eXIf'].every((type) => pngMetadataChunks(pngWith(type)).join() === type) &&
    pngMetadataChunks(pngWith('eXIf', 'tEXt', 'eXIf', 'iTXt')).join() === 'eXIf,tEXt,iTXt',
  JSON.stringify(pngMetadataChunks(pngWith('eXIf', 'tEXt', 'eXIf', 'iTXt')))
);

// Lines a commit range added: the input of `secret-scan --diff`.
const added = addedLinesFromDiff(
  [
    'diff --git a/new.mjs b/new.mjs', '--- a/new.mjs', '+++ b/new.mjs',
    '@@ -1 +1,2 @@', '-old', '+const a = 2;', '+const b = 3;',
    'diff --git a/old.txt b/old.txt', '--- a/old.txt', '+++ /dev/null',
    '@@ -1 +0,0 @@', '-removed',
    'diff --git a/two.txt b/two.txt', '--- a/two.txt', '+++ b/two.txt',
    '@@ -10,0 +11 @@', '+first', '\\ No newline at end of file', '@@ -20,0 +22,2 @@', '+third', '+fourth',
  ].join('\n')
);
check(
  'diff: added lines per file with their new-side numbers',
  JSON.stringify(added) ===
    JSON.stringify([
      { file: 'new.mjs', text: 'const a = 2;\nconst b = 3;', lineNumbers: [1, 2] },
      { file: 'two.txt', text: 'first\nthird\nfourth', lineNumbers: [11, 22, 23] },
    ]),
  JSON.stringify(added)
);
check('diff: empty diff adds nothing', addedLinesFromDiff('').length === 0);
const tokenDiff = [
  'diff --git a/config.env b/config.env', '--- /dev/null', '+++ b/config.env',
  '@@ -0,0 +1 @@', `+TOKEN=${cat('gh', 'p_', 'A'.repeat(36))}`,
].join('\n');
check('diff: a token on an added line is a hit', scanText(addedLinesFromDiff(tokenDiff)[0].text).length === 1);
// Compares the --diff path against scanning the whole added file: both rule
// hits and their new-side positions must match, with exactly one source file.
const diffMatchesFile = (file, lines) => {
  const expected = scanText(lines.join('\n')).map(({ rule, line, column }) => `${rule}@${line}:${column}`);
  const sources = addedLinesFromDiff(
    [
      `diff --git a/${file} b/${file}`, '--- /dev/null', `+++ b/${file}`,
      `@@ -0,0 +1,${lines.length} @@`, ...lines.map((line) => `+${line}`),
    ].join('\n')
  );
  const got = sources.flatMap(({ text, lineNumbers }) =>
    scanText(text).map(({ rule, line, column }) => `${rule}@${lineNumbers[line - 1]}:${column}`)
  );
  return sources.length === 1 && sources[0].file === file && JSON.stringify(got) === JSON.stringify(expected);
};
const sampleToken = () => `TOKEN=${cat('gh', 'p_', 'A'.repeat(36))}`;
check(
  'diff: content line ++ /dev/null does not drop subsequent secrets',
  diffMatchesFile('notes.txt', ['first', '++ /dev/null', sampleToken(), '++ /dev/null'])
);
check(
  'diff: content line ++ <name> keeps attribution and token prefixes inert',
  diffMatchesFile('notes.txt', [
    '++ ghost.txt',
    sampleToken(),
    '++++ not a header',
    '@@ -1 +1 @@',
    'diff --git a/fake b/fake',
    sampleToken(),
  ])
);

// --- git hook helpers -------------------------------------------------------
check(
  'docs-only: every docs path counts, an empty range too',
  isDocsOnly(['docs/a.md', 'docs/x/AGENTS.md', 'README.md', 'GLOSSARY.md', 'crates/w/AGENTS.md']) && isDocsOnly([])
);
check(
  'docs-only: any other file fails the range',
  !isDocsOnly(['docs/a.md', 'scripts/git-hooks.mjs']) && !isDocsOnly(['README.md.bak']) && !isDocsOnly(['x/README.md'])
);
const updates = parsePushUpdates(
  ['refs/heads/feature 1a2b3c4d refs/heads/feature 0000000000', 'refs/heads/gone 0000000000 refs/heads/gone 5a6b7c8d', '', 'x'].join('\r\n')
);
check(
  'push updates: parsed, deletions and malformed lines dropped',
  updates.length === 1 && updates[0].localSha === '1a2b3c4d' && updates[0].remoteRef === 'refs/heads/feature',
  JSON.stringify(updates)
);
check(
  'syntax checks: staged scripts split by kind',
  JSON.stringify(syntaxCheckFiles(['scripts/a.mjs', 'tools/b.ps1', 'docs/c.md', 'lib/d.js'])) ===
    JSON.stringify({ mjs: ['scripts/a.mjs', 'lib/d.js'], ps1: ['tools/b.ps1'] })
);

// --- workflow-lint engine ---------------------------------------------------
const nested = ['jobs:', 'permissions: contents: read', '  - run: echo "Error: x"', '  # a: b: c', "  - run: 'a: b'"].join('\n');
check(
  'workflow: two mappings on one line',
  JSON.stringify(nestedMappingLines(nested)) === '[2]',
  JSON.stringify(nestedMappingLines(nested))
);
const uses = [
  '- uses: actions/checkout@v4 # v4',
  '- uses: owner/action@1234567',
  '- uses: ./local',
  '- uses: a/b@0123456789abcdef0123456789abcdef01234567 # v1',
].join('\n');
check(
  'workflow: actions must be pinned to a full SHA',
  JSON.stringify(unpinnedActions(uses)) ===
    JSON.stringify([
      { line: 1, ref: 'actions/checkout@v4' },
      { line: 2, ref: 'owner/action@1234567' },
    ]),
  JSON.stringify(unpinnedActions(uses))
);

// --- frame-timing engine (ADR-0006) ------------------------------------------
const PERIOD_NS = 16_666_667;
const WARMUP_NS = 1e9;

/**
 * A synthetic probe trace: `staticFrames` still frames `staticPeriodNs` apart,
 * then `scenarioFrames` animated ones whose frame work is `workNs`.
 * `staticDropEvery` and `dropEvery` leave every n-th refresh of that phase
 * without a frame; `hiddenAt` and `activeAt` mark one scenario render where the
 * window was hidden or had focus.
 */
function syntheticTrace({
  staticFrames = 150,
  staticPeriodNs = PERIOD_NS,
  staticDropEvery = 0,
  scenarioFrames = 200,
  workNs = 3e6,
  dropEvery = 0,
  hiddenAt = -1,
  activeAt = -1,
  platformNs = PERIOD_NS,
} = {}) {
  const draws = [];
  const presents = [];
  const samples = [];
  const push = (signal, drawNs, sample) => {
    const dirty = signal + 1e6;
    const start = dirty + 3e4;
    const end = start + drawNs;
    presents.push({ start: end + 1e4, end: end + 1e4 + 8e5 });
    draws.push({ start, end, dirty, signal, invalidations: 1, refreshNs: PERIOD_NS, phasesNs: [drawNs / 2, drawNs / 4, drawNs / 4] });
    if (sample) samples.push({ at: start, ...sample });
  };
  for (let index = 0; index < staticFrames; index += 1) {
    const signal = WARMUP_NS + 1e6 + index * staticPeriodNs;
    if (signal >= WARMUP_NS + 2.5e9) break;
    if (staticDropEvery && index % staticDropEvery === 0) continue;
    push(signal, 1e6, null);
  }
  const scenarioStart = WARMUP_NS + 2.5e9 + 1e6;
  for (let index = 0; index < scenarioFrames; index += 1) {
    if (dropEvery && index % dropEvery === 0) continue;
    push(
      scenarioStart + index * PERIOD_NS,
      Math.max(1e5, workNs - 4e4),
      { visible: index !== hiddenAt, active: index === activeAt }
    );
  }
  return {
    format: 1,
    kind: 'winds-frame-timing',
    testId: 'winds-test-selftest',
    build: { debugAssertions: true },
    fixture: { profile: 'typical-500', entries: 500, dirs: 75 },
    window: { width: 1500, height: 1000, scaleFactor: 1.25, rowHeight: 36, listHeight: 736 },
    tokens: {},
    scenario: {},
    environment: { refreshIntervalNs: platformNs, reduceMotion: false, powerMode: 'HighPower', thermalState: 'Nominal' },
    timeline: { warmupNs: WARMUP_NS, calibrationNs: 2.5e9, scenarioNs: 10e9 },
    draws,
    presents,
    samples,
  };
}

/**
 * The same frames re-labeled as an experience trace, with wall-clock samples:
 * `pageFillNs`, `firstWindowNs` and `switchNs` are the durations in ns each
 * kind reports. A trace without a `wallClock` key measures no page fills.
 */
function experienceTrace({ pageFillNs = [100e6, 120e6], firstWindowNs = [80e6], switchNs = [5e6, 7e6, 9e6], wallClock = true, ...frames } = {}) {
  const trace = { ...syntheticTrace(frames), kind: EXPERIENCE_TRACE_KIND };
  if (wallClock) {
    trace.wallClock = [
      ...firstWindowNs.map((ns) => ({ kind: 'firstWindow', ns })),
      ...switchNs.map((ns) => ({ kind: 'switch', ns })),
      ...pageFillNs.map((ns) => ({ kind: 'pageFill', ns })),
    ];
  }
  return trace;
}

check(
  'frame-timing: nearest-rank percentile',
  percentile(Array.from({ length: 20 }, (_, i) => i + 1), 0.95) === 19 && percentile([], 0.95) === null
);
check(
  'frame-timing: summary rounds the mean',
  JSON.stringify(summarize([1, 2, 3, 4])) ===
    JSON.stringify({ samples: 4, meanNs: 3, p50Ns: 2, p95Ns: 4, p99Ns: 4, maxNs: 4 }),
  JSON.stringify(summarize([1, 2, 3, 4]))
);
check(
  'frame-timing: a present takes the latest undrawn frame',
  (() => {
    const trace = {
      draws: [
        { start: 10, end: 20, dirty: 5, signal: 0 },
        { start: 30, end: 40, dirty: 25, signal: 20 },
      ],
      presents: [{ start: 50, end: 60 }, { start: 70, end: 80 }],
    };
    const frames = pairFrames(trace);
    return (
      frames.length === 3 &&
      frames[0].present === null &&
      frames[1].present?.end === 60 &&
      frames[2].draw === null &&
      pairFrames({ draws: [], presents: [{ start: 1, end: 2 }] })[0].draw === null
    );
  })()
);
check(
  'frame-timing: phases follow the timeline',
  ['warmup', 'calibration', 'scenario', 'done'].join() ===
    [0.5, 1, 3, 6]
      .map((at) => phaseAt({ warmupNs: 1, calibrationNs: 2, scenarioNs: 3 }, at))
      .join()
);
{
  const trace = syntheticTrace();
  const calibration = calibrate(pairFrames(trace), trace);
  check(
    'frame-timing: the static scene calibrates the refresh period',
    calibration.trusted &&
      calibration.method === 'static-scene' &&
      Math.abs(calibration.refreshNs - PERIOD_NS) < 10 &&
      calibration.hz === 60 &&
      calibration.frames === 150 &&
      calibration.dropped === 0,
    calibration.reasons.join('; ')
  );
  const slowDisplay = syntheticTrace({ platformNs: 33_333_333 });
  const throttled = calibrate(pairFrames(slowDisplay), slowDisplay);
  check(
    'frame-timing: a platform disagreement falls back to 60 hz',
    !throttled.trusted &&
      throttled.method === 'fallback-60hz' &&
      throttled.refreshNs === FALLBACK_REFRESH_NS &&
      throttled.reasons.length === 1 &&
      throttled.reasons[0].includes('disagrees'),
    throttled.reasons.join('; ')
  );
  const thin = syntheticTrace({ staticFrames: 20, staticPeriodNs: 100e6 });
  const short = calibrate(pairFrames(thin), thin);
  check(
    'frame-timing: too few static frames fall back to 60 hz',
    !short.trusted && short.reasons[0].startsWith('only 20 static frames'),
    short.reasons.join('; ')
  );
  const halved = syntheticTrace({ staticPeriodNs: 33_333_333 });
  const halfRate = calibrate(pairFrames(halved), halved);
  check(
    'frame-timing: a window presented at half rate is not a calibration',
    !halfRate.trusted &&
      halfRate.measuredNs > 33_000_000 &&
      halfRate.reasons.length === 1 &&
      halfRate.reasons[0].includes('disagrees'),
    halfRate.reasons.join('; ')
  );
  const stuttering = syntheticTrace({ staticDropEvery: 16 });
  const dropping = calibrate(pairFrames(stuttering), stuttering);
  check(
    'frame-timing: a static scene that drops frames is not a calibration',
    !dropping.trusted && dropping.reasons.length === 1 && dropping.reasons[0].includes('dropped'),
    dropping.reasons.join('; ')
  );

  const fast = analyzeTrace(syntheticTrace(), 'fast');
  check(
    'frame-timing: fast frames pass every criterion',
    CRITERIA.every((criterion) => fast.verdicts[criterion] === 'PASS') &&
      fast.validity.ok &&
      fast.limitNs === PERIOD_NS + TOLERANCE_NS &&
      fast.scenario.frames === 200 &&
      fast.scenario.metrics.frameWork.p95Ns === 3e6 &&
      fast.scenario.lateFrames === 0,
    JSON.stringify(fast.verdicts)
  );
  const slow = analyzeTrace(syntheticTrace({ workNs: 20e6 }), 'slow');
  check(
    'frame-timing: slow frames fail work, draw and latency',
    slow.verdicts.frameWork === 'FAIL' &&
      slow.verdicts.drawDuration === 'FAIL' &&
      slow.verdicts.dirtyToPresent === 'FAIL' &&
      slow.verdicts.presentInterval === 'PASS' &&
      slow.scenario.lateFrames === 200 &&
      slow.scenario.missedRefreshes.one === 200,
    JSON.stringify(slow.verdicts)
  );
  const choppy = analyzeTrace(syntheticTrace({ dropEvery: 10 }), 'choppy');
  check(
    'frame-timing: dropped frames fail the interval criterion only',
    choppy.verdicts.presentInterval === 'FAIL' &&
      choppy.verdicts.frameWork === 'PASS' &&
      choppy.verdicts.drawDuration === 'PASS' &&
      choppy.verdicts.dirtyToPresent === 'PASS' &&
      choppy.scenario.frames === 180 &&
      choppy.scenario.droppedIntervals === 19 &&
      choppy.validity.ok,
    JSON.stringify(choppy.verdicts)
  );
  const hidden = analyzeTrace(syntheticTrace({ hiddenAt: 50 }), 'hidden');
  check(
    'frame-timing: a hidden window is a measurement failure',
    hidden.verdicts.frameWork === 'MEASURE-FAIL' &&
      hidden.validity.problems.length === 1 &&
      hidden.validity.problems[0].includes('not visible'),
    hidden.validity.problems.join('; ')
  );
  const focused = analyzeTrace(syntheticTrace({ activeAt: 50 }), 'focused');
  check(
    'frame-timing: a focused probe window is a measurement failure',
    focused.verdicts.presentInterval === 'MEASURE-FAIL' && focused.validity.problems[0].includes('active'),
    focused.validity.problems.join('; ')
  );
  check('frame-timing: a dev build is a warning, not a failure', fast.validity.warnings.includes('dev build: debug assertions on'));

  check(
    'frame-timing: three passes in a row',
    judgeRuns([slow, fast, fast, fast], 'frameWork').verdict === 'PASS' &&
      judgeRuns([fast, slow, fast], 'frameWork').verdict === 'FAIL' &&
      judgeRuns([fast, hidden, fast], 'frameWork').verdict === 'MEASURE-FAIL' &&
      judgeRuns([fast, fast], 'frameWork').verdict === 'INCOMPLETE'
  );
  let threw = false;
  try {
    assertCriterion('fps');
  } catch {
    threw = true;
  }
  check('frame-timing: an unknown criterion throws', threw && assertCriterion('frameWork') === 'frameWork');
  let badRuns = false;
  try {
    judgeRuns([fast], 'fps');
  } catch {
    badRuns = true;
  }
  check('frame-timing: judgeRuns rejects an unknown criterion', badRuns);
  let rejected = '';
  try {
    parseTrace('{"kind":"other"}');
  } catch (error) {
    rejected = error.message;
  }
  let untimed = false;
  try {
    parseTrace(JSON.stringify({ format: 1, kind: 'winds-frame-timing', draws: [], presents: [], samples: [] }));
  } catch {
    untimed = true;
  }
  check(
    'frame-timing: rejects foreign json and untimed traces',
    rejected.includes('not a winds-frame-timing') && untimed && parseTrace(JSON.stringify(trace)).draws.length === 350
  );
}

// --- experience wall clock ---------------------------------------------------
{
  check(
    'frame-timing: the engine parses both probe kinds',
    parseTrace(JSON.stringify(syntheticTrace())).draws.length === 350 &&
      parseTrace(JSON.stringify(experienceTrace())).draws.length === 350
  );
  const summary = wallClockSummary(experienceTrace());
  check(
    'frame-timing: the wall clock summarizes every kind separately',
    WALL_KINDS.join() === 'firstWindow,switch,pageFill' &&
      summary.firstWindow.samples === 1 &&
      summary.switch.samples === 3 &&
      summary.pageFill.samples === 2 &&
      summary.pageFill.p95Ns === 120e6 &&
      wallClockSummary(syntheticTrace()).pageFill.samples === 0
  );
  const passing = analyzeTrace(experienceTrace(), 'experience-pass');
  check(
    'frame-timing: a filled page-fill tail passes',
    passing.verdicts.pageFill === 'PASS' &&
      passing.wallClock.pageFill.samples === 2 &&
      passing.wallClock.switch.p95Ns === 9e6 &&
      passing.wallClock.firstWindow.meanNs === 80e6,
    JSON.stringify(passing.verdicts)
  );
  const slow = analyzeTrace(experienceTrace({ pageFillNs: [100e6, PAGE_FILL_TAIL_NS + 1] }), 'experience-slow');
  check(
    'frame-timing: a page-fill tail beyond 200 ms fails',
    slow.verdicts.pageFill === 'FAIL' && slow.verdicts.frameWork === 'PASS',
    JSON.stringify(slow.verdicts)
  );
  const empty = analyzeTrace(experienceTrace({ wallClock: false }), 'experience-empty');
  const hidden = analyzeTrace(experienceTrace({ hiddenAt: 50 }), 'experience-hidden');
  check(
    'frame-timing: no fills or a broken validity is a measurement failure',
    empty.verdicts.pageFill === 'MEASURE-FAIL' &&
      hidden.verdicts.pageFill === 'MEASURE-FAIL' &&
      MIN_PAGE_FILL_SAMPLES === 1,
    JSON.stringify({ empty: empty.verdicts, hidden: hidden.verdicts })
  );
  const synthetic = analyzeTrace(syntheticTrace(), 'synthetic');
  check(
    'frame-timing: a synthetic trace measures no page fills and reports no wall clock',
    synthetic.verdicts.pageFill === 'MEASURE-FAIL' && synthetic.wallClock === undefined
  );
  check(
    'frame-timing: the page-fill verdict follows the three-run rule',
    judgeRuns([slow, passing, passing, passing], 'pageFill').verdict === 'PASS' &&
      judgeRuns([passing, slow, passing], 'pageFill').verdict === 'FAIL' &&
      judgeRuns([passing, empty, passing], 'pageFill').verdict === 'MEASURE-FAIL' &&
      judgeRuns([passing, passing], 'pageFill').verdict === 'INCOMPLETE'
  );
  let noVerdict = false;
  try {
    judgeRuns([{ verdicts: {} }, { verdicts: {} }, { verdicts: {} }], 'pageFill');
  } catch {
    noVerdict = true;
  }
  check(
    'frame-timing: judgeRuns demands reports that carry the criterion',
    noVerdict && assertCriterion('pageFill') === 'pageFill'
  );
}

// --- probe driver: criterion gate -------------------------------------------
{
  const probeOptions = (criterion) => parseProbeOptions(['--steps', 'steps.json', '--criterion', criterion]);
  check(
    'winds-probe: only the three judgement criteria are accepted',
    JUDGEMENT_CRITERIA.join() === 'frameWork,drawDuration,dirtyToPresent' &&
      ['frameWork', 'drawDuration', 'dirtyToPresent', 'pageFill'].every((criterion) => probeOptions(criterion).criterion === criterion)
  );
  const experienceStep = normalizeStep({ type: 'experience' }, 0);
  let rejectedExperience = 0;
  for (const raw of [
    { type: 'experience', calibrationMs: 499 },
    { type: 'experience', scenarioMs: 999 },
    { type: 'experience', runs: 0 },
    { type: 'experience', id: 'Bad Id' },
    { type: 'experience', fixture: 'Typical 500' },
  ]) {
    try {
      normalizeStep(raw, 0);
    } catch {
      rejectedExperience += 1;
    }
  }
  check(
    'winds-probe: the experience step defaults to the recorded timeline and rejects broken fields',
    experienceStep.type === 'experience' &&
      experienceStep.id === 'experience' &&
      experienceStep.fixture === 'typical-500' &&
      experienceStep.runs === 3 &&
      experienceStep.calibrationMs === 2500 &&
      experienceStep.scenarioMs === 10000 &&
      rejectedExperience === 5 &&
      JSON.stringify(experienceArgs(experienceStep, 'm.json', 't.json')) ===
        JSON.stringify(['--perf-experience', '--fixture', 'm.json', '--trace-out', 't.json', '--calibration-ms', '2500', '--scenario-ms', '10000'])
  );
  check(
    'winds-probe: pageFill judges experience steps only',
    criterionGateProblem('pageFill', [{ type: 'experience', id: 'real' }]) === null &&
      criterionGateProblem('frameWork', [{ type: 'experience', id: 'real' }]) === null &&
      criterionGateProblem('frameWork', [{ type: 'arch-scale', id: 'arch' }]) === null &&
      (criterionGateProblem('pageFill', [{ type: 'frame-timing', id: 'synthetic' }]) ?? '').includes(
        'does not judge a frame-timing step'
      )
  );
  let rejected = '';
  try {
    probeOptions('presentInterval');
  } catch (error) {
    rejected = error.message;
  }
  check(
    'winds-probe: presentInterval is rejected as observation only',
    rejected.includes('observation only') && rejected.includes('frameWork, drawDuration, dirtyToPresent'),
    rejected
  );
  const inactive = normalizeStep({ type: 'frame-timing' }, 0);
  const active = normalizeStep({ type: 'frame-timing', active: true }, 0);
  let badActive = false;
  try {
    normalizeStep({ type: 'frame-timing', active: 'yes' }, 0);
  } catch {
    badActive = true;
  }
  check(
    'winds-probe: active step defaults to false and passes --probe-active when set',
    inactive.active === false &&
      active.active === true &&
      badActive &&
      !probeArgs(inactive, 'm.json', 't.json').includes('--probe-active') &&
      probeArgs(active, 'm.json', 't.json').includes('--probe-active') &&
      probeArgs(active, 'm.json', 't.json').length === probeArgs(inactive, 'm.json', 't.json').length + 1
  );
  const product = normalizeStep({ type: 'product-window' }, 0);
  const productActive = normalizeStep({ type: 'product-window', id: 'host', holdMs: 500, active: true }, 1);
  let rejectedProduct = 0;
  for (const raw of [
    { type: 'product-window', holdMs: 0 },
    { type: 'product-window', holdMs: 60001 },
    { type: 'product-window', active: 'yes' },
    { type: 'product-window', id: 'Bad Id' },
    { type: 'unknown' },
  ]) {
    try {
      normalizeStep(raw, 0);
    } catch {
      rejectedProduct += 1;
    }
  }
  check(
    'winds-probe: product-window step defaults, arguments and rejected inputs',
    product.type === 'product-window' &&
      product.id === 'product-window' &&
      product.holdMs === 2000 &&
      product.active === false &&
      productActive.id === 'host' &&
      productActive.holdMs === 500 &&
      productActive.active === true &&
      productArgs(product).join() === '--probe-exit-ms,2000' &&
      productArgs(productActive).join() === '--probe-exit-ms,500,--probe-active' &&
      rejectedProduct === 5
  );
}

// --- probe driver: behavior steps and pixel compare -------------------------
{
  const solid = { width: 2, height: 2, data: new Uint8Array(16).fill(255) };
  const decoded = decodePng(encodePng(solid));
  check(
    'pixel-compare: png encode/decode roundtrip preserves RGBA pixels',
    decoded.width === 2 &&
      decoded.height === 2 &&
      Buffer.compare(Buffer.from(decoded.data), Buffer.from(solid.data)) === 0
  );
  const darker = { width: 2, height: 2, data: new Uint8Array(solid.data) };
  darker.data[0] = 250;
  const exact = compareImages(solid, decoded);
  const off = compareImages(solid, darker);
  const tolerant = compareImages(solid, darker, { tolerance: 5 });
  const within = compareImages(solid, darker, { tolerance: 0, maxDiffPixels: 1 });
  const sized = compareImages(solid, { width: 1, height: 1, data: new Uint8Array(4).fill(255) });
  check(
    'pixel-compare: exact, tolerance, maxDiffPixels and size mismatch judgements',
    exact.withinTolerance &&
      exact.diffPixels === 0 &&
      !off.withinTolerance &&
      off.diffPixels === 1 &&
      off.maxChannelDelta === 5 &&
      tolerant.withinTolerance &&
      tolerant.diffPixels === 0 &&
      within.withinTolerance &&
      within.diffPixels === 1 &&
      !sized.withinTolerance &&
      !sized.sameSize
  );
  const visual = diffImage(solid, darker, 0);
  check(
    'pixel-compare: diff image highlights changed pixels',
    visual.width === 2 && visual.data[0] === 255 && visual.data[1] === 0 && visual.data[4] === 89
  );
  let badPng = false;
  try {
    decodePng(Buffer.from('not a png'));
  } catch {
    badPng = true;
  }
  check('pixel-compare: rejects non-PNG input', badPng);

  const behavior = normalizeStep({ type: 'behavior' }, 0);
  const full = normalizeStep(
    {
      type: 'behavior',
      id: 'skeleton',
      runs: 2,
      baseline: 'tools/winds-probe/baselines/skeleton.png',
      tolerance: 2,
      maxDiffPixels: 4,
      expect: { window: { active: false } },
      fixture: 'typical-500',
      actions: [{ action: 'wait', ms: 1 }],
    },
    0
  );
  let rejectedBehavior = 0;
  for (const raw of [
    { type: 'behavior', runs: 0 },
    { type: 'behavior', runs: 11 },
    { type: 'behavior', baseline: 'base.txt' },
    { type: 'behavior', expect: [] },
    { type: 'behavior', actions: [] },
    { type: 'behavior', actions: [{ action: 'wait' }, 'x'] },
    { type: 'behavior', tolerance: 256 },
    { type: 'behavior', maxDiffPixels: -1 },
    { type: 'behavior', id: 'Bad Id' },
  ]) {
    try {
      normalizeStep(raw, 0);
    } catch {
      rejectedBehavior += 1;
    }
  }
  const behaviorPaths = { actionsPath: 'a.json', screenshotPath: 's.png', statePath: 'st.json' };
  check(
    'winds-probe: behavior step defaults, args and rejected inputs',
    behavior.type === 'behavior' &&
      behavior.id === 'behavior' &&
      behavior.runs === 1 &&
      behavior.actions === null &&
      behavior.expect === null &&
      behavior.baseline === null &&
      behavior.tolerance === 0 &&
      behavior.maxDiffPixels === 0 &&
      full.runs === 2 &&
      full.tolerance === 2 &&
      full.maxDiffPixels === 4 &&
      behaviorArgs(behavior, behaviorPaths).join() === '--test-screenshot,s.png,--test-state,st.json' &&
      behaviorArgs(full, behaviorPaths).join() === '--test-actions,a.json,--test-screenshot,s.png,--test-state,st.json' &&
      rejectedBehavior === 9
  );
  check(
    'winds-probe: baselines carry the scale factor in their name',
    scaledBaselinePath('C:/repo/baselines/skeleton.png', 1).endsWith('skeleton@1x.png') &&
      scaledBaselinePath('C:/repo/baselines/skeleton.png', 1.25).endsWith('skeleton@1.25x.png') &&
      scaledBaselinePath('C:/repo/baselines/skeleton.png', 2).endsWith('skeleton@2x.png') &&
      scaledBaselinePath('C:/repo/baselines/skeleton.png', 10).endsWith('skeleton@10x.png')
  );
  let badFixture = false;
  try {
    normalizeStep({ type: 'behavior', fixture: 'bad/name' }, 0);
  } catch {
    badFixture = true;
  }
  const fixtureNav = fixtureNavActions('C:\\fixtures\\typical-500\\data');
  check(
    'winds-probe: behavior fixture field builds fixture navigation actions and rejects bad names',
    behavior.fixture === null &&
      full.fixture === 'typical-500' &&
      badFixture &&
      JSON.stringify(fixtureNav) === JSON.stringify([
        { action: 'key', key: 'ctrl+l' },
        { action: 'type', text: 'C:\\fixtures\\typical-500\\data' },
        { action: 'key', key: 'enter' },
        { action: 'wait-loaded', maxMs: 20000 },
        { action: 'wait', ms: 100 },
      ]) &&
      behaviorArgs({ ...behavior, actions: fixtureNav }, behaviorPaths).join() ===
        '--test-actions,a.json,--test-screenshot,s.png,--test-state,st.json'
  );
  const state = {
    window: { active: false, scaleFactor: 1.25 },
    page: { breadcrumbs: ['此电脑'], status: '项目总数：0' },
  };
  check(
    'winds-probe: expect matches an object subset and reports mismatches',
    expectMismatches(state, { window: { active: false }, page: { breadcrumbs: ['此电脑'] } }).length === 0 &&
      expectMismatches(state, { window: { active: true } }).length === 1 &&
      expectMismatches(state, { window: { missing: 1 } })[0].includes('missing') &&
      expectMismatches(state, { page: { breadcrumbs: ['其他'] } })[0].includes('page.breadcrumbs')
  );
  const update = parseProbeOptions(['--steps', 'steps.json', '--update-baseline']);
  check('winds-probe: --update-baseline is parsed', update.updateBaseline === true);
}

// --- perf-judge: regression layer (ADR-0006) ---------------------------------
{
  const key = { fixture: 'typical-500', count: 500, seed: 20261222, buildProfile: 'dev', criterion: 'frameWork' };
  const identity = { machine: 'guid-1', os: '10.0.1', arch: 'x64' };
  const engine = { verdictVersion: 1, traceFormat: 1 };
  const context = { key, identity, engine };
  const million = 1e6;
  const samples = [2.0, 2.1, 2.2, 2.1, 2.0].map((ms) => ms * million);
  const record = createBaseline({ key, identity, engine, samplesNs: samples, atUtc: '2026-12-29T00:00:00Z', trigger: 'generate' });
  check(
    'perf-judge: a baseline record is active and carries the context',
    record.version === BASELINE_VERSION &&
      record.status === 'active' &&
      record.medianNs === 2.1 * million &&
      record.history.length === 1 &&
      record.history[0].trigger === 'generate' &&
      baselineContextProblems(record, context).length === 0 &&
      baselineFileStem(key) === 'typical-500-dev-frameWork.json'
  );
  const stableSession = [2.05, 2.1, 2.15, 2.1, 2.05].map((ms) => ms * million);
  const stable = judgeRegression({ record, samplesNs: stableSession, context });
  check(
    'perf-judge: a session within tolerance is STABLE',
    stable.verdict === 'STABLE' && stable.deltaRatio !== null && stable.deltaRatio <= REGRESSION_TOLERANCE
  );
  const rolled = updateBaseline(record, { samplesNs: stableSession, atUtc: '2026-12-30T00:00:00Z' });
  check(
    'perf-judge: a stable session rolls the baseline forward with history',
    rolled.medianNs === median(stableSession) &&
      rolled.history.length === 2 &&
      rolled.history[1].trigger === 'update' &&
      record.medianNs === 2.1 * million
  );
  const regressed = judgeRegression({ record, samplesNs: [3.2, 3.3, 3.4, 3.3, 3.2].map((ms) => ms * million), context });
  check(
    'perf-judge: a session beyond tolerance is REGRESSED',
    regressed.verdict === 'REGRESSED' && regressed.deltaRatio > REGRESSION_TOLERANCE && regressed.reasons[0].includes('above the baseline')
  );
  const drifted = { ...context, identity: { ...identity, machine: 'guid-2' } };
  const invalid = judgeRegression({ record, samplesNs: stableSession, context: drifted });
  check(
    'perf-judge: a baseline from another machine is INVALID with reasons',
    invalid.verdict === 'INVALID' && invalid.reasons.some((reason) => reason.includes('machine'))
  );
  const bumpedEngine = { ...context, engine: { verdictVersion: 2, traceFormat: 1 } };
  check(
    'perf-judge: an engine version change invalidates the baseline',
    judgeRegression({ record, samplesNs: stableSession, context: bumpedEngine }).verdict === 'INVALID'
  );
  check(
    'perf-judge: a missing baseline is INVALID',
    judgeRegression({ record: null, samplesNs: stableSession, context }).verdict === 'INVALID'
  );
  check(
    'perf-judge: fewer than five samples cannot be compared',
    sessionUsable(stableSession.slice(0, 4)).ok === false && MIN_COMPARE_SAMPLES === 5
  );
  const wild = [2.0, 2.1, 2.2, 3.4, 2.1].map((ms) => ms * million);
  const unstable = judgeRegression({ record, samplesNs: wild, context });
  check(
    'perf-judge: a session outside the noise band is MEASURE-FAIL',
    unstable.verdict === 'MEASURE-FAIL' && relativeRange(wild) > NOISE_BAND && sessionUsable(wild).ok === false
  );
  check(
    'perf-judge: relative range is the spread over the median',
    Math.abs(relativeRange([100, 110, 100]) - 0.1) < 1e-9
  );
  const resetRecord = createBaseline({
    key,
    identity,
    engine,
    samplesNs: [1.8, 1.9, 1.9, 2.0, 1.9].map((ms) => ms * million),
    atUtc: '2026-12-31T00:00:00Z',
    trigger: 'reset',
    previous: { medianNs: record.medianNs, status: 'active' },
  });
  check(
    'perf-judge: a reset keeps the replaced medians in its history',
    resetRecord.history[0].trigger === 'reset' &&
      resetRecord.history[0].previous.medianNs === 2.1 * million &&
      resetRecord.medianNs === 1.9 * million
  );
}

// --- perf-judge: architecture layer and arch-scale step ----------------------
{
  const mega = 1048576;
  const ok = judgeArchIncrement({ smallBytes: 4 * mega, largeBytes: 10 * mega });
  const red = judgeArchIncrement({ smallBytes: 4 * mega, largeBytes: 30 * mega });
  check(
    'perf-judge: the increment difference judges scale independence',
    ok.verdict === 'SCALE-INDEPENDENT' &&
      ok.deltaBytes === 6 * mega &&
      red.verdict === 'RED-ARCH' &&
      red.reasons[0].includes('exceeds the warning value') &&
      ARCH_WARNING_DELTA_BYTES === 12 * mega
  );
  const negative = judgeArchIncrement({ smallBytes: 10 * mega, largeBytes: 8 * mega });
  check(
    'perf-judge: a negative difference is not a red',
    negative.verdict === 'SCALE-INDEPENDENT' && negative.deltaBytes === -2 * mega
  );
  let rejectedArch = false;
  try {
    judgeArchIncrement({ smallBytes: NaN, largeBytes: 1 });
  } catch {
    rejectedArch = true;
  }
  check('perf-judge: non-finite increments are rejected', rejectedArch && ARCH_TIERS.large.count > ARCH_TIERS.small.count);

  const arch = normalizeStep({ type: 'arch-scale' }, 0);
  let rejectedTiers = 0;
  for (const raw of [
    { type: 'arch-scale', fixtureSmall: 'other-500' },
    { type: 'arch-scale', fixtureLarge: 'arch-99999' },
    { type: 'arch-scale', idleMs: 0 },
    { type: 'arch-scale', settleMs: 10001 },
    { type: 'arch-scale', loadSmallMs: 100 },
    { type: 'arch-scale', loadLargeMs: 200000 },
    { type: 'arch-scale', id: 'Bad Id' },
  ]) {
    try {
      normalizeStep(raw, 0);
    } catch {
      rejectedTiers += 1;
    }
  }
  check(
    'winds-probe: arch-scale pins the recorded tiers and rejects overrides',
    arch.type === 'arch-scale' &&
      arch.id === 'arch-scale' &&
      arch.fixtureSmall === ARCH_TIERS.small.fixture &&
      arch.fixtureLarge === ARCH_TIERS.large.fixture &&
      arch.idleMs === 4000 &&
      arch.settleMs === 2500 &&
      arch.loadSmallMs === 30000 &&
      arch.loadLargeMs === 60000 &&
      rejectedTiers === 7
  );
  const actions = archActions({ smallPath: 'C:/fx/small/data', largePath: 'C:/fx/arch/data', idleMs: 4000, settleMs: 2500, loadSmallMs: 30000, loadLargeMs: 60000 });
  check(
    'winds-probe: the arch session navigates both tiers around wait-loaded',
    actions.length === 11 &&
      actions[0].action === 'wait' &&
      actions[1].action === 'key' &&
      actions[2].text === 'C:/fx/small/data' &&
      actions[4].action === 'wait-loaded' &&
      actions[5].ms === 2500 &&
      actions[7].text === 'C:/fx/arch/data' &&
      actions[9].action === 'wait-loaded' &&
      actions[10].ms === 2500
  );
  check(
    'winds-probe: memory samples and loaded markers parse',
    parseMemorySample('123456;654321')?.privateBytes === 123456 &&
      parseMemorySample('123456;654321')?.workingSetBytes === 654321 &&
      parseMemorySample('garbage') === null &&
      parseLoadedMarker('winds: page loaded entries=500 enumerationMs=42')?.total === 500 &&
      parseLoadedMarker('winds: page loaded entries=500 enumerationMs=42')?.enumerationMs === 42 &&
      parseLoadedMarker('winds: page loaded entries=500') === null &&
      loadedEnumerationMs('winds: page loaded entries=50000 enumerationMs=1234', 50000) === 1234 &&
      medianPrivateBytes([{ privateBytes: 1 }, null, { privateBytes: 3 }]) === 2 &&
      medianPrivateBytes([null]) === null
  );
}

// --- external-links engine (no network I/O) ---------------------------------
{
  const sample = [
    {
      path: 'docs/a.md',
      text: [
        '# 标题',
        '',
        '见 [指南](https://example.org/guide?q=secret#top) 与 <https://example.net/a>。',
        '重复 [指南](https://example.org/guide?q=secret#top)，图片 ![图](https://img.example.org/p.png)。',
        '',
        '```markdown',
        '[忽略](https://blocked.example.org/x)',
        '```',
        '',
        '行内 `https://inline.example.org` 与 <!-- [注释](https://comment.example.org) --> 不算。',
        '<!-- 跨行注释开始',
        '[忽略](https://multiline.example.org)',
        '跨行注释结束 -->',
        '末尾 [再访](https://example.org/other?token=hidden)。',
      ].join('\n'),
    },
  ];
  const links = extractLinks(sample);
  check(
    'external-links: collects markdown, image and autolinks with host and line',
    links.length === 5 &&
      links[0].line === 3 &&
      links[0].host === 'example.org' &&
      links[3].host === 'img.example.org' &&
      links[4].line === 14,
    JSON.stringify(links.map((l) => `${l.line}:${l.host}`))
  );
  const unique = dedupeLinks(links);
  check('external-links: dedupes by URL keeping first position', unique.length === 4 && unique[0].line === 3);
  const exclusions = [{ host: 'example.org', reason: '需要登录' }];
  check(
    'external-links: exclusion matches exact and subdomain with reason',
    matchExclusion('https://example.org/a?q=1', exclusions)?.reason === '需要登录' &&
      matchExclusion('https://sub.example.org/a', exclusions)?.reason === '需要登录' &&
      matchExclusion('https://notexample.org/a', exclusions) === null
  );
  check(
    'external-links: retryable statuses and timeout only',
    isRetryable(429, null) && isRetryable(408, null) && isRetryable(undefined, 'timeout') &&
      !isRetryable(404, null) && !isRetryable(500, null)
  );
  check(
    'external-links: retry backoff honours Retry-After with a cap',
    backoffMs(0, '2') === 2000 && backoffMs(1, '999') === MAX_BACKOFF_MS && backoffMs(2) === 2000
  );
  check(
    'external-links: 429 and timeouts are not confirmed breaks',
    classifyStatus({ status: 200, error: null }) === 'ok' &&
      classifyStatus({ status: 404, error: null }) === 'broken' &&
      classifyStatus({ status: 429, error: null }) === 'retry-exhausted' &&
      classifyStatus({ status: 'TIMEOUT', error: 'timeout' }) === 'retry-exhausted'
  );
  const report = formatReport([
    { file: 'docs/a.md', line: 3, host: 'example.org', status: 404, category: 'broken' },
    { file: 'docs/a.md', line: 4, host: 'example.net', status: 429, category: 'retry-exhausted' },
    { file: 'docs/a.md', line: 5, host: 'example.edu', status: 'EXCLUDED', category: 'excluded', reason: '需要登录' },
    { file: 'docs/a.md', line: 6, host: 'example.com', status: 200, category: 'ok' },
  ]);
  check(
    'external-links: report groups findings and never echoes URLs or query strings',
    report.counts.broken === 1 &&
      report.counts['retry-exhausted'] === 1 &&
      report.text.includes('BROKEN') &&
      report.text.includes('RETRY-EXHAUSTED') &&
      report.text.includes('docs/a.md:3  example.org  404') &&
      !report.text.includes('q=secret') &&
      !report.text.includes('https://')
  );
}

// --- scenario-registry engine -----------------------------------------------
{
  const names = Array.from({ length: 22 }, (_, i) => `s${i + 1}`);
  const baselineText = `# 基线\n\n## 22 个场景基线\n\n${names.join(' / ')}。\n`;
  const header = '| 场景 | 纯 Rust 测试名 | 探针步骤文件 | 承接票 | 状态 |';
  const tableRow = (name, test = `scenario_case_${name}_behaves`, step = '无', ticket = 'WND-1', status = '未实现') =>
    `| ${name} | \`${test}\` | ${step} | \`${ticket}\` | ${status} |`;
  const registryText = `# 登记表\n\n## 场景登记表\n\n${header}\n| --- | --- | --- | --- | --- |\n${names.map((n) => tableRow(n)).join('\n')}\n`;
  const rustSources = [{ file: 'crates/winds-view-logic/src/lib.rs', text: '#[test]\nfn ordinary_math_works() {}\n' }];
  const run = (overrides = {}) =>
    checkRegistry({ registryText, baselineText, rustSources, exists: () => true, ...overrides }).map((v) => v.message);
  const withRow = (index, line) =>
    registryText.replace(names.map((n) => tableRow(n))[index], line);

  check('scenario-registry: parses baseline and table', parseBaseline(baselineText).names.length === 22 && parseRegistry(registryText).rows.length === 22);
  check('scenario-registry: collects both test macros', collectRustTests('#[test]\nfn a() {}\n#[gpui_kit::test]\nfn b() {}\n').map((t) => t.name).join() === 'a,b');
  check('scenario-registry: clean registry passes', run().length === 0, run().join('; '));
  const missing = run({ registryText: withRow(0, tableRow('s1', 'scenario_case_s1_behaves', '无', 'WND-1', '已实现')) });
  check('scenario-registry: catches registered-but-missing test', missing.some((m) => m.includes('登记为已实现，但测试')), missing.join('; '));
  const stale = run({ rustSources: [...rustSources, { file: 'crates/winds-view-logic/src/lib.rs', text: '#[test]\nfn scenario_case_s1_behaves() {}\n' }] });
  check('scenario-registry: catches implemented test with stale status', stale.some((m) => m.includes('但状态仍为未实现')), stale.join('; '));
  const orphan = run({ rustSources: [...rustSources, { file: 'src-gpui/src/main.rs', text: '#[test]\nfn scenario_case_orphan_behaves() {}\n' }] });
  check('scenario-registry: catches present-but-unregistered test', orphan.some((m) => m.includes('存在但未登记')), orphan.join('; '));
  const duplicate = run({ registryText: withRow(1, tableRow('s2', 'scenario_case_s1_behaves')) });
  check('scenario-registry: catches duplicate test name', duplicate.some((m) => m.includes('测试名重复登记')), duplicate.join('; '));
  const av = run({ registryText: withRow(21, tableRow('audioPreview', 'scenario_case_audio_behaves')) });
  check('scenario-registry: rejects audio-video branch', av.some((m) => m.includes('音视频场景不得进入登记表')), av.join('; '));
  const badStep = run({ registryText: withRow(0, tableRow('s1', 'scenario_case_s1_behaves', 'steps/s1.json')), exists: () => false });
  check('scenario-registry: requires registered step file to exist', badStep.some((m) => m.includes('探针步骤文件不存在')), badStep.join('; '));
  const short = run({ registryText: registryText.replace(tableRow(names[21]), '') });
  check('scenario-registry: catches missing row', short.some((m) => m.includes('登记表行数应为 22')), short.join('; '));
}

// --- locale-check engine ----------------------------------------------------
{
  const coveredLocaleRules = new Set();
  const zh = 'locales/zh-CN/ui.json';
  const en = 'locales/en-US/ui.json';
  const collect = (catalogs, expectedLocales) => {
    const violations = checkCatalogs(catalogs, expectedLocales);
    for (const violation of violations) coveredLocaleRules.add(violation.rule);
    return violations;
  };
  const rulesOf = (catalogs, expectedLocales) => collect(catalogs, expectedLocales).map((item) => item.rule);
  const base = { [zh]: '{"status.count": "项目总数：{count}"}', [en]: '{"status.count": "Items: {count}"}' };

  check('locale-check: clean catalogs pass', collect(base).length === 0);
  check(
    'locale-check: parseTemplate reads named placeholders',
    [...parseTemplate('{{x}} {count} {name}').names].join() === 'count,name'
  );
  check(
    'locale-check: parseTemplate rejects malformed braces',
    parseTemplate('{Count}').errors.length > 0 && parseTemplate('未闭合 {count').errors.length > 0
  );
  check('locale-check: invalid-json', rulesOf({ [zh]: '{', [en]: '{}' }).includes('invalid-json'));
  check('locale-check: not-object', rulesOf({ [zh]: '[]', [en]: '{}' }).includes('not-object'));
  check('locale-check: duplicate-key', rulesOf({ [zh]: '{"a.b": "甲", "a.b": "乙"}', [en]: '{"a.b": "A"}' }).includes('duplicate-key'));
  check('locale-check: key-format', rulesOf({ [zh]: '{"Bad.key": "甲"}', [en]: '{}' }).includes('key-format'));
  check('locale-check: snake_case keys pass', collect({ [zh]: '{"nav.quick_access": "快速访问"}', [en]: '{"nav.quick_access": "Quick access"}' }).length === 0);
  check('locale-check: value-type', rulesOf({ [zh]: '{"a.b": 1}', [en]: '{}' }).includes('value-type'));
  check('locale-check: placeholder', rulesOf({ [zh]: '{"a.b": "{Count}"}', [en]: '{}' }).includes('placeholder'));
  check('locale-check: wording', rulesOf({ [zh]: '{"a.b": "请确认你的选择"}', [en]: '{}' }).includes('wording'));
  check('locale-check: file-parity', rulesOf({ [zh]: '{"a.b": "甲"}' }).includes('file-parity'));
  check('locale-check: missing-key', rulesOf({ [zh]: '{"a.b": "甲"}', [en]: '{}' }).includes('missing-key'));
  check('locale-check: extra-key', rulesOf({ [zh]: '{}', [en]: '{"a.b": "A"}' }).includes('extra-key'));
  check('locale-check: placeholder-parity', rulesOf({ [zh]: '{"a.b": "共 {count} 项"}', [en]: '{"a.b": "Items"}' }).includes('placeholder-parity'));

  const missingLocaleRules = LOCALE_RULES.map((rule) => rule.id).filter((id) => !coveredLocaleRules.has(id));
  check(
    'coverage: every locale rule has at least one assertion',
    missingLocaleRules.length === 0,
    `rules without coverage: ${missingLocaleRules.join(', ') || 'none'}`
  );
}

// --- worktree helper --------------------------------------------------------
{
  // Built with path.* on both sides so the same assertions hold on Windows and on CI's Linux.
  const main = path.resolve('/repos/winds');
  const root = worktreesRoot(main);
  const worktree = worktreePath(main, 'WND-90');
  check(
    'worktree: branch, test id and worktree path derive from the main worktree and the ticket',
    worktree === path.join(path.dirname(main), 'winds-worktrees', 'WND-90') &&
      worktreePath(path.resolve('/repos/winds') + path.sep, 'WND-90') === worktree &&
      branchName('WND-90', 'part1-helper') === 'WND-90-part1-helper' &&
      testId('WND-90') === 'winds-test-wnd-90'
  );
  const records = parseWorktreeList(
    ['worktree D:/repos/winds', 'HEAD 1a', 'branch refs/heads/main', '', 'worktree D:/repos/winds-worktrees/WND-90', 'HEAD 2b', 'detached', ''].join('\r\n')
  );
  check(
    'worktree: porcelain records parsed with the main worktree first and flag keys empty',
    records.length === 2 && records[0].worktree === 'D:/repos/winds' && records[0].HEAD === '1a' && records[1].branch === undefined && records[1].detached === ''
  );
  const local = path.resolve('/local');
  const gate = path.join(local, 'Winds', 'parallel-gate');
  const target = resolveTarget({ ticket: 'WND-90', env: {}, localAppData: local, config: {} });
  check(
    'worktree: the target root comes from the environment, then the config, then the gate directory',
    target.dir === path.join(gate, 'targets', 'WND-90') &&
      target.root === path.join(gate, 'targets') &&
      target.source === 'default' &&
      resolveTarget({ ticket: 'WND-90', env: {}, localAppData: local, config: { targetRoot: '  ' } }).source === 'default' &&
      resolveTarget({ ticket: 'WND-90', env: {}, localAppData: local, config: { targetRoot: '/cfg' } }).dir ===
        path.join(path.resolve('/cfg'), 'WND-90') &&
      resolveTarget({ ticket: 'WND-90', env: { [TARGET_ROOT_ENV]: '/env' }, localAppData: local, config: { targetRoot: '/cfg' } }).dir ===
        path.join(path.resolve('/env'), 'WND-90')
  );
  check(
    'worktree: the prefix check needs a path boundary and never accepts the root itself',
    isUnder(root, worktree) && !isUnder(root, root) && !isUnder(root, path.join(path.dirname(root), 'winds-worktrees-other', 'WND-90'))
  );
  const sorted = classifyIgnored(
    ['.box-agent/', '.scratch/', '.workbuddy/', '.zcode/', '.env', 'target/', 'node_modules/', '.zcode/plans/a.md', '.env.local'],
    ['.env.local']
  );
  check(
    'worktree: ignored paths sorted into excluded categories, review and collapsed directories',
    sorted.excluded.map((item) => item.category).join() === '会话状态,临时区,会话状态,缓存,缓存,会话状态' &&
      sorted.excluded[5].entry === '.zcode/plans/a.md' &&
      sorted.review.join() === '.env' &&
      sorted.expand.join() === '.zcode/' &&
      classifyIgnored(sorted.expand.flatMap((dir) => [`${dir}plans/a.md`, `${dir}other.cache`])).expand.length === 0
  );
  check(
    'worktree: seeding copies only whitelisted files that exist; the whitelist starts empty',
    planSeeding((file) => file === '.env', ['.env', '.env.local']).join() === '.env' && planSeeding(() => true).length === 0
  );
  const blockers = (overrides) =>
    removalBlockers({ worktreesRoot: root, worktree, dirty: false, prs: [{ state: 'MERGED' }], targetRoot: target.root, target: target.dir, ...overrides });
  check(
    'worktree: a clean worktree whose branch has a merged PR may be removed',
    blockers({ prs: [{ state: 'CLOSED' }, { state: 'MERGED' }] }).length === 0
  );
  check(
    'worktree: an open or missing PR, local changes and paths outside their roots each block removal',
    blockers({ prs: [{ state: 'OPEN' }] }).length === 1 &&
      blockers({ prs: [] }).length === 1 &&
      blockers({ prs: null }).length === 1 &&
      blockers({ dirty: true }).length === 1 &&
      blockers({ worktree: path.resolve('/elsewhere/WND-90') }).length === 1 &&
      blockers({ worktree: root }).length === 1 &&
      blockers({ target: target.root }).length === 1
  );
  const usage = (argv) => {
    try {
      parseArgs(argv);
      return false;
    } catch {
      return true;
    }
  };
  check(
    'worktree: arguments parsed, anything else is a usage error',
    JSON.stringify(parseArgs(['add', 'wnd-90', 'part1-helper'])) === JSON.stringify({ command: 'add', ticket: 'WND-90', name: 'part1-helper' }) &&
      JSON.stringify(parseArgs(['remove', 'WND-90'])) === JSON.stringify({ command: 'remove', ticket: 'WND-90' }) &&
      [['add', 'WND-90'], ['add', 'WND-90', 'Part1'], ['add', 'WND-90', '-x'], ['add', 'WND-90', 'a', 'b'], ['remove', 'wnd'], ['remove', 'WND-90', 'x'], ['list', 'WND-90'], []].every(usage)
  );
}

// --- pr-merge-gate pure engine ----------------------------------------------
const HEAD = 'a'.repeat(40);
const OLD_HEAD = 'b'.repeat(40);
const META = '<!-- winds-meta: {"ticket":"WND-90","dependsOn":[28]} -->';
const REVIEW = `<!-- winds-review: {"verdict":"pass","head":"${HEAD}"} -->`;
const gateInput = (overrides = {}) => ({
  repo: 'example/winds',
  mainSha: HEAD,
  behindBy: 0,
  dependencies: [{ number: 28, state: 'MERGED' }],
  preMergeHeadSha: HEAD,
  reviews: [{ commitId: HEAD, body: `通过。\n${REVIEW}` }],
  checks: REQUIRED_CHECKS.map((name) => ({ name, status: 'COMPLETED', conclusion: 'SUCCESS' })),
  pr: {
    number: 30,
    state: 'OPEN',
    isDraft: false,
    baseRefName: 'main',
    headRefName: 'WND-90-gate-engine',
    headRefOid: HEAD,
    headRepository: 'example/winds',
    title: 'feat(scripts): 守门纯引擎（WND-90）',
    body: `说明。\n${META}`,
    mergeable: 'MERGEABLE',
    mergeStateStatus: 'CLEAN',
    files: ['scripts/lib/pr-merge-gate.mjs'],
  },
  ...overrides,
});
const withPr = (patch) => {
  const base = gateInput();
  return gateInput({ pr: { ...base.pr, ...patch } });
};
const gatesOf = (input) => evaluateGate(input).blockers.map((line) => Number(line.match(/^闸门 (\d)/)[1]));
const onlyGate = (input, gate) => {
  const found = gatesOf(input);
  return found.length > 0 && found.every((item) => item === gate);
};

check('gate: valid input clears all seven gates', evaluateGate(gateInput()).ok === true);
check(
  'gate 1: non-open, draft, wrong base and foreign head repository are rejected',
  onlyGate(withPr({ state: 'CLOSED' }), 1) &&
    onlyGate(withPr({ isDraft: true }), 1) &&
    onlyGate(withPr({ baseRefName: 'develop' }), 1) &&
    onlyGate(withPr({ headRepository: 'fork/winds' }), 1)
);
check(
  'gate 2: missing, duplicate, malformed and inconsistent winds-meta are rejected',
  onlyGate(withPr({ body: '无标记' }), 2) &&
    onlyGate(withPr({ body: `${META}\n${META}` }), 2) &&
    onlyGate(withPr({ body: '<!-- winds-meta: {bad} -->' }), 2) &&
    onlyGate(withPr({ body: '<!-- winds-meta: {"ticket":"WND-90"} -->' }), 2) &&
    onlyGate(withPr({ body: '<!-- winds-meta: {"ticket":"WND-91","dependsOn":[]} -->' }), 2) &&
    onlyGate(withPr({ title: 'feat(scripts): 无票号' }), 2) &&
    onlyGate(gateInput({ dependencies: [{ number: 28, state: 'OPEN' }] }), 2) &&
    onlyGate(gateInput({ dependencies: [] }), 2)
);
check(
  'gate 3: review must be bound to the current head and carry a passing marker',
  onlyGate(gateInput({ reviews: [{ commitId: OLD_HEAD, body: `通过。\n${REVIEW}` }] }), 3) &&
    onlyGate(gateInput({ reviews: [{ commitId: HEAD, body: '通过。' }] }), 3) &&
    onlyGate(gateInput({ reviews: [{ commitId: HEAD, body: `<!-- winds-review: {"verdict":"reject","head":"${HEAD}"} -->` }] }), 3) &&
    onlyGate(gateInput({ reviews: [{ commitId: OLD_HEAD, body: `通过。\n${REVIEW}` }, { commitId: HEAD, body: `退回。\n<!-- winds-review: {"verdict":"reject","head":"${HEAD}"} -->` }] }), 3) &&
    evaluateGate(gateInput({ reviews: [] })).ok === false
);
check(
  'gate 4: behind_by must be exactly zero from an explicit algorithm',
  onlyGate(gateInput({ behindBy: 1 }), 4) && onlyGate(gateInput({ behindBy: undefined }), 4)
);
const withCheck = (name, patch) => {
  const base = gateInput();
  return gateInput({ checks: base.checks.map((item) => (item.name === name ? { ...item, ...patch } : item)) });
};
check(
  'gate 5: incomplete, neutral, cancelled or missing checks are rejected',
  onlyGate(withCheck('windows-check', { status: 'IN_PROGRESS', conclusion: null }), 5) &&
    onlyGate(withCheck('commit-lint', { status: 'COMPLETED', conclusion: 'NEUTRAL' }), 5) &&
    onlyGate(withCheck('docs-lint', { status: 'COMPLETED', conclusion: 'CANCELLED' }), 5) &&
    onlyGate(gateInput({ checks: REQUIRED_CHECKS.slice(0, 3).map((name) => ({ name, status: 'COMPLETED', conclusion: 'SUCCESS' })) }), 5)
);
check(
  'gate 5: skipped checks are rejected even for docs-only PRs or extra declaredSkips',
  onlyGate(
    gateInput({
      declaredSkips: ['windows-check', 'macos-target-clippy'],
      checks: gateInput().checks.map((c) =>
        ['windows-check', 'macos-target-clippy'].includes(c.name) ? { ...c, conclusion: 'SKIPPED' } : c
      ),
      pr: { ...gateInput().pr, files: ['docs/a.md', 'README.md'] },
    }),
    5
  ) &&
    evaluateGate(gateInput({ checks: gateInput().checks.map((c) => (c.name === 'commit-lint' ? { ...c, conclusion: 'SKIPPED' } : c)) }))
      .blockers.some((line) => line.includes('commit-lint 被跳过'))
);
check(
  'gate 6: MERGEABLE and a known non-blocking merge state are required',
  onlyGate(withPr({ mergeable: 'CONFLICTING' }), 6) &&
    onlyGate(withPr({ mergeStateStatus: 'UNKNOWN' }), 6) &&
    onlyGate(withPr({ mergeStateStatus: 'DIRTY' }), 6)
);
check(
  'gate 7: the head SHA is re-checked before merging',
  onlyGate(gateInput({ preMergeHeadSha: OLD_HEAD }), 7) &&
    onlyGate(gateInput({ preMergeHeadSha: undefined }), 7)
);
check(
  'gate: markers parse strictly, ticketIn extracts identifiers',
  parseWindsMeta(META).ticket === 'WND-90' &&
    parseWindsMeta(META).dependsOn.join() === '28' &&
    parseWindsReview(REVIEW).verdict === 'pass' &&
    ticketIn('WND-90-gate-engine（WND-90）').join() === 'WND-90' &&
    (() => { try { parseWindsMeta('<!-- winds-meta: {"ticket":"wnd-90","dependsOn":[]} -->'); return false; } catch { return true; } })()
);
const cmd = mergeCommand(30, HEAD);
check(
  'gate: merge command pins squash and head commit, no bypass flags',
  cmd.join(' ') === `gh pr merge 30 --squash --match-head-commit ${HEAD}` &&
    FORBIDDEN_MERGE_FLAGS.every((flag) => !cmd.includes(flag)) &&
    mergeSucceeded('MERGED') && !mergeSucceeded('OPEN')
);
check(
  'gate: lock honors live pid over age, reclaims dead pid, parses owner strictly',
  lockDecision({ exists: false }).allowed === true &&
    lockDecision({ exists: true, ageMs: 999999, staleMs: 1000, pidAlive: true }).allowed === false &&
    lockDecision({ exists: true, ageMs: 100, staleMs: 1000, pidAlive: false }).stale === true &&
    lockDecision({ exists: true, ageMs: 999999, staleMs: 1000, pidAlive: undefined }).stale === true &&
    lockDecision({ exists: true, ageMs: 100, staleMs: 1000, pidAlive: undefined }).allowed === false &&
    lockDecision({ exists: true, ageMs: 2000, staleMs: 1000, pidAlive: undefined }).stale === true &&
    parseLockOwner('{"pid":1234,"startedAt":"x"}').pid === 1234 &&
    parseLockOwner('{bad') === null &&
    parseLockOwner('{"pid":-1}') === null
);
check(
  'gate: per-ticket local authorization requires matching ticket and unexpired window',
  (() => {
    const now = Date.parse('2026-12-28T12:00:00Z');
    const valid = { ticket: 'WND-90', expiresAt: '2026-12-28T13:00:00Z' };
    return authorizationDecision({ auth: valid, ticket: 'WND-90', nowMs: now }).ok === true &&
      authorizationDecision({ auth: null, ticket: 'WND-90', nowMs: now }).ok === false &&
      authorizationDecision({ auth: valid, ticket: 'WND-91', nowMs: now }).ok === false &&
      authorizationDecision({ auth: { ...valid, expiresAt: '2026-12-28T12:00:00Z' }, ticket: 'WND-90', nowMs: now }).ok === false &&
      authorizationDecision({ auth: { ticket: 'WND-90', expiresAt: 'bad' }, ticket: 'WND-90', nowMs: now }).ok === false;
  })()
);

// --- manifest-longpath helpers (WND-120) -------------------------------------
const GPUI_MANIFEST = `<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<assembly xmlns="urn:schemas-microsoft-com:asm.v1" manifestVersion="1.0">
  <application xmlns="urn:schemas-microsoft-com:asm.v3">
    <windowsSettings xmlns="http://schemas.microsoft.com/SMI/2016/WindowsSettings">
      <dpiAware>true/pm</dpiAware>
      <dpiAwareness>PerMonitorV2</dpiAwareness>
      <heapType>SegmentHeap</heapType>
    </windowsSettings>
  </application>
</assembly>`;
check(
  'manifest: inspect flags the gpui settings and no longPathAware yet',
  (() => {
    const flags = inspect_manifest(GPUI_MANIFEST);
    return flags.hasPerMonitorV2 && flags.hasSegmentHeap && flags.hasWindowsSettings && !flags.hasLongPathAware;
  })()
);
check(
  'manifest: insert adds the element once inside windowsSettings',
  (() => {
    const merged = insert_long_path_aware(GPUI_MANIFEST);
    if (!merged.changed) return false;
    const count = (merged.xml.match(/<longPathAware/g) || []).length;
    const flags = inspect_manifest(merged.xml);
    return (
      count === 1 &&
      flags.hasLongPathAware &&
      flags.hasPerMonitorV2 &&
      flags.hasSegmentHeap &&
      merged.xml.indexOf('longPathAware') > merged.xml.indexOf('<windowsSettings')
    );
  })()
);
check(
  'manifest: insert is idempotent on an already-patched manifest',
  (() => {
    const first = insert_long_path_aware(GPUI_MANIFEST).xml;
    const second = insert_long_path_aware(first);
    return !second.changed && second.xml === first;
  })()
);
check(
  'manifest: insert without a windowsSettings block fails closed',
  insert_long_path_aware('<assembly></assembly>').xml === null
);
check(
  'manifest: a false longPathAware value does not satisfy inspection',
  inspect_manifest('<windowsSettings><longPathAware>false</longPathAware></windowsSettings>')
    .hasLongPathAware === false
);

// --- rule coverage (reverse completeness) -----------------------------------
const missingCoverage = RULES.map((rule) => rule.id).filter((id) => !coveredRules.has(id));
check(
  'coverage: every lint rule has at least one assertion',
  missingCoverage.length === 0,
  `rules without coverage: ${missingCoverage.join(', ') || 'none'}`
);
const uncoveredSecretRules = SECRET_RULES.map((rule) => rule.id).filter((id) => !coveredSecretRules.has(id));
check(
  'coverage: every secret rule has a positive assertion',
  uncoveredSecretRules.length === 0,
  `rules without coverage: ${uncoveredSecretRules.join(', ') || 'none'}`
);

if (failures.length > 0) {
  console.error(`selftest: ${failures.length} of ${passed + failures.length} checks failed:`);
  for (const failure of failures) console.error(`  - ${failure}`);
  process.exit(1);
}
console.log(`selftest: ${passed} checks passed.`);
