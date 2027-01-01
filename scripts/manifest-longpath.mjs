#!/usr/bin/env node
// Merges `<longPathAware>true</longPathAware>` into the RT_MANIFEST
// resource #1 of a built `winds.exe`, preserving the DPI awareness and
// SegmentHeap settings the embedded gpui manifest already carries
// (WND-120). Cargo cannot opt out of gpui's `windows-manifest` feature and
// a link-time `/MANIFEST:EMBED` would collide with the embedded resource
// (CVT1100), so the merge happens post-link with the Windows Kits
// `mt.exe`. The script is idempotent: a manifest that already declares
// `longPathAware` is verified and left untouched.
//
// Usage:
//   node scripts/manifest-longpath.mjs [<exe>]          merge + self-check
//   node scripts/manifest-longpath.mjs --check [<exe>]  verify only, no write
//
// Exit codes: 0 success / already present / check ok; 1 check or
// self-check failed; 2 usage or tooling error (missing target, mt.exe not
// found, mt.exe failure).
import { execFileSync } from 'node:child_process';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const SMI_NS = 'http://schemas.microsoft.com/SMI/2016/WindowsSettings';
const LONG_PATH_ELEMENT = `<longPathAware xmlns="${SMI_NS}">true</longPathAware>`;

/** Locates the newest `mt.exe` under the Windows Kits bin roots, or null. */
export function find_mt_exe() {
  const roots = [process.env['ProgramFiles(x86)'], process.env['ProgramFiles']]
    .filter(Boolean)
    .map((root) => path.join(root, 'Windows Kits', '10', 'bin'));
  for (const binRoot of roots) {
    if (!fs.existsSync(binRoot)) continue;
    const versions = fs
      .readdirSync(binRoot, { withFileTypes: true })
      .filter((entry) => entry.isDirectory())
      .map((entry) => entry.name)
      .sort(compare_versions_desc);
    for (const version of versions) {
      const mt = path.join(binRoot, version, 'x64', 'mt.exe');
      if (fs.existsSync(mt)) return mt;
    }
  }
  return null;
}

/** Numeric dot-segment descending sort for Windows Kits version folders. */
function compare_versions_desc(a, b) {
  const pa = a.split('.').map((part) => Number(part) || 0);
  const pb = b.split('.').map((part) => Number(part) || 0);
  for (let i = 0; i < Math.max(pa.length, pb.length); i += 1) {
    if ((pa[i] ?? 0) !== (pb[i] ?? 0)) return (pb[i] ?? 0) - (pa[i] ?? 0);
  }
  return b.localeCompare(a);
}

/**
 * Pure manifest inspection: which of the required declarations the XML
 * carries. Consumed by the merge path, `--check` and the selftest.
 */
export function inspect_manifest(xml) {
  return {
    hasLongPathAware: /<longPathAware\b[^>]*>\s*true\s*<\/longPathAware>/i.test(xml),
    hasPerMonitorV2: /PerMonitorV2/i.test(xml),
    hasSegmentHeap: /<heapType[^>]*>SegmentHeap<\/heapType>/i.test(xml),
    hasWindowsSettings: /<windowsSettings\b[^>]*>/i.test(xml),
  };
}

/**
 * Pure manifest merge: inserts the longPathAware element as the first
 * child of `<windowsSettings>`. Returns the original XML unchanged when
 * the declaration is already present; xml null when the element cannot be
 * anchored (no windowsSettings block).
 */
export function insert_long_path_aware(xml) {
  if (inspect_manifest(xml).hasLongPathAware) {
    return { xml, changed: false };
  }
  const anchor = /<windowsSettings\b[^>]*>/i.exec(xml);
  if (!anchor) {
    return { xml: null, changed: false };
  }
  const at = anchor.index + anchor[0].length;
  return {
    xml: `${xml.slice(0, at)}${LONG_PATH_ELEMENT}${xml.slice(at)}`,
    changed: true,
  };
}

function run_mt(mt, args) {
  execFileSync(mt, args, { stdio: ['ignore', 'pipe', 'pipe'] });
}

function fail(message) {
  console.error(`[manifest-longpath] ${message}`);
  process.exit(2);
}

function resolve_target(argv) {
  const explicit = argv.find((arg) => arg !== '--check');
  if (explicit) {
    if (!fs.existsSync(explicit)) fail(`target not found: ${explicit}`);
    return path.resolve(explicit);
  }
  const targetDir = process.env.CARGO_TARGET_DIR || path.join(process.cwd(), 'target');
  const candidate = path.join(targetDir, 'debug', 'winds.exe');
  if (!fs.existsSync(candidate)) {
    fail(`no explicit target given and default missing: ${candidate}`);
  }
  return candidate;
}

function extract_manifest(mt, target, out) {
  run_mt(mt, [`-inputresource:${target};#1`, `-out:${out}`]);
  return fs.readFileSync(out, 'utf8');
}

function main() {
  const argv = process.argv.slice(2);
  const checkOnly = argv.includes('--check');
  const target = resolve_target(argv);
  const mt = find_mt_exe();
  if (!mt) fail('mt.exe not found under Windows Kits; install the Windows SDK');

  const extracted = path.join(os.tmpdir(), `winds-manifest-${process.pid}.xml`);
  let xml;
  try {
    xml = extract_manifest(mt, target, extracted);
  } catch (error) {
    fail(`mt.exe extract failed: ${error.message}`);
  }

  const before = inspect_manifest(xml);
  if (!before.hasPerMonitorV2 || !before.hasSegmentHeap) {
    fail(
      `embedded manifest lacks required settings (dpiAware PerMonitorV2: ${before.hasPerMonitorV2}, heapType SegmentHeap: ${before.hasSegmentHeap})`,
    );
  }
  if (checkOnly) {
    fs.rmSync(extracted, { force: true });
    if (!before.hasLongPathAware) {
      console.error('[manifest-longpath] check failed: longPathAware missing');
      process.exit(1);
    }
    console.log(`[manifest-longpath] check ok: ${target}`);
    return;
  }

  const merged = insert_long_path_aware(xml);
  if (merged.xml === null) {
    fail('embedded manifest has no windowsSettings block to anchor longPathAware');
  }
  if (!merged.changed) {
    fs.rmSync(extracted, { force: true });
    console.log(`[manifest-longpath] already present: ${target}`);
    return;
  }

  const patched = `${extracted}.patched`;
  try {
    fs.writeFileSync(patched, merged.xml);
    run_mt(mt, ['-manifest', patched, `-outputresource:${target};#1`]);
  } catch (error) {
    fail(`mt.exe merge failed: ${error.message}`);
  } finally {
    fs.rmSync(extracted, { force: true });
    fs.rmSync(patched, { force: true });
  }

  // Self-check: re-extract and require every declaration to survive.
  let after;
  try {
    after = inspect_manifest(extract_manifest(mt, target, extracted));
  } catch (error) {
    fail(`mt.exe self-check extract failed: ${error.message}`);
  } finally {
    fs.rmSync(extracted, { force: true });
  }
  if (!after.hasLongPathAware || !after.hasPerMonitorV2 || !after.hasSegmentHeap) {
    console.error('[manifest-longpath] self-check failed: merged manifest lost a setting');
    process.exit(1);
  }
  console.log(`[manifest-longpath] merged longPathAware into ${target}`);
}

// The selftest imports the pure helpers; only run the CLI when executed.
const isMain = process.argv[1] && path.resolve(process.argv[1]) === fileURLToPath(import.meta.url);
if (isMain) main();
