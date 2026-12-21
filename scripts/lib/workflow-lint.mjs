// Pure check engine for GitHub Actions workflow files. It is not a YAML
// parser: it only catches the mistakes GitHub reports as an opaque startup
// failure after the push, when the workflow can no longer run its own CI.
// No I/O here: scripts/workflow-lint.mjs reads the files. The rules mirror
// .github/AGENTS.md; keep the two in sync.

// `key: key: value`: a block mapping may not start on the line of its parent.
const NESTED_MAPPING = /^\s*(?:-\s+)?[A-Za-z_][\w.-]*:\s+[A-Za-z_][\w.-]*:/;
// `uses: owner/repo@ref`; a version comment or an input mapping may follow.
const USES = /^\s*(?:-\s+)?uses:\s*([^\s#]+)/;

/**
 * Lines that start a second block mapping on the line of the first, which is
 * a YAML parse error (for example `permissions: contents: read`).
 * @param {string} text workflow file content
 * @returns {number[]} 1-based line numbers
 */
export function nestedMappingLines(text) {
  return text.split(/\r?\n/).flatMap((line, index) => (NESTED_MAPPING.test(line) ? [index + 1] : []));
}

/**
 * Action references that are not pinned to a full commit SHA. A tag or a
 * branch can be moved by whoever owns the action repository. A local action
 * (`./path`) lives in this repository, so there is nothing to pin.
 * @param {string} text workflow file content
 * @returns {Array<{line: number, ref: string}>} 1-based line numbers
 */
export function unpinnedActions(text) {
  const hits = [];
  text.split(/\r?\n/).forEach((line, index) => {
    const ref = USES.exec(line)?.[1];
    if (ref && !/^\.\/|@[0-9a-f]{40}$/.test(ref)) hits.push({ line: index + 1, ref });
  });
  return hits;
}
