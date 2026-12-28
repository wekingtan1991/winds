// Pure documentation lint engine for Winds. Rules mirror
// docs/development/docs-style.md; keep both in sync (see the
// "检查方式" section there for the automated/manual split).
// Zero dependencies and no I/O: callers supply a resolver
// ({ exists(rel), slugs(rel) }) backed by the filesystem or tests.

import path from 'node:path';

export const CONFIG = Object.freeze({
  leadMaxChars: 150,
  // Keep in sync with docs/development/docs-style.md「语气与用词」:
  // second/first person pronouns, listed colloquialisms, and the
  // forbidden "待验证" status. Unverifiable adjectives stay manual.
  bannedWords: ['你', '您', '我们', '搞定', '挺', '其实', '基本上', '几乎瞬间', '连不上', '待验证'],
  // docs/development/docs-style.md「链接与图片」: link text names the target.
  bannedLinkTexts: ['这里', '此处', '链接'],
});

export const RULES = [
  { id: 'headings', source: 'docs/development/docs-style.md「页面结构」' },
  { id: 'lead', source: 'docs/development/docs-style.md「页面结构」' },
  { id: 'wording', source: 'docs/development/docs-style.md「语气与用词」' },
  { id: 'links', source: 'docs/development/docs-style.md「链接与图片」' },
  { id: 'dup-link', source: 'docs/development/docs-style.md「链接与图片」' },
  { id: 'filename', source: 'docs/development/docs-style.md「页面结构」' },
  { id: 'table', source: 'docs/development/docs-style.md「表格」' },
  { id: 'disable-comment', source: 'docs/development/docs-style.md「检查方式」' },
];

const DOCS_PREFIX = 'docs/';
const RULE_IDS = new Set(RULES.map((rule) => rule.id));

const FENCE_LINE = /^ {0,3}(`{3,}|~{3,})/;
const FENCE_CLOSE = /^ {0,3}(`{3,}|~{3,})\s*$/;
const ATX_HEADING = /^ {0,3}(#{1,6})\s+(.*?)\s*$/;
const LIST_LINE = /^ {0,3}(?:[-*+]|\d+[.)])\s+/;
const TABLE_LINE = /^ {0,3}\|/;
const QUOTE_LINE = /^ {0,3}>/;
const HTML_LINE = /^ {0,3}</;
const TRAILING_PUNCT = /[。．，、；：！？…（）【】《》「」『』“”‘’,.;:!?]$/u;
const LINK_RE = /(!?)\[([^\][]*)\]\(([^()]*)\)/g;

/**
 * Replace fenced code blocks and HTML comments with blank lines so later
 * checks only see prose. Returns 1-based prose lines plus the lint
 * directives found in comments, each with its line number.
 */
function buildProse(text) {
  const rawLines = text.split(/\r?\n/);
  const masked = [];
  let fence = null;
  for (const line of rawLines) {
    if (fence) {
      const close = FENCE_CLOSE.exec(line);
      if (close && close[1][0] === fence.char && close[1].length >= fence.len) fence = null;
      masked.push('');
      continue;
    }
    const open = FENCE_LINE.exec(line);
    if (open) {
      fence = { char: open[1][0], len: open[1].length };
      masked.push('');
      continue;
    }
    masked.push(line);
  }
  const joined = masked.join('\n');
  const directives = [];
  const blanked = joined.replace(/<!--([\s\S]*?)-->/g, (whole, inner, offset) => {
    const line = joined.slice(0, offset).split('\n').length;
    directives.push({ line, inner });
    return whole.replace(/[^\n]/g, ' ');
  });
  return { lines: blanked.split('\n'), directives };
}

/** Markdown inline formatting reduced to plain text. */
export function inlinePlain(md) {
  let s = md.replace(/!\[([^\]]*)\]\([^)]*\)/g, '$1');
  s = s.replace(/\[([^\]]*)\]\([^)]*\)/g, '$1');
  s = s.replace(/`([^`]*)`/g, '$1');
  s = s.replace(/\*\*([^*]+)\*\*/g, '$1');
  s = s.replace(/\*([^*]+)\*/g, '$1');
  return s;
}

/** Prose with inline code spans removed (code content is machine matter). */
function stripInlineCode(md) {
  return md.replace(/`([^`]*)`/g, '');
}

/** GitHub-compatible anchor slug for a heading (CJK kept, spaces to '-'). */
export function slugify(raw) {
  const text = inlinePlain(raw).toLowerCase();
  let out = '';
  for (const ch of text) {
    if (/[\p{L}\p{N}\p{M}\s_-]/u.test(ch)) out += ch;
  }
  return out.replace(/ /g, '-');
}

function collectHeadings(lines) {
  const headings = [];
  for (let i = 0; i < lines.length; i++) {
    const m = ATX_HEADING.exec(lines[i]);
    if (!m) continue;
    const raw = m[2].replace(/\s+#+\s*$/, '').trim();
    headings.push({ level: m[1].length, raw, line: i + 1 });
  }
  return headings;
}

/** Heading anchor slugs of a document, for cross-file anchor checks. */
export function headingSlugs(text) {
  const { lines } = buildProse(text);
  const slugs = new Set();
  for (const h of collectHeadings(lines)) slugs.add(slugify(h.raw));
  return slugs;
}

/**
 * Parse `<!-- docs-lint disable=<ids> 原因 -->` / `<!-- docs-lint enable=<ids> -->`
 * comments. A disable takes effect from its own line until the matching enable.
 * Malformed directives are violations in their own right.
 */
function createGate(directives, add) {
  const events = [];
  for (const directive of directives) {
    const m = /^\s*docs-lint\s+(disable|enable)\s*=\s*([A-Za-z0-9,-]+)\s*([\s\S]*)$/.exec(directive.inner);
    if (!m) continue;
    const [, action, idsRaw, rest] = m;
    const ids = idsRaw.split(',').map((id) => id.trim()).filter(Boolean);
    for (const id of ids) {
      if (!RULE_IDS.has(id)) add('disable-comment', directive.line, `未知的规则 id“${id}”`);
    }
    if (action === 'disable' && rest.trim().length < 2) {
      add('disable-comment', directive.line, 'disable 注释必须写明原因');
    }
    events.push({ line: directive.line, ids, on: action === 'disable' });
  }
  const isEnabled = (rule, line) => {
    let enabled = true;
    for (const event of events) {
      if (event.line > line || !event.ids.includes(rule)) continue;
      enabled = !event.on;
    }
    return enabled;
  };
  return { isEnabled };
}

function checkFilename(docPath, add) {
  if (!docPath.startsWith(DOCS_PREFIX) || docPath.endsWith('/AGENTS.md')) return;
  const okPart = (part) => /^[a-z0-9]+(-[a-z0-9]+)*$/.test(part);
  const segments = docPath.slice(DOCS_PREFIX.length).split('/');
  const file = segments.pop();
  for (const dir of segments) {
    if (!okPart(dir)) add('filename', 1, `目录名用小写英文单词加连字符：${dir}`);
  }
  if (file !== 'README.md' && !okPart(file.replace(/\.md$/, ''))) {
    add('filename', 1, `文件名用小写英文单词加连字符：${file}`);
  }
}

function checkHeadings(headings, add) {
  if (headings.length === 0) {
    add('headings', 1, '页面缺少一级标题');
    return;
  }
  if (headings[0].level !== 1) add('headings', headings[0].line, '页面第一个标题应是一级标题');
  const h1s = headings.filter((h) => h.level === 1);
  if (h1s.length === 0) add('headings', headings[0].line, '页面缺少一级标题');
  for (const h of h1s.slice(1)) add('headings', h.line, '页面只有一个一级标题');

  const seen = new Map();
  let prev = null;
  for (const h of headings) {
    const text = inlinePlain(h.raw).trim();
    if (h.level > 4) add('headings', h.line, '标题层级最多到四级');
    if (prev && h.level > prev.level + 1) {
      add('headings', h.line, `标题不跳级：从 ${prev.level} 级直接到 ${h.level} 级`);
    }
    if (seen.has(text)) add('headings', h.line, `同页标题不重名：${text}`);
    seen.set(text, h.line);
    if (TRAILING_PUNCT.test(text)) add('headings', h.line, '标题不加标点');
    if (/\[[^\]]*\]\([^)]*\)/.test(h.raw)) add('headings', h.line, '标题不放链接');
    if (/^(\*\*[^*]+\*\*|`[^`]+`)$/.test(h.raw)) {
      add('headings', h.line, '标题不用加粗或代码格式包住整个标题');
    }
    prev = h;
  }
  checkStepNumbering(headings, add);
}

/**
 * docs-style「分步」: a sibling heading group either carries no numbers at
 * all, or is a numbered step sequence 1..n with every sibling numbered.
 */
function checkStepNumbering(headings, add) {
  const root = [];
  const groups = [root];
  const stack = []; // { level, group } — group collects the children of that heading
  for (const h of headings) {
    const own = [];
    groups.push(own);
    if (h.level === 1) {
      stack.length = 0;
      stack.push({ level: 1, group: own });
      continue;
    }
    while (stack.length && stack[stack.length - 1].level >= h.level) stack.pop();
    const parent = stack.length ? stack[stack.length - 1].group : root;
    parent.push(h);
    stack.push({ level: h.level, group: own });
  }
  const isNumbered = (h) => /^\d+\.\s/.test(inlinePlain(h.raw));
  for (const group of groups) {
    const numbered = group.filter(isNumbered);
    if (numbered.length === 0) continue;
    if (numbered.length !== group.length) {
      for (const h of group) {
        if (!isNumbered(h)) {
          add('headings', h.line, '同级标题混用编号与不编号；分步的同级标题应全部编号');
        }
      }
      continue;
    }
    let expected = 1;
    for (const h of group) {
      const n = Number.parseInt(inlinePlain(h.raw), 10);
      if (n !== expected) {
        add('headings', h.line, `分步编号应从 1 开始连续递增，此处应为 ${expected}`);
      }
      expected++;
    }
  }
}

function checkLead(headings, lines, add) {
  const h1 = headings.find((h) => h.level === 1);
  if (!h1) return;
  let i = h1.line; // 0-based index of the line after the H1
  while (i < lines.length && !lines[i].trim()) i++;
  if (i >= lines.length) {
    add('lead', h1.line, '一级标题之后应有导语段落');
    return;
  }
  const line = lines[i];
  let kind = null;
  if (ATX_HEADING.test(line)) kind = '标题';
  else if (LIST_LINE.test(line)) kind = '列表';
  else if (TABLE_LINE.test(line)) kind = '表格';
  else if (QUOTE_LINE.test(line)) kind = '告警块或引用块';
  else if (HTML_LINE.test(line)) kind = 'HTML 块';
  if (kind) {
    add('lead', i + 1, `一级标题的下一段应是导语段落，不能是${kind}`);
    return;
  }
  let text = '';
  let j = i;
  while (j < lines.length && lines[j].trim()) {
    text += inlinePlain(lines[j]);
    j++;
  }
  const len = [...text.trim()].length;
  if (len > CONFIG.leadMaxChars) {
    add('lead', i + 1, `导语不超过 ${CONFIG.leadMaxChars} 字，当前 ${len} 字`);
  }
}

const TABLE_DELIMITER_CELL = /^:?-+:?$/;

function isTableDelimiter(line) {
  const cells = line.trim().replace(/^\||\|$/g, '').split('|');
  return cells.length > 0 && cells.every((cell) => TABLE_DELIMITER_CELL.test(cell.trim()));
}

/** docs-style「表格」: at least 3 data rows excluding header and delimiter. */
function checkTables(lines, add) {
  let i = 0;
  while (i < lines.length) {
    if (!TABLE_LINE.test(lines[i])) {
      i++;
      continue;
    }
    const start = i;
    while (i < lines.length && TABLE_LINE.test(lines[i])) i++;
    if (i - start >= 2 && isTableDelimiter(lines[start + 1])) {
      const rows = i - start - 2;
      if (rows < 3) {
        add('table', start + 1, `表格数据行（不含表头与分隔行）至少 3 行，当前 ${rows} 行；只有两项内容时改用段落或列表`);
      }
    }
  }
}

function checkWording(lines, add) {
  for (let i = 0; i < lines.length; i++) {
    const bare = stripInlineCode(lines[i]);
    if (!bare.trim()) continue;
    for (const word of CONFIG.bannedWords) {
      let idx = bare.indexOf(word);
      while (idx !== -1) {
        add('wording', i + 1, `避免使用“${word}”`);
        idx = bare.indexOf(word, idx + word.length);
      }
    }
  }
}

function checkLinks(doc, lines, ownSlugs, resolvers, add) {
  let paraId = 0;
  const perPara = new Map(); // paraId -> Map(key -> first line)
  for (let i = 0; i < lines.length; i++) {
    const line = lines[i];
    if (!line.trim()) {
      paraId++;
      continue;
    }
    if (ATX_HEADING.test(line)) continue; // headings may not carry links; flagged by the headings rule
    const bare = stripInlineCode(line);
    if (!bare.trim()) continue;
    for (const m of bare.matchAll(LINK_RE)) {
      const isImage = m[1] === '!';
      const text = m[2].trim();
      const hrefRaw = m[3].trim();
      const at = i + 1;
      if (!isImage && text) {
        for (const bad of CONFIG.bannedLinkTexts) {
          if (text.includes(bad)) add('links', at, `链接文字写目标名称，不用“${bad}”`);
        }
      }
      if (!hrefRaw) continue;
      const key = checkTarget(doc.path, hrefRaw, at, ownSlugs, resolvers, add);
      if (!key) continue;
      let seen = perPara.get(paraId);
      if (!seen) {
        seen = new Map();
        perPara.set(paraId, seen);
      }
      if (seen.has(key)) {
        add('dup-link', at, `同一段中指向同一目标的链接只保留第一个，首次见第 ${seen.get(key)} 行`);
      } else {
        seen.set(key, at);
      }
    }
  }
}

/** Validate one link target; returns a dedup key or null to skip. */
function checkTarget(fromPath, hrefRaw, line, ownSlugs, resolvers, add) {
  let href = hrefRaw;
  const angle = /^<(.*)>$/.exec(href);
  if (angle) href = angle[1];
  const space = href.search(/\s/);
  if (space !== -1) href = href.slice(0, space); // drop the link title
  if (!href) return null;
  if (/^https?:/i.test(href) || /^mailto:/i.test(href)) return `ext:${href}`;
  if (/^[a-z][a-z0-9+.-]*:/i.test(href)) return null; // other schemes stay unchecked

  let filePart = href;
  let anchor = '';
  const hash = href.indexOf('#');
  if (hash !== -1) {
    filePart = href.slice(0, hash);
    anchor = href.slice(hash + 1);
  }
  filePart = filePart.replace(/\\/g, '/');
  try {
    filePart = decodeURIComponent(filePart);
  } catch {
    // keep the raw spelling when percent-decoding fails
  }

  if (filePart === '') {
    const slug = slugify(anchor);
    if (anchor && !ownSlugs.has(slug)) {
      add('links', line, `锚点在本页不存在：#${anchor}`);
    }
    return `self#${slug}`;
  }

  const base = path.posix.dirname(fromPath.replace(/\\/g, '/'));
  const resolved = path.posix.normalize(path.posix.join(base, filePart));
  if (!resolvers.exists(resolved)) {
    add('links', line, `链接目标不存在：${resolved}`);
    return `raw:${hrefRaw}`;
  }
  const slug = slugify(anchor);
  if (anchor && !resolvers.slugs(resolved).has(slug)) {
    add('links', line, `锚点在目标文件中不存在：${resolved}#${anchor}`);
  }
  return `${resolved}#${slug}`;
}

/**
 * Lint one document.
 * @param {{ path: string, text: string }} doc repo-relative path and content
 * @param {{ exists: (rel: string) => boolean, slugs: (rel: string) => Set<string> }} resolvers
 * @returns {Array<{ rule: string, line: number, message: string }>}
 */
export function lintDoc(doc, resolvers) {
  const violations = [];
  const add = (rule, line, message) => {
    violations.push({ rule, line, message });
  };
  const { lines, directives } = buildProse(doc.text);
  const gate = createGate(directives, add);
  const gatedAdd = (rule, line, message) => {
    if (gate.isEnabled(rule, line)) add(rule, line, message);
  };
  checkFilename(doc.path, gatedAdd);
  const headings = collectHeadings(lines);
  checkHeadings(headings, gatedAdd);
  checkLead(headings, lines, gatedAdd);
  checkWording(lines, gatedAdd);
  checkTables(lines, gatedAdd);
  const ownSlugs = new Set(headings.map((h) => slugify(h.raw)));
  checkLinks(doc, lines, ownSlugs, resolvers, gatedAdd);
  return violations;
}
