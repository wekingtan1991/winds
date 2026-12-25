# 帧跟踪

本页说明 Winds 帧计时 trace 的判定口径、字段与已有 trace 的重判命令；判定引擎在 `scripts/lib/frame-timing.mjs`，口径定义以 ADR-0006 为准。

## 帧计时口径

四种口径按起点到终点定义如下：

| 口径 | 起点到终点 | 说明 |
| --- | --- | --- |
| `frameWork` | 帧信号与首次失效较晚者 → 平台提交开始 | 验收口径；GPUI 原生帧工作耗时，不含系统唤醒抖动 |
| `drawDuration` | `Window::draw` 开始 → 结束 | 只在绘制内，不含提交 |
| `dirtyToPresent` | 首次失效 → 平台提交结束 | 一次改动让用户等待的时间 |
| `presentInterval` | 上一次提交结束 → 本次提交结束 | 呈现间隔，含系统唤醒与 vsync 相位抖动，只作观测 |

判定规则如下：

- 刷新周期在静止标定阶段用相邻提交结束之差标定；静止样本少于 60 帧、丢帧占比超过 5%、超出合理刷新范围或与平台报告相差超过 10% 时标定不可信，按 60 Hz（16,666,667 ns）兜底并在结果中记录原因。
- 场景阶段只统计预热与标定之后的时间线；`frameWork`、`drawDuration`、`dirtyToPresent` 的 p95 ≤ 标定周期 + 1 ms 记为通过，样本少于 30 个或有效性检查失败记为 `MEASURE-FAIL`，连续 3 次通过记为 `PASS`；`presentInterval` 只作观测，不产出判据。
- 窗口在场景期间不可见或变为活动窗口时该次测量无效。
- 帧信号与首次失效取较晚者作为帧工作起点；缺少对应时间戳的帧不参与该口径。

## trace 字段

trace 是 JSON 文件，`kind` 为 `winds-frame-timing`、`format` 为 1，时间戳均为自探针启动起的纳秒数。

| 字段 | 内容 |
| --- | --- |
| `testId` | 隔离测试标识 |
| `build` | 构建信息，当前记录 `debugAssertions` |
| `fixture` | 夹具 profile、条目数与目录数 |
| `window` | 窗口尺寸、缩放、行高与列表高度 |
| `tokens` | 字体名与 `motion.fast`、`motion.base`、`motion.enter` 毫秒值 |
| `scenario` | 场景动画参数与启用列表 |
| `environment` | 平台刷新间隔、减弱动态、电源模式与热状态 |
| `timeline` | 预热、标定、场景三段的纳秒时长 |
| `draws` | 每次绘制的起止、首次失效、帧信号、失效次数与阶段耗时 |
| `presents` | 每次平台提交的起止 |
| `samples` | 每次渲染时的窗口可见与活动状态 |

`draws[].phasesNs` 依次为请求布局、预绘制与绘制的纳秒耗时。

## 探针与步骤文件

`winds --perf-probe` 是探针入口，以 `WINDS_TEST_ID=winds-test-<名称>` 隔离实例，按时间线运行并自动退出：

- 预热 1 s，绘制但丢弃；静止标定 2.5 s，画面不动；场景 10 s，渲染 typical-500 列表并驱动滚动、选中、行进入淡入与状态条脉冲。
- 窗口以 `focus:false` 与不节流的帧间隔选项打开，显示但不抢焦点；trace 经临时文件原子写入 `--trace-out`。
- 直接运行时参数为 `--fixture <manifest.json> --trace-out <trace.json> [--warmup-ms N] [--calibration-ms N] [--scenario-ms N] [--width N] [--height N]`；`--calibration-ms` 至少 500，`--scenario-ms` 至少 1000，窗口默认 1200×800。
- `--probe-active` 对应步骤字段 `active: true`，使窗口成为活动窗口；按 ADR-0006 该会话判为 `MEASURE-FAIL`，只用于停顿来源复测与观测（见[已知问题与撞灯留痕](../../known-issues.md)）。

`tools/winds-probe/ui-smoke.mjs` 读取步骤文件，为每一步生成隔离标识、逐个启动实例并清理 `%APPDATA%\Winds\instances\<标识>` 与 `%LOCALAPPDATA%\Winds\instances\<标识>`。`frame-timing` 步骤的格式如下：

```json
{
  "version": 1,
  "steps": [
    {
      "type": "frame-timing",
      "id": "perf-check",
      "fixture": "typical-500",
      "runs": 3,
      "warmupMs": 1000,
      "calibrationMs": 2500,
      "scenarioMs": 10000,
      "width": 1200,
      "height": 800,
      "outDir": ".scratch/perf-runs/example"
    }
  ]
}
```

`id` 与 `fixture` 由小写字母、数字和连字符组成，`runs` 最多 10；`warmupMs`、`calibrationMs`、`scenarioMs`、`width`、`height` 可省略并使用默认值；`outDir` 省略时输出到 `.scratch/perf-runs/<UTC 时间戳>-<id>`。每个 run 写出 `runN.json`，步骤结束后写出 `summary.json`。

## 命令

本地性能检查串起夹具、构建、三次探针与判定：

```powershell
powershell.exe -NoProfile -ExecutionPolicy Bypass -File tools/perf/perf-check.ps1 -Criterion frameWork
```

`-Criterion` 必选，只接受 `frameWork`、`drawDuration`、`dirtyToPresent` 三个判据；`presentInterval` 仅作观测，传入会被拒绝（退出码 2）。其余可选参数为 `-Scenario typical-500`、`-Runs 3`、`-BuildProfile dev|quick|release`、`-SkipBuild`、`-SkipFixture` 与 `-Json`。默认探针每次显示窗口约 14 s，连续 3 次约 45 s。

重判已有 trace 或重跑步骤文件：

```bash
node tools/perf/frame-timing.mjs <trace.json> [...] [--criterion <name>] [--runs N] [--json]
node tools/winds-probe/ui-smoke.mjs --steps <步骤文件> --criterion frameWork
```

`frame-timing.mjs` 的 `--criterion` 必须显式传入，取 `frameWork`、`drawDuration`、`dirtyToPresent` 之一；`presentInterval` 只作观测，不接受为总判据。不带 `--criterion` 时只打印各口径 p95 与判定并以退出码 2 结束；`--runs` 指定连续判定所需次数（默认 3），`--json` 输出结构化结果；退出码 0 为 `PASS`、1 为 `FAIL`、2 为 `MEASURE-FAIL` 或 `INCOMPLETE`、3 为用法错误。`ui-smoke.mjs` 的其他选项见[探针 README](../../../tools/winds-probe/README.md)，判定引擎在 `scripts/lib/frame-timing.mjs`，自检在 `scripts/selftest.mjs`。
