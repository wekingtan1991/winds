// Pure Conventional Commits engine for commit messages and PR titles.
// No I/O here: scripts/commit-lint.mjs parses args and reads git or files.
// The allowed types mirror docs/coding-standards.md「Commit 规范」; keep the
// two in sync when the type list changes.

export const TYPES = Object.freeze(['feat', 'fix', 'docs', 'refactor', 'test', 'chore', 'perf']);

const NOREPLY_DOMAIN = '@users.noreply.github.com';

// type(scope)!: subject — the scope and the breaking marker are both optional.
const SUBJECT_RE = /^([A-Za-z][A-Za-z0-9-]*)(\(([^()]*)\))?(!)?: (.*)$/;

function normalize(text) {
  return text.replace(/\r\n/g, '\n');
}

function firstLine(text) {
  const index = text.indexOf('\n');
  return index === -1 ? text : text.slice(0, index);
}

/** @returns {boolean} whether the message looks like a git merge commit */
export function isMergeMessage(text) {
  return /^(Merge (pull request|branch|remote-tracking branch|tag) )/.test(
    firstLine(normalize(text))
  );
}

/**
 * Validate a single subject line (a commit first line or a PR title).
 * A subject has no body, so the BREAKING CHANGE footer cannot be checked here.
 * @param {string} line
 * @returns {Array<{rule: string, message: string}>}
 */
export function validateSubject(line) {
  const violations = [];
  const match = SUBJECT_RE.exec(normalize(line));
  if (!match) {
    violations.push({
      rule: 'format',
      message: '首行不符合 Conventional Commits：type(scope): 描述',
    });
    return violations;
  }
  const [, type, , , , subject] = match;
  if (!TYPES.includes(type)) {
    violations.push({ rule: 'format', message: `未知 type：${type}；允许 ${TYPES.join('、')}` });
  }
  if (subject.trim() === '') {
    violations.push({ rule: 'format', message: '冒号后的描述为空' });
  }
  return violations;
}

/**
 * Validate one full commit message: subject rules plus the pairing rule that
 * a `!` marker requires a `BREAKING CHANGE:` footer and vice versa.
 * @param {string} text
 * @returns {Array<{rule: string, message: string}>}
 */
export function validateCommitMessage(text) {
  const normalized = normalize(text);
  const violations = validateSubject(firstLine(normalized));
  const match = SUBJECT_RE.exec(firstLine(normalized));
  const hasBang = match ? match[4] === '!' : false;
  const hasFooter = normalized.split('\n').some((line) => line.startsWith('BREAKING CHANGE:'));
  if (hasBang && !hasFooter) {
    violations.push({ rule: 'breaking', message: '首行有 ! 但缺少 BREAKING CHANGE: 页脚' });
  }
  if (!hasBang && hasFooter) {
    violations.push({ rule: 'breaking', message: '存在 BREAKING CHANGE: 页脚但首行未加 !' });
  }
  return violations;
}

/** True only for GitHub noreply addresses (`<anything>@users.noreply.github.com`). */
export function isNoreplyEmail(email) {
  const value = String(email ?? '').trim().toLowerCase();
  return value.length > NOREPLY_DOMAIN.length && value.endsWith(NOREPLY_DOMAIN);
}

/** Distinct non-empty addresses that are not GitHub noreply ones. */
export function nonNoreplyEmails(emails) {
  return [
    ...new Set(
      emails
        .map((email) => String(email ?? '').trim())
        .filter((email) => email.length > 0 && !isNoreplyEmail(email))
    ),
  ];
}

/** Extract the address from a git identity string such as `Name <a@b.c> 123 +0800`. */
export function extractEmail(identity) {
  const match = /<([^<>]+)>/.exec(String(identity ?? ''));
  return match ? match[1].trim() : '';
}

/**
 * Warning text for non-noreply author addresses, or null when all are fine.
 * Never includes the addresses themselves so the warning can appear in logs.
 * @param {string[]} emails author addresses of the checked commits
 * @returns {string|null}
 */
export function authorEmailWarning(emails) {
  const offenders = nonNoreplyEmails(emails);
  if (offenders.length === 0) return null;
  return `${offenders.length} 个作者邮箱不是 GitHub noreply 地址（仅警告不拦截，建议配置 <id>+<用户名>@users.noreply.github.com）。`;
}
