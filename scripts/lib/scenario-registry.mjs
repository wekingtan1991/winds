// Pure engine for the 22-scenario registry. Rules mirror
// docs/development/performance/scenarios.md「场景登记表」and the scenario
// list in docs/specs/feature-baseline.md「22 个场景基线」.
// Zero dependencies and no I/O: callers supply document text, Rust sources,
// and an existence resolver for registered probe step files.

export const EXPECTED_SCENARIOS = 22;
export const TEST_PREFIX = 'scenario_case_';
export const NO_STEP = '无';
export const STATUSES = new Set(['已实现', '未实现', '尚未实现']);
export const HEADERS = ['场景', '纯 Rust 测试名', '探针步骤文件', '承接票', '状态'];

const TEST_NAME_RE = /^scenario_case_[a-z0-9_]+$/;
const TICKET_RE = /^WND-\d+(?:\s*[,、]\s*WND-\d+)*$/;
const STEP_FILE_RE = /^[a-zA-Z0-9_./-]+\.json$/;
const AV_RE = /(?:audio|video|media|音视频)/i;
const RUST_TEST_RE =
  /^[ \t]*#\[(?:test|gpui_kit::test)\][ \t]*\r?\n[ \t]*(?:pub(?:\([^)]*\))?[ \t]+)?(?:async[ \t]+)?fn[ \t]+([A-Za-z_][A-Za-z0-9_]*)[ \t]*\(/gm;

function violation(line, message, file) {
  return { rule: 'scenario-registry', line, message, file };
}

function stripCode(cell) {
  const trimmed = cell.trim();
  const match = /^`([^`]+)`$/.exec(trimmed);
  return match ? match[1] : trimmed;
}

/** Parse the scenario list from the baseline section (single truth source). */
export function parseBaseline(text) {
  const lines = text.split(/\r?\n/);
  const heading = lines.findIndex((line) => /^##\s+22\s+个场景基线\s*$/.test(line.trim()));
  if (heading < 0) return { names: [], line: 1 };
  const bodyIndex = lines.findIndex((line, i) => i > heading && line.includes('/'));
  if (bodyIndex < 0) return { names: [], line: heading + 1 };
  const names = lines[bodyIndex]
    .replace(/[。.\s]+$/, '')
    .split('/')
    .map((name) => name.trim())
    .filter(Boolean);
  return { names, line: bodyIndex + 1 };
}

/** Parse the 5-column scenario registry table from a Markdown document. */
export function parseRegistry(text) {
  const lines = text.split(/\r?\n/);
  const header = lines.findIndex((line) => HEADERS.every((name) => line.includes(`| ${name} |`)));
  if (header < 0) return { headerLine: 0, rows: [] };
  const rows = [];
  for (let i = header + 2; i < lines.length; i += 1) {
    const line = lines[i].trim();
    if (!line.startsWith('|')) break;
    rows.push({ line: i + 1, cells: line.split('|').slice(1, -1).map(stripCode) });
  }
  return { headerLine: header + 1, rows };
}

/** Collect `#[test]` / `#[gpui_kit::test]` function names with positions. */
export function collectRustTests(text) {
  const found = [];
  for (const match of text.matchAll(RUST_TEST_RE)) {
    const line = text.slice(0, match.index).split(/\r?\n/).length;
    found.push({ name: match[1], line });
  }
  return found;
}

/**
 * Check structure completeness and both drift directions:
 * registered-but-missing and present-but-unregistered.
 * @param {{ registryText: string, baselineText: string,
 *           rustSources: Array<{ file: string, text: string }>,
 *           exists?: (rel: string) => boolean }} input
 */
export function checkRegistry({ registryText, baselineText, rustSources, exists = () => true }) {
  const violations = [];
  const baseline = parseBaseline(baselineText);
  const registry = parseRegistry(registryText);

  if (baseline.names.length !== EXPECTED_SCENARIOS) {
    violations.push(violation(baseline.line, `基线场景数应为 ${EXPECTED_SCENARIOS}，实际 ${baseline.names.length}`));
  }
  if (AV_RE.test(baseline.names.join(' '))) {
    violations.push(violation(baseline.line, '基线含已裁剪的音视频分支'));
  }
  if (registry.rows.length === 0) {
    violations.push(violation(registry.headerLine || 1, '缺少场景登记表'));
    return violations;
  }
  if (registry.rows.length !== EXPECTED_SCENARIOS) {
    violations.push(violation(registry.rows[0].line, `登记表行数应为 ${EXPECTED_SCENARIOS}，实际 ${registry.rows.length}`));
  }

  const allTests = new Map();
  for (const source of rustSources) {
    for (const found of collectRustTests(source.text)) {
      const existing = allTests.get(found.name);
      if (existing && existing.name.startsWith(TEST_PREFIX)) {
        violations.push(violation(found.line, `场景测试 ${found.name} 重复定义，首次见 ${existing.file}:${existing.line}`, source.file));
      } else {
        allTests.set(found.name, { file: source.file, line: found.line, name: found.name });
      }
    }
  }

  const registered = new Map();
  const seenScenarios = new Set();
  for (const row of registry.rows) {
    const [scenario, test, step, ticket, status] = row.cells;
    if (row.cells.length !== HEADERS.length) {
      violations.push(violation(row.line, `登记表列数应为 ${HEADERS.length}，实际 ${row.cells.length}`));
      continue;
    }

    if (AV_RE.test(scenario)) {
      violations.push(violation(row.line, `音视频场景不得进入登记表：${scenario}`));
    }
    if (seenScenarios.has(scenario)) {
      violations.push(violation(row.line, `场景重复登记：${scenario}`));
    }
    seenScenarios.add(scenario);

    if (!TEST_NAME_RE.test(test)) {
      violations.push(violation(row.line, `测试名不符合命名约定 scenario_case_<小写英文与数字>：${test || '空'}`));
    } else if (registered.has(test)) {
      violations.push(violation(row.line, `测试名重复登记：${test}`));
    } else {
      registered.set(test, { scenario, status, line: row.line });
    }

    if (step !== NO_STEP) {
      if (!STEP_FILE_RE.test(step) || step.includes('..')) {
        violations.push(violation(row.line, `探针步骤文件应为仓库内相对 .json 路径或“${NO_STEP}”：${step || '空'}`));
      } else if (!exists(step)) {
        violations.push(violation(row.line, `探针步骤文件不存在：${step}`));
      }
    }

    if (!TICKET_RE.test(ticket)) {
      violations.push(violation(row.line, `承接票号格式应为 WND-<数字>：${ticket || '空'}`));
    }
    if (!STATUSES.has(status)) {
      violations.push(violation(row.line, `状态应为 ${[...STATUSES].join(' / ')}：${status || '空'}`));
    }

    const found = allTests.get(test);
    if (status === '已实现' && !found) {
      violations.push(violation(row.line, `场景 ${scenario} 登记为已实现，但测试 ${test} 不存在`));
    } else if (status !== '已实现' && found) {
      violations.push(violation(row.line, `场景 ${scenario} 的测试 ${test} 已存在，但状态仍为${status}`));
    }
  }

  const max = Math.min(registry.rows.length, baseline.names.length);
  for (let i = 0; i < max; i += 1) {
    const row = registry.rows[i];
    if (row.cells.length === HEADERS.length && row.cells[0] !== baseline.names[i]) {
      violations.push(violation(row.line, `第 ${i + 1} 行场景应为 ${baseline.names[i]}，实际 ${row.cells[0]}`));
    }
  }
  for (const name of baseline.names) {
    if (!seenScenarios.has(name)) violations.push(violation(baseline.line, `基线场景未登记：${name}`));
  }
  for (const [name, entry] of allTests) {
    if (name.startsWith(TEST_PREFIX) && !registered.has(name)) {
      violations.push(violation(entry.line, `场景测试 ${name} 存在但未登记`, entry.file));
    }
  }
  return violations;
}
