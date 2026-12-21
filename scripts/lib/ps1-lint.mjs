// Pure ASCII check engine for PowerShell scripts. PS 5.1 reads BOM-less
// .ps1 files as ANSI, so non-ASCII characters would be silently mojibake'd.
// No I/O here: scripts/ps1-ascii.mjs reads the files. Rule and rationale
// live in tools/AGENTS.md.

/**
 * Find lines containing non-ASCII characters.
 * @param {string} text file content
 * @returns {Array<{line: number, column: number, snippet: string}>} one hit
 *   per offending line, 1-based line and column
 */
export function findNonAscii(text) {
  const hits = [];
  const lines = text.split(/\r?\n/);
  for (let index = 0; index < lines.length; index++) {
    const line = lines[index];
    for (let column = 0; column < line.length; column++) {
      if (line.charCodeAt(column) > 127) {
        hits.push({ line: index + 1, column: column + 1, snippet: line.trim().slice(0, 40) });
        break;
      }
    }
  }
  return hits;
}
