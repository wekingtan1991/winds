// Pure locale catalog validation engine. No I/O: callers supply a map of
// repo-relative paths to file text. Rules mirror docs/development/i18n.md
// and locales/AGENTS.md; keep both in sync.

export const KEY_RE = /^[a-z][a-z0-9_]*(?:\.[a-z][a-z0-9_]*)+$/;
export const PLACEHOLDER_NAME_RE = /^[a-z][a-z0-9_]*$/;
export const SOURCE_LOCALE = 'zh-CN';

export const RULES = Object.freeze([
  { id: 'invalid-json', source: 'docs/development/i18n.md「文件格式」' },
  { id: 'not-object', source: 'docs/development/i18n.md「文件格式」' },
  { id: 'duplicate-key', source: 'docs/development/i18n.md「文件格式」' },
  { id: 'key-format', source: 'docs/development/i18n.md「键格式」' },
  { id: 'value-type', source: 'docs/development/i18n.md「文件格式」' },
  { id: 'placeholder', source: 'docs/development/i18n.md「占位符语法」' },
  { id: 'wording', source: 'docs/development/i18n.md「文案规则」' },
  { id: 'file-parity', source: 'docs/development/i18n.md「新增文案的流程」' },
  { id: 'missing-key', source: 'docs/development/i18n.md「新增文案的流程」' },
  { id: 'extra-key', source: 'docs/development/i18n.md「新增文案的流程」' },
  { id: 'placeholder-parity', source: 'docs/development/i18n.md「占位符语法」' },
]);

const FILE_RE = /^locales\/([^/]+)\/(.+)\.json$/;

/** 1-based line number of a character offset. */
function lineOf(text, offset) {
  return text.slice(0, offset).split('\n').length;
}

/** Reads a JSON string starting at `state.i`, returning null if unterminated. */
function readString(state) {
  const text = state.text;
  let out = '';
  state.i++;
  while (state.i < text.length) {
    const ch = text[state.i++];
    if (ch === '"') return out;
    if (ch === '\\') {
      const esc = text[state.i++];
      if (esc === 'u') {
        const hex = text.slice(state.i, state.i + 4);
        out += String.fromCharCode(parseInt(hex, 16));
        state.i += 4;
      } else {
        out += ({ n: '\n', r: '\r', t: '\t', b: '\b', f: '\f', '"': '"', '\\': '\\', '/': '/' })[esc] ?? esc;
      }
    } else {
      out += ch;
    }
  }
  return null;
}

/**
 * Scans top-level keys of an already-valid JSON object, preserving each
 * duplicate occurrence so extra entries can be reported.
 */
function scanTopLevelKeys(text) {
  const state = { text, i: 0 };
  const keys = [];
  const skipSpace = () => {
    while (state.i < text.length && /\s/.test(text[state.i])) state.i++;
  };
  skipSpace();
  if (text[state.i] !== '{') return { keys, error: 'root must be an object' };
  state.i++;
  skipSpace();
  if (text[state.i] === '}') return { keys, error: null };
  while (state.i < text.length) {
    skipSpace();
    if (text[state.i] !== '"') return { keys, error: 'expected a quoted key' };
    const keyLine = lineOf(text, state.i);
    const key = readString(state);
    if (key === null) return { keys, error: 'unterminated key' };
    skipSpace();
    if (text[state.i] !== ':') return { keys, error: 'expected ":" after key' };
    state.i++;
    const valueStart = state.i;
    let depth = 0;
    let inString = false;
    let escaped = false;
    while (state.i < text.length) {
      const ch = text[state.i];
      if (inString) {
        if (escaped) escaped = false;
        else if (ch === '\\') escaped = true;
        else if (ch === '"') inString = false;
        state.i++;
        continue;
      }
      if (ch === '"') { inString = true; state.i++; continue; }
      if (ch === '{' || ch === '[') { depth++; state.i++; continue; }
      if (ch === '}' || ch === ']') {
        if (depth === 0) break;
        depth--;
        state.i++;
        continue;
      }
      if (ch === ',' && depth === 0) break;
      state.i++;
    }
    keys.push({ key, valueText: text.slice(valueStart, state.i), line: keyLine });
    skipSpace();
    if (text[state.i] === ',') { state.i++; continue; }
    if (text[state.i] === '}') break;
    return { keys, error: 'expected "," or "}"' };
  }
  return { keys, error: null };
}

/**
 * Validates a message template and returns its named placeholder set.
 * Syntax: `{{` and `}}` escape literal braces; `{name}` names a placeholder
 * with `[a-z][a-z0-9_]*`. Any other brace is a violation.
 */
export function parseTemplate(template) {
  const names = new Set();
  const errors = [];
  if (typeof template !== 'string') return { names, errors: ['template must be a string'] };
  if (template.trim().length === 0) errors.push('template must not be empty');
  else if (template !== template.trim()) errors.push('template must not have leading or trailing whitespace');
  let i = 0;
  while (i < template.length) {
    const ch = template[i];
    if (ch === '{' && template[i + 1] === '{') { i += 2; continue; }
    if (ch === '}' && template[i + 1] === '}') { i += 2; continue; }
    if (ch === '{') {
      const start = i + 1;
      let cursor = start;
      while (cursor < template.length && template[cursor] !== '}' && template[cursor] !== '{') cursor++;
      if (cursor >= template.length || template[cursor] !== '}') {
        errors.push('unclosed placeholder');
        break;
      }
      const name = template.slice(start, cursor);
      if (!PLACEHOLDER_NAME_RE.test(name)) errors.push(`invalid placeholder \`${name}\``);
      else names.add(name);
      i = cursor + 1;
      continue;
    }
    if (ch === '}') errors.push('unmatched closing brace');
    i++;
  }
  return { names, errors: [...new Set(errors)] };
}

/** Validates one catalog file and returns its entries plus violations. */
export function validateCatalog(file, text, locale) {
  const entries = new Map();
  const violations = [];
  const report = (rule, message, line = 1) => violations.push({ file, line, rule, message });

  let parsed;
  try {
    parsed = JSON.parse(text);
  } catch (error) {
    report('invalid-json', `invalid JSON: ${error.message}`);
    return { entries, violations };
  }
  if (parsed === null || typeof parsed !== 'object' || Array.isArray(parsed)) {
    report('not-object', 'catalog root must be a JSON object');
    return { entries, violations };
  }
  const { keys, error } = scanTopLevelKeys(text);
  if (error) {
    report('not-object', `cannot scan catalog entries: ${error}`);
    return { entries, violations };
  }
  const seen = new Set();
  for (const { key, valueText, line } of keys) {
    if (seen.has(key)) {
      report('duplicate-key', `duplicate key \`${key}\``, line);
      continue;
    }
    seen.add(key);
    if (!KEY_RE.test(key)) {
      report('key-format', `invalid key \`${key}\`; expected lowercase dot-separated segments`, line);
    }
    let value;
    try {
      value = JSON.parse(valueText);
    } catch {
      report('value-type', `value of \`${key}\` is not valid JSON`, line);
      continue;
    }
    if (typeof value !== 'string') {
      report('value-type', `value of \`${key}\` must be a string`, line);
      continue;
    }
    const { names, errors } = parseTemplate(value);
    for (const message of errors) report('placeholder', `${message} in \`${key}\``, line);
    if (locale === SOURCE_LOCALE && /[你您]/.test(value)) {
      report('wording', `source copy of \`${key}\` uses second-person pronoun`, line);
    }
    entries.set(key, { value, names, line });
  }
  return { entries, violations };
}

/**
 * Checks a set of catalogs (`{ 'locales/zh-CN/ui.json': text, ... }`)
 * for format, placeholder syntax, locale parity and key parity.
 * @param {Record<string, string>} catalogs
 * @param {string[]} expectedLocales locale directories that must mirror each catalog name
 * @returns {Array<{ file: string, line: number, rule: string, message: string }>}
 */
export function checkCatalogs(catalogs, expectedLocales = [SOURCE_LOCALE, 'en-US']) {
  const violations = [];
  const byName = new Map();
  const parsed = new Map();

  for (const [file, text] of Object.entries(catalogs)) {
    const match = FILE_RE.exec(file);
    if (!match) {
      violations.push({ file, line: 1, rule: 'key-format', message: 'locale catalog must be at locales/<locale>/<name>.json' });
      continue;
    }
    const [, locale, name] = match;
    const result = validateCatalog(file, text, locale);
    violations.push(...result.violations);
    parsed.set(file, result.entries);
    if (!byName.has(name)) byName.set(name, new Map());
    byName.get(name).set(locale, file);
  }

  for (const [name, locales] of byName) {
    for (const locale of expectedLocales) {
      if (!locales.has(locale)) {
        const file = locales.values().next().value;
        violations.push({
          file,
          line: 1,
          rule: 'file-parity',
          message: `missing catalog locales/${locale}/${name}.json`,
        });
      }
    }
    const sourceFile = locales.get(SOURCE_LOCALE);
    if (!sourceFile) continue;
    const sourceEntries = parsed.get(sourceFile);
    for (const [locale, file] of locales) {
      if (locale === SOURCE_LOCALE || !expectedLocales.includes(locale)) continue;
      const entries = parsed.get(file);
      for (const key of sourceEntries.keys()) {
        if (!entries.has(key)) {
          violations.push({ file, line: 1, rule: 'missing-key', message: `missing key \`${key}\` from ${SOURCE_LOCALE}` });
        }
      }
      for (const [key, entry] of entries) {
        if (!sourceEntries.has(key)) {
          violations.push({ file, line: entry.line, rule: 'extra-key', message: `key \`${key}\` has no ${SOURCE_LOCALE} source` });
          continue;
        }
        const sourceNames = sourceEntries.get(key).names;
        const [onlySource, onlyTranslation] = compareSets(sourceNames, entry.names);
        if (onlySource.length || onlyTranslation.length) {
          const detail = [
            onlySource.length ? `missing placeholders ${onlySource.join(', ')}` : '',
            onlyTranslation.length ? `extra placeholders ${onlyTranslation.join(', ')}` : '',
          ].filter(Boolean).join('; ');
          violations.push({ file, line: entry.line, rule: 'placeholder-parity', message: `\`${key}\` placeholder mismatch: ${detail}` });
        }
      }
    }
  }
  return violations;
}

function compareSets(left, right) {
  return [
    [...left].filter((item) => !right.has(item)),
    [...right].filter((item) => !left.has(item)),
  ];
}
