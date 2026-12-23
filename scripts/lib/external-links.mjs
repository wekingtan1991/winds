// Pure logic for the nightly external-link check. No filesystem or network I/O.
// Consumers: scripts/external-links.mjs and scripts/selftest.mjs.

export const DEFAULT_TIMEOUT_MS = 8000;
export const DEFAULT_RETRIES = 2;
export const MAX_BACKOFF_MS = 10000;
const BACKOFF_MS = [500, 1000, 2000];
const RETRYABLE_STATUS = new Set([408, 429]);

// Central exclusion register with reasons: sites that require login, throttle
// automation strictly, or forbid automated access. Hosts match exact or subdomain.
export const EXCLUSIONS = Object.freeze([]);

const MD_LINK_RE = /!?\[[^\]]*\]\((https:\/\/[^\s)]+)\)/g;
const AUTO_LINK_RE = /<(https:\/\/[^>\s]+)>/g;
const INLINE_CODE_RE = /`[^`]*`/g;

function hostOf(url) {
  try {
    return new URL(url).hostname.toLowerCase();
  } catch {
    return null;
  }
}

/** Extract https:// links from Markdown docs, skipping code and HTML comments. */
export function extractLinks(files) {
  const links = [];
  let inFence = false;
  let fenceChar = '';
  let fenceLen = 0;
  let inComment = false;
  for (const { path, text } of files) {
    inFence = false;
    inComment = false;
    const lines = text.split(/\r?\n/);
    for (let i = 0; i < lines.length; i++) {
      const raw = lines[i];
      const fence = /^\s*(`{3,}|~{3,})/.exec(raw);
      if (fence) {
        const ch = fence[1][0];
        const len = fence[1].length;
        if (!inFence) { inFence = true; fenceChar = ch; fenceLen = len; continue; }
        if (ch === fenceChar && len >= fenceLen) { inFence = false; continue; }
      }
      if (inFence) continue;
      let line = raw.replace(INLINE_CODE_RE, '');
      if (inComment) {
        const end = line.indexOf('-->');
        if (end === -1) continue;
        line = line.slice(end + 3);
        inComment = false;
      }
      const start = line.indexOf('<!--');
      if (start !== -1) {
        const end = line.indexOf('-->', start + 4);
        if (end === -1) { inComment = true; line = line.slice(0, start); }
        else line = line.slice(0, start) + line.slice(end + 3);
      }
      const found = new Set();
      for (const re of [MD_LINK_RE, AUTO_LINK_RE]) {
        re.lastIndex = 0;
        for (const m of line.matchAll(re)) found.add(m[1]);
      }
      for (const url of found) {
        const host = hostOf(url);
        if (host) links.push({ file: path, line: i + 1, url, host });
      }
    }
  }
  return links;
}

/** Keep the first occurrence of each URL so one link is probed once. */
export function dedupeLinks(links) {
  const seen = new Set();
  const out = [];
  for (const link of links) {
    if (seen.has(link.url)) continue;
    seen.add(link.url);
    out.push(link);
  }
  return out;
}

/** Return the matching exclusion entry, or null. */
export function matchExclusion(url, exclusions = EXCLUSIONS) {
  const host = hostOf(url);
  if (!host) return null;
  for (const entry of exclusions) {
    if (host === entry.host || host.endsWith(`.${entry.host}`)) return entry;
  }
  return null;
}

export function isRetryable(status, error) {
  return error === 'timeout' || RETRYABLE_STATUS.has(status);
}

/** 429 and timeouts back off, honouring a numeric Retry-After up to a cap. */
export function backoffMs(attempt, retryAfter = null) {
  const seconds = Number(retryAfter);
  if (retryAfter !== null && retryAfter !== undefined && Number.isFinite(seconds) && seconds >= 0) {
    return Math.min(Math.round(seconds * 1000), MAX_BACKOFF_MS);
  }
  return BACKOFF_MS[Math.min(Math.max(attempt, 0), BACKOFF_MS.length - 1)];
}

/** Classify a final probe outcome; retry exhaustion is never a confirmed break. */
export function classifyStatus({ status, error }) {
  if (isRetryable(status, error)) return 'retry-exhausted';
  if (typeof status === 'number' && status >= 200 && status < 300) return 'ok';
  return 'broken';
}

/** Render findings with position, host and status only; never echo URLs or queries. */
export function formatReport(entries) {
  const groups = [
    ['BROKEN', 'broken'],
    ['RETRY-EXHAUSTED', 'retry-exhausted'],
    ['EXCLUDED', 'excluded'],
  ];
  const counts = { ok: 0, broken: 0, 'retry-exhausted': 0, excluded: 0 };
  for (const e of entries) counts[e.category] = (counts[e.category] ?? 0) + 1;
  const total = entries.length;
  const lines = [
    `external-links: ${total} link(s), ok ${counts.ok}, broken ${counts.broken}, retry-exhausted ${counts['retry-exhausted']}, excluded ${counts.excluded}`,
  ];
  for (const [title, category] of groups) {
    const items = entries.filter((e) => e.category === category);
    if (!items.length) continue;
    lines.push(title);
    for (const e of items) {
      const suffix = e.reason ? ` (${e.reason})` : '';
      lines.push(`  ${e.file}:${e.line}  ${e.host}  ${e.status}${suffix}`);
    }
  }
  return { text: lines.join('\n'), counts };
}
