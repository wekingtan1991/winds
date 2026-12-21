// Pure helpers for the git hook runner. No I/O here: scripts/git-hooks.mjs
// talks to git and node; the hooks themselves are the shims in .githooks/.

/**
 * True when every changed file is a docs-only change, the only kind that may
 * be pushed straight to main. The definition lives in
 * docs/coding-standards.md「Commit 规范」; keep the two in sync.
 */
export function isDocsOnly(files) {
  const isDoc = (file) => {
    const p = file.replace(/\\/g, '/');
    const base = p.split('/').pop();
    return p.startsWith('docs/') || p === 'README.md' || p === 'GLOSSARY.md' || base === 'AGENTS.md';
  };
  return files.every(isDoc);
}

/**
 * Parse the `<local ref> <local sha> <remote ref> <remote sha>` lines git
 * feeds to pre-push on stdin. Malformed lines are dropped; branch deletions
 * (an all-zero local sha) push no content and are dropped too.
 */
export function parsePushUpdates(stdin) {
  return stdin
    .split(/\r?\n/)
    .map((line) => line.trim().split(/\s+/))
    .filter((parts) => parts.length === 4)
    .map(([localRef, localSha, remoteRef, remoteSha]) => ({ localRef, localSha, remoteRef, remoteSha }))
    .filter((update) => !/^0+$/.test(update.localSha));
}

/** Split staged files into the syntax checks pre-commit can run without cargo. */
export function syntaxCheckFiles(files) {
  const mjs = [];
  const ps1 = [];
  for (const file of files) {
    if (/\.(mjs|js)$/.test(file)) mjs.push(file);
    else if (/\.ps1$/.test(file)) ps1.push(file);
  }
  return { mjs, ps1 };
}
