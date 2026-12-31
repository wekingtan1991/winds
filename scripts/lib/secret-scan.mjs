// Pure secret and privacy scanning engine. No I/O here: scripts/secret-scan.mjs
// reads files and local identity values, then calls scanText(). Credential rules
// cover the token families this project is likely to handle plus catch-alls for
// unknown shapes; privacy rules mirror the last bullet of
// docs/development/security.md「日志与隐私」.

/** Inline marker that exempts its line from every rule; it stays visible in diffs. */
export const ALLOW_MARKER = 'secret-scan:allow';

/** PNG chunks that carry free-form metadata (text, timestamps, camera data). */
export const PNG_METADATA_CHUNKS = Object.freeze(['tEXt', 'iTXt', 'zTXt', 'eXIf']);
const PNG_SIGNATURE = Buffer.from([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a]);

// High-entropy runs must be at least this long and average at least this many
// bits per character. Hex hashes top out at 4 bits, so they never qualify.
const ENTROPY_MIN_LENGTH = 32;
const ENTROPY_MIN_BITS = 4.5;

// Identity values that name a role or a tool rather than a person; matching
// them would flag ordinary documentation.
const GENERIC_IDENTITIES = new Set([
  'user', 'users', 'admin', 'administrator', 'root', 'git', 'runner', 'runneradmin',
  'github', 'github-actions', 'winds', 'node', 'main', 'master', 'test', 'default', 'home',
]);

// Addresses that carry no identifying information.
const HARMLESS_IPV4 = new Set(['127.0.0.1', '0.0.0.0', '255.255.255.255']);

function entropy(text) {
  const counts = new Map();
  for (const ch of text) counts.set(ch, (counts.get(ch) ?? 0) + 1);
  let bits = 0;
  for (const count of counts.values()) {
    const p = count / text.length;
    bits -= p * Math.log2(p);
  }
  return bits;
}

const escapeRegExp = (text) => text.replace(/[.*+?^${}()|[\]\\]/g, '\\$&');

// Word lists shared by rules whose alternatives would not fit on one line.
const SECRET_WORDS = 'password|passwd|secret|api[_-]?key|access[_-]?key|auth[_-]?token|client[_-]?secret|private[_-]?key';
const QUERY_WORDS = 'access_token|apikey|api_key|secret|sig|signature|password|token';

export const RULES = Object.freeze([
  // Credential families. Order matters: a specific rule claims a span before the
  // catch-alls see it.
  { id: 'private-key', hint: '私钥块', re: /-----BEGIN [A-Z ]*PRIVATE KEY-----/g },
  { id: 'github-token', hint: 'GitHub 令牌', re: /\b(?:ghp|gho|ghu|ghs|ghr)_[A-Za-z0-9]{20,}\b|\bgithub_pat_[A-Za-z0-9_]{22,}\b/g },
  { id: 'openai-style-key', hint: 'OpenAI 风格密钥', re: /\bsk-(?:ant-|or-v1-|proj-)?[A-Za-z0-9_-]{20,}\b/g },
  { id: 'aws-access-key', hint: 'AWS 访问密钥', re: /\b(?:AKIA|ASIA)[0-9A-F]{16}\b/g },
  { id: 'linear-key', hint: 'Linear API 密钥', re: /\blin_api_[A-Za-z0-9_]{16,}\b/g },
  { id: 'zhipu-key', hint: '智谱 API 密钥', re: /(?<![0-9A-Fa-f])[0-9a-f]{32}\.[A-Za-z0-9]{16}(?![A-Za-z0-9])/g },
  { id: 'jwt', hint: 'JWT', re: /(?<![\w-])eyJ[A-Za-z0-9_-]{8,}\.[A-Za-z0-9_-]{8,}\.[A-Za-z0-9_-]{8,}(?![\w.-])/g },
  { id: 'url-credentials', hint: 'URL 内嵌账号密码', re: /[a-z][a-z0-9+.-]*:\/\/[^\s/:@"'`]+:[^\s/:@"'`]+@[A-Za-z0-9]/g },
  { id: 'secret-in-query', hint: 'URL 查询串里的令牌', re: new RegExp(`[?&](?:${QUERY_WORDS})=[A-Za-z0-9._~+/=-]{8,}`, 'g') },
  { id: 'secret-assignment', hint: '凭据字面量赋值', re: new RegExp(`\\b(?:${SECRET_WORDS})\\b["']?\\s*[:=]\\s*["'][^"'\\s]{8,}["']`, 'gi') },
  // Privacy red line. identity-literal has no static pattern: scanText() builds
  // it from the identity values passed by the caller.
  { id: 'identity-literal', hint: '本机身份值', re: null },
  { id: 'profile-path', hint: '用户目录绝对路径', re: /(?<![A-Za-z0-9_%$])[A-Za-z]:[\\/](?:Users|Documents and Settings)[\\/][^\s"'<>|*?)]+/g },
  { id: 'unc-path', hint: 'UNC 路径', re: /\\\\[A-Za-z0-9][A-Za-z0-9_.-]*\\[A-Za-z0-9_$][^\s"'`<>|*?]*/g },
  { id: 'mac-address', hint: 'MAC 地址', re: /(?<![0-9A-Fa-f])(?:[0-9A-Fa-f]{2}[:-]){5}[0-9A-Fa-f]{2}(?![0-9A-Fa-f])/g },
  { id: 'ipv4-address', hint: 'IPv4 地址', exempt: HARMLESS_IPV4,
    re: /(?<![\d.])(?:(?:25[0-5]|2[0-4]\d|1\d\d|[1-9]?\d)\.){3}(?:25[0-5]|2[0-4]\d|1\d\d|[1-9]?\d)(?![\d.])/g },
  { id: 'ipv6-address', hint: 'IPv6 地址', re: /(?<![0-9A-Fa-f:])(?:[0-9A-Fa-f]{1,4}:){7}[0-9A-Fa-f]{1,4}(?![0-9A-Fa-f:])/g },
  // Digits inside a longer alphanumeric run (for example a Cargo.lock checksum)
  // are not a phone number: boundaries exclude letters as well as digits.
  { id: 'phone-cn', hint: '手机号', re: /(?<![0-9A-Za-z.])1[3-9]\d{9}(?![0-9A-Za-z.])/g },
  { id: 'id-card-cn', hint: '身份证号', re: /(?<!\d)[1-9]\d{5}(?:18|19|20)\d{2}(?:0[1-9]|1[0-2])(?:0[1-9]|[12]\d|3[01])\d{3}[\dXx](?![\dXx])/g },
  { id: 'windows-sid', hint: 'Windows 域 SID', re: /(?<![A-Za-z0-9-])S-1-5-21-\d+(?:-\d+)+/g },
  { id: 'machine-name', hint: '计算机名', re: /(?<![A-Za-z0-9])(?:DESKTOP|LAPTOP)-[A-Z0-9]{6,}(?![A-Za-z0-9])/g },
  { id: 'product-key', hint: '产品密钥', test: (value) => /\d/.test(value),
    re: /(?<![A-Z0-9])[A-Z0-9]{5}(?:-[A-Z0-9]{5}){4}(?![A-Z0-9])/g },
  { id: 'high-entropy', hint: '高熵随机串', test: (value) => entropy(value) >= ENTROPY_MIN_BITS,
    re: new RegExp(`[A-Za-z0-9+/=_-]{${ENTROPY_MIN_LENGTH},}`, 'g') },
]);

const RULE_BY_ID = new Map(RULES.map((rule) => [rule.id, rule]));

/** Mask a hit for reporting: its length only. Even a prefix can narrow a value down. */
export function mask(sample) {
  return `${sample.length} 字符`;
}

/**
 * Split a local identity configuration into literals. Newlines, commas and
 * semicolons all separate values so the same parser serves an environment
 * variable and a one-value-per-line file.
 * @param {string} text
 * @returns {string[]}
 */
export function parseExtraIdentities(text) {
  return String(text ?? '')
    .split(/[\r\n,;]+/)
    .map((value) => value.trim())
    .filter(Boolean);
}

/**
 * Reduce what the machine knows about its user to the literals worth searching
 * for. Values that are too short or generic are dropped so ordinary
 * documentation does not trip the scanner.
 * @param {{names?: string[], emails?: string[], username?: string, homeDir?: string,
 *          hostname?: string, extra?: string|string[]}} source extra literals
 *          (for example a historical private address) from local config
 * @returns {string[]} distinct identity literals, longest first
 */
export function identityValues({ names = [], emails = [], username = '', homeDir = '', hostname = '', extra = [] } = {}) {
  const values = new Set();
  const keep = (raw) => {
    const value = String(raw ?? '').trim();
    if (!value || GENERIC_IDENTITIES.has(value.toLowerCase())) return;
    const numericOnly = /^[\d.]+$/.test(value);
    if (value.length < 4 || (numericOnly && value.length < 5)) return;
    values.add(value);
  };
  const keepEmail = (raw) => {
    const email = String(raw ?? '').trim();
    keep(email);
    if (!email.includes('@')) return;
    for (const part of email.split('@')[0].split(/[.+_-]/)) keep(part);
  };

  for (const name of names) keep(name);
  for (const email of emails) keepEmail(email);
  keep(username);
  keep(homeDir.split(/[\\/]/).pop());
  keep(hostname);
  const extras = Array.isArray(extra) ? extra : parseExtraIdentities(extra);
  for (const value of extras) keep(value);

  return [...values].sort((a, b) => b.length - a.length);
}

function identityPattern(identities) {
  if (identities.length === 0) return null;
  // Longest first so a value that extends another wins; boundaries keep short
  // numeric values from matching inside longer numbers.
  const source = identities.map(escapeRegExp).join('|');
  return new RegExp(`(?<![A-Za-z0-9])(?:${source})(?![A-Za-z0-9])`, 'gi');
}

/**
 * Scan one text for credentials and identity values.
 * @param {string} text file content
 * @param {{identities?: string[]}} options identity literals from identityValues()
 * @returns {Array<{rule: string, line: number, column: number, length: number, sample: string}>}
 *   one hit per non-overlapping match, 1-based positions, masked sample
 */
export function scanText(text, { identities = [] } = {}) {
  const hits = [];
  const identity = identityPattern(identities);
  const rules = RULES.map((rule) =>
    rule.id === 'identity-literal' && identity ? { ...rule, re: identity } : rule
  );

  text.split(/\r?\n/).forEach((line, index) => {
    if (line.includes(ALLOW_MARKER)) return;
    const spans = [];
    for (const rule of rules) {
      if (!rule.re) continue;
      for (const match of line.matchAll(rule.re)) {
        const value = match[0];
        if (rule.exempt?.has(value)) continue;
        if (rule.test && !rule.test(value)) continue;
        const start = match.index;
        const end = start + value.length;
        // An earlier rule already reported this span (for example a token that
        // is also a high-entropy run).
        if (spans.some(([s, e]) => start >= s && end <= e)) continue;
        spans.push([start, end]);
        hits.push({ rule: rule.id, line: index + 1, column: start + 1, length: value.length, sample: mask(value) });
      }
    }
  });

  return hits.sort((a, b) => a.line - b.line || a.column - b.column || a.rule.localeCompare(b.rule));
}

/**
 * Scan file names and path strings themselves, not just file contents. A
 * checked-in file name can carry a token or a profile path just as a line can.
 * @param {string[]} paths repo-relative or display path strings
 * @param {{identities?: string[]}} options identity literals from identityValues()
 * @returns {Array<{path: string, rule: string, line: number, column: number, length: number, sample: string}>}
 */
export function scanPaths(paths, { identities = [] } = {}) {
  return paths.flatMap((pathText) =>
    scanText(pathText, { identities }).map((hit) => ({ path: pathText, ...hit }))
  );
}

/**
 * Replace every matched span of a path with its length so a reported path does
 * not echo the offending value.
 * @param {string} pathText
 * @param {Array<{column: number, length: number}>} hits hits for this path
 * @returns {string}
 */
export function maskPath(pathText, hits) {
  let masked = pathText;
  for (const hit of [...hits].sort((a, b) => b.column - a.column)) {
    const start = hit.column - 1;
    const end = start + hit.length;
    if (start < 0 || hit.length <= 0 || end > masked.length) continue;
    masked = `${masked.slice(0, start)}<${hit.length} 字符>${masked.slice(end)}`;
  }
  return masked;
}

const COMMIT_FIELDS = Object.freeze([
  ['authorName', 'author-name'],
  ['authorEmail', 'author-email'],
  ['committerName', 'committer-name'],
  ['committerEmail', 'committer-email'],
  ['message', 'message'],
]);

/**
 * Scan commit metadata: message, author/committer names and addresses.
 * @param {{sha: string, authorName?: string, authorEmail?: string,
 *          committerName?: string, committerEmail?: string, message?: string}} commit
 * @param {{identities?: string[]}} options identity literals from identityValues()
 * @returns {Array<{sha: string, field: string, rule: string, line: number, column: number, length: number, sample: string}>}
 */
export function scanCommitMetadata(commit, { identities = [] } = {}) {
  const hits = [];
  for (const [key, field] of COMMIT_FIELDS) {
    const value = commit[key];
    if (!value) continue;
    for (const hit of scanText(String(value), { identities })) {
      hits.push({ sha: commit.sha, field, ...hit });
    }
  }
  return hits;
}

/**
 * Parse `git log -z --format=%H%x1f%an%x1f%ae%x1f%cn%x1f%ce%x1f%B` output.
 * @param {string} output
 * @returns {Array<{sha: string, authorName: string, authorEmail: string,
 *                  committerName: string, committerEmail: string, message: string}>}
 */
export function parseCommitLog(output) {
  return String(output)
    .split('\0')
    .filter(Boolean)
    .map((record) => {
      const [sha, authorName, authorEmail, committerName, committerEmail, ...message] = record.split('\x1f');
      return { sha, authorName, authorEmail, committerName, committerEmail, message: message.join('\x1f') };
    });
}

/**
 * Return the metadata chunks found in a PNG buffer. Only valid PNG signatures
 * are walked; a truncated file reports chunks completed before the break.
 * @param {Buffer} buffer
 * @returns {string[]} distinct chunk type names in file order
 */
export function pngMetadataChunks(buffer) {
  if (!Buffer.isBuffer(buffer) || buffer.length < 8 || !buffer.subarray(0, 8).equals(PNG_SIGNATURE)) return [];
  const found = [];
  let offset = 8;
  while (offset + 12 <= buffer.length) {
    const length = buffer.readUInt32BE(offset);
    const type = buffer.toString('latin1', offset + 4, offset + 8);
    if (PNG_METADATA_CHUNKS.includes(type) && !found.includes(type)) found.push(type);
    if (type === 'IEND') break;
    const next = offset + 12 + length;
    if (next <= offset || next > buffer.length) break;
    offset = next;
  }
  return found;
}

const DIFF_HEADER = /^diff --git /;
const OLD_FILE = /^--- /;
const NEW_FILE = /^\+\+\+ /;
const HUNK_START = /^@@ -\d+(?:,\d+)? \+(\d+)(?:,\d+)? @@/;

/**
 * Collect the lines a unified diff adds, as printed by `git log -p -U0`; each
 * line keeps its new-side number in the commit that added it (not its line in
 * the final file). Removed lines are ignored, a deleted file adds nothing.
 * @returns {Array<{file: string, text: string, lineNumbers: number[]}>}
 */
export function addedLinesFromDiff(diff) {
  const files = new Map();
  let current;
  let lineNo = 0;
  let inHunk = false;
  let awaitingNewFile = false;
  for (const line of diff.split('\n')) {
    const hunk = HUNK_START.exec(line);
    if (DIFF_HEADER.test(line)) {
      inHunk = false;
      awaitingNewFile = false;
      current = undefined;
    } else if (!inHunk && OLD_FILE.test(line)) {
      awaitingNewFile = true;
    } else if (!inHunk && awaitingNewFile && NEW_FILE.test(line)) {
      // `+++ b/path`; git appends a tab to a name that contains spaces.
      // Only the header pair outside a hunk names a file: inside a hunk,
      // `+++ ...` is an added content line starting with `++`.
      const name = line.slice(4).trim().replace(/^b\//, '');
      current = name === '/dev/null' ? undefined : name;
      if (current && !files.has(current)) files.set(current, { file: current, lines: [], lineNumbers: [] });
      awaitingNewFile = false;
    } else if (hunk) {
      inHunk = true;
      awaitingNewFile = false;
      lineNo = Number(hunk[1]);
    } else if (inHunk && current && line.startsWith('+')) {
      const entry = files.get(current);
      entry.lines.push(line.slice(1));
      entry.lineNumbers.push(lineNo++);
    } else if (inHunk && current && line.startsWith(' ')) {
      lineNo++;
    }
  }
  return [...files.values()].map(({ file, lines, lineNumbers }) => ({ file, text: lines.join('\n'), lineNumbers }));
}

/** Human-readable hint for a rule id. */
export function ruleHint(ruleId) {
  return RULE_BY_ID.get(ruleId)?.hint ?? ruleId;
}
