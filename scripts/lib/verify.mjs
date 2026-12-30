// Pure mapping from changed files to the smallest sufficient check set.
// No I/O here: scripts/verify.mjs parses args and runs the commands.
// The mapping is mirrored in docs/development/README.md「按改动运行检查」
// and the root AGENTS.md; keep all three in sync.

export const crateNames = ['winds-core', 'winds-view-logic', 'winds-app'];

export const NOTES = Object.freeze({
  agents: 'AGENTS.md 是代理规则：对照 docs/development/docs-style.md 的受众分层，不写面向人的说明；核对差异与链接。',
  docsManual: '文档改动：docs-lint 已覆盖结构、导语、链接、禁词与表格行数；格式语义、中英文排版与事实一致仍按 docs/development/docs-style.md「检查方式」手工核对。',
  glossary: 'GLOSSARY.md 是术语唯一真相源：核对术语写法与全库用词一致。',
  githooks: '.githooks/ 只放 sh 垫片：逻辑在 scripts/git-hooks.mjs；垫片保持 LF（.gitattributes 已锁定），改后在真实提交上演练一次对应的拦截。',
  locales: '文案改动：源语言是 locales/zh-CN，先改源文案并做格式检查；影响排版才核对相关界面。',
  unmapped: '未被映射的路径：无自动检查。',
});

function isDocsScope(p) {
  return p === 'README.md' || (p.startsWith('docs/') && !p.endsWith('/AGENTS.md'));
}

/**
 * Map repo-relative changed files to check steps and manual reminders.
 * @param {string[]} files repo-relative paths as given on the command line
 * @returns {Array<{ type: 'command', cmd: string, args: string[], files: string[] }
 *               | { type: 'note', message: string, files: string[] }>}
 * @throws when a crates/ path names an unknown crate
 */
export function plan(files) {
  const docFiles = [];
  const localeFiles = [];
  const nodeCheckFiles = [];
  const ps1Files = [];
  const workflowFiles = [];
  const hostFiles = [];
  const crateFiles = new Map();
  const moduleCycleFiles = [];
  let workspaceCheck = false;
  const notes = new Map();

  const addNote = (message, file) => {
    const list = notes.get(message) ?? [];
    list.push(file);
    notes.set(message, list);
  };

  for (const file of files) {
    const p = file.replace(/\\/g, '/');
    if (p.startsWith('locales/')) {
      if (p.endsWith('.json')) localeFiles.push(p);
      else addNote(NOTES.locales, file);
      continue;
    }
    if (p.startsWith('.githooks/')) {
      addNote(NOTES.githooks, file);
      continue;
    }
    if (p.startsWith('.github/workflows/') && /\.ya?ml$/.test(p)) {
      workflowFiles.push(p);
      continue;
    }
    if (p.endsWith('.md')) {
      const base = p.split('/').pop();
      if (base === 'AGENTS.md') {
        addNote(NOTES.agents, file);
      } else if (isDocsScope(p)) {
        docFiles.push(p);
        addNote(NOTES.docsManual, file);
      } else if (p === 'GLOSSARY.md') {
        addNote(NOTES.glossary, file);
      } else {
        addNote(NOTES.docsManual, file);
      }
      continue;
    }
    if (p.startsWith('crates/')) {
      const crate = p.split('/')[1];
      if (!crateNames.includes(crate)) {
        throw new Error(`Unknown crate in ${file}`);
      }
      const list = crateFiles.get(crate) ?? [];
      list.push(file);
      crateFiles.set(crate, list);
      moduleCycleFiles.push(file);
      continue;
    }
    if (p.startsWith('src-gpui/')) {
      hostFiles.push(file);
      moduleCycleFiles.push(file);
      continue;
    }
    if (p === 'scripts/module-cycles.mjs') {
      nodeCheckFiles.push(p);
      moduleCycleFiles.push(p);
      continue;
    }
    if ((p.startsWith('scripts/') || p.startsWith('tools/')) && p.endsWith('.mjs')) {
      nodeCheckFiles.push(p);
      continue;
    }
    if ((p.startsWith('scripts/') || p.startsWith('tools/')) && p.endsWith('.ps1')) {
      ps1Files.push(p);
      continue;
    }
    if (p === 'Cargo.toml' || p.startsWith('resources/')) {
      workspaceCheck = true;
      continue;
    }
    addNote(NOTES.unmapped, file);
  }

  const commands = [];
  // Every run first scans the whole tree for secrets and identity values: it is
  // cheap, and a secret is not tied to whichever files happen to be listed.
  if (files.length > 0) {
    commands.push({ type: 'command', cmd: 'node', args: ['scripts/secret-scan.mjs'], files: ['(全部已跟踪文件)'] });
  }
  if (docFiles.length) {
    commands.push({ type: 'command', cmd: 'node', args: ['scripts/docs-lint.mjs', ...docFiles], files: [...docFiles] });
  }
  if (localeFiles.length) {
    commands.push({ type: 'command', cmd: 'node', args: ['scripts/locale-check.mjs', ...localeFiles], files: localeFiles });
  }
  for (const file of nodeCheckFiles) {
    commands.push({ type: 'command', cmd: 'node', args: ['--check', file], files: [file] });
  }
  if (nodeCheckFiles.length) {
    commands.push({ type: 'command', cmd: 'node', args: ['scripts/selftest.mjs'], files: [...nodeCheckFiles] });
  }
  if (ps1Files.length) {
    commands.push({ type: 'command', cmd: 'node', args: ['scripts/ps1-ascii.mjs', ...ps1Files], files: [...ps1Files] });
  }
  if (workflowFiles.length) {
    commands.push({ type: 'command', cmd: 'node', args: ['scripts/workflow-lint.mjs', ...workflowFiles], files: [...workflowFiles] });
  }
  if (moduleCycleFiles.length) {
    commands.push({ type: 'command', cmd: 'node', args: ['scripts/module-cycles.mjs'], files: [...moduleCycleFiles] });
  }
  for (const [crate, list] of crateFiles) {
    commands.push({ type: 'command', cmd: 'cargo', args: ['test', '-p', crate], files: list });
  }
  if (hostFiles.length) {
    commands.push({ type: 'command', cmd: 'cargo', args: ['check', '-p', 'winds'], files: [...hostFiles] });
  }
  if (workspaceCheck) {
    commands.push({ type: 'command', cmd: 'cargo', args: ['check', '--workspace'], files: ['Cargo.toml', 'resources/'] });
  }

  const noteSteps = [...notes].map(([message, list]) => ({ type: 'note', message, files: list }));
  return [...commands, ...noteSteps];
}
