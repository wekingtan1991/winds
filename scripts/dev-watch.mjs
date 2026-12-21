#!/usr/bin/env node
// Development rebuild loop: watches Rust sources and rebuilds the `winds` host.
// `.scratch/dev-hold` pauses rebuilds (see scripts/dev-hold.mjs).
import { spawnSync } from 'node:child_process';
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const repoRoot = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');
const holdFile = path.join(repoRoot, '.scratch', 'dev-hold');
const watchDirs = ['crates', 'src-gpui'];
const watchFiles = ['Cargo.toml'];
let timer = null;
let building = false;
let pending = false;

function isHeld() {
  return fs.existsSync(holdFile);
}

function build() {
  if (building) {
    pending = true;
    return;
  }
  if (isHeld()) {
    pending = true;
    return;
  }
  pending = false;
  building = true;
  const result = spawnSync('cargo', ['build', '-p', 'winds'], { cwd: repoRoot, stdio: 'inherit' });
  building = false;
  if (result.error) console.error(`[dev-watch] ${result.error.message}`);
  if (result.status !== 0) console.error(`[dev-watch] build exited with ${result.status}`);
  if (pending) schedule();
}

function schedule() {
  clearTimeout(timer);
  timer = setTimeout(build, 300);
}

function watchDir(dir) {
  const full = path.join(repoRoot, dir);
  if (!fs.existsSync(full)) return;
  try {
    fs.watch(full, { recursive: true }, (_event, filename) => {
      if (filename && (filename.includes('target') || filename.includes('.scratch'))) return;
      schedule();
    });
  } catch (error) {
    console.error(`[dev-watch] cannot watch ${dir}: ${error.message}`);
  }
}

for (const dir of watchDirs) watchDir(dir);
for (const file of watchFiles) {
  const full = path.join(repoRoot, file);
  if (fs.existsSync(full)) fs.watchFile(full, { interval: 500 }, schedule);
}

let wasHeld = isHeld();
setInterval(() => {
  const held = isHeld();
  if (wasHeld && !held) schedule();
  wasHeld = held;
}, 500);

build();
