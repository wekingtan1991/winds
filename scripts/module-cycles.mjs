#!/usr/bin/env node
// Detects top-level module dependency cycles inside each Rust crate. Zero dependencies.
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const repoRoot = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');

function findModules(crateRoot) {
  const modules = new Map();
  for (const name of ['lib.rs', 'main.rs']) {
    const rootFile = path.join(crateRoot, 'src', name);
    if (!fs.existsSync(rootFile)) continue;
    const text = fs.readFileSync(rootFile, 'utf8');
    const re = /^\s*(?:pub(?:\([^)]*\))?\s+)?mod\s+([A-Za-z_][A-Za-z0-9_]*)\s*;/gm;
    for (const match of text.matchAll(re)) {
      const modName = match[1];
      const single = path.join(crateRoot, 'src', `${modName}.rs`);
      const dir = path.join(crateRoot, 'src', modName);
      if (fs.existsSync(single)) modules.set(modName, single);
      else if (fs.existsSync(path.join(dir, 'mod.rs'))) modules.set(modName, dir);
      else modules.set(modName, single);
    }
  }
  return modules;
}

function collectRsFiles(entry) {
  if (!fs.existsSync(entry)) return [];
  const stat = fs.statSync(entry);
  if (stat.isFile()) return [entry];
  const result = [];
  for (const item of fs.readdirSync(entry, { withFileTypes: true })) {
    const full = path.join(entry, item.name);
    if (item.isDirectory()) result.push(...collectRsFiles(full));
    else if (item.name.endsWith('.rs')) result.push(full);
  }
  return result;
}

function edgesFor(entry, moduleNames) {
  const edges = new Set();
  for (const file of collectRsFiles(entry)) {
    const text = fs.readFileSync(file, 'utf8');
    for (const match of text.matchAll(/\bcrate::([A-Za-z_][A-Za-z0-9_]*)/g)) {
      if (moduleNames.has(match[1])) edges.add(match[1]);
    }
  }
  return edges;
}

function findCycle(modules, graph) {
  const state = new Map();
  const stack = [];
  let cycle = null;

  function visit(name) {
    if (cycle) return;
    const status = state.get(name) ?? 0;
    if (status === 1) {
      const index = stack.indexOf(name);
      cycle = [...stack.slice(index), name];
      return;
    }
    if (status === 2) return;
    state.set(name, 1);
    stack.push(name);
    for (const next of graph.get(name) ?? []) visit(next);
    stack.pop();
    state.set(name, 2);
  }

  for (const name of modules.keys()) visit(name);
  return cycle;
}

function discoverCrates() {
  const crates = [];
  const cratesDir = path.join(repoRoot, 'crates');
  if (fs.existsSync(cratesDir)) {
    for (const name of fs.readdirSync(cratesDir).sort()) {
      const dir = path.join(cratesDir, name);
      if (fs.existsSync(path.join(dir, 'Cargo.toml'))) {
        crates.push({ label: `crates/${name}`, root: dir });
      }
    }
  }
  const hostDir = path.join(repoRoot, 'src-gpui');
  if (fs.existsSync(path.join(hostDir, 'Cargo.toml'))) {
    crates.push({ label: 'src-gpui', root: hostDir });
  }
  return crates;
}

let failed = false;
for (const crate of discoverCrates()) {
  const modules = findModules(crate.root);
  const graph = new Map();
  for (const [name, entry] of modules) graph.set(name, edgesFor(entry, modules));
  const cycle = findCycle(modules, graph);
  if (cycle) {
    console.error(`[module-cycles] cycle in ${crate.label}: ${cycle.join(' -> ')}`);
    failed = true;
  } else {
    console.log(`[module-cycles] ${crate.label}: ok (${modules.size} top-level modules)`);
  }
}

if (failed) process.exit(1);
