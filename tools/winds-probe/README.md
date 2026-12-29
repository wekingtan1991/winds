# Winds Probe

窗口探针：通过 JSON steps 驱动隔离实例，当前支持 `frame-timing`（帧计时探针）与 `product-window`（真实产品窗口生命周期）步骤。窗口默认不抢焦点，trace 与 summary 写入输出目录；隔离实例正常退出时由应用本体清理测试标识目录，驱动在 `finally` 中兜底清理；截图与像素对照尚未实现。

用法：

```text
node tools/winds-probe/ui-smoke.mjs --steps <步骤文件> [--criterion <判据>] [--exe <路径>] [--profile dev|quick|release] [--dry-run] [--json]
```

`--criterion` 必须显式传入才能给出总判定，只接受 `frameWork`、`drawDuration`、`dirtyToPresent` 三个判据；`presentInterval` 仅作观测，传入会报错并以退出码 3 结束。不传 `--criterion` 时只打印各口径的 p95 与判定，不给总判定（退出码 2）。`--profile` 选择 cargo 构建 profile（默认 `dev`），`--exe` 直接指定探针程序，`--dry-run` 只打印步骤，`--json` 输出机器可读摘要。

步骤文件（JSON）：

```json
{
  "version": 1,
  "steps": [
    {
      "type": "frame-timing",
      "id": "frame-timing",
      "fixture": "typical-500",
      "runs": 3,
      "warmupMs": 1000,
      "calibrationMs": 2500,
      "scenarioMs": 10000,
      "width": 1200,
      "height": 800
    },
    {
      "type": "product-window",
      "id": "product-window",
      "holdMs": 2000
    }
  ]
}
```

- `type`：支持 `frame-timing` 与 `product-window`。
- `id`、`fixture`：小写字母、数字与连字符；`fixture` 为 `%LOCALAPPDATA%\Winds\perf-fixtures` 下的 profile 名，默认 `typical-500`，先用 `tools/perf/new-fixture.ps1` 生成。
- `runs`：连续运行次数，默认 3，最多 10。
- `warmupMs`、`calibrationMs`、`scenarioMs`、`width`、`height`：探针时间线与窗口尺寸，默认 1000 / 2500 / 10000 / 1200 / 800。
- `active`：布尔值，默认 `false`。为 `true` 时透传 `--probe-active`，使窗口成为活动窗口（`focus:true`）；按 ADR-0006，活动窗口会话属 `MEASURE-FAIL`，只用于停顿来源复测与观测，不作门禁判定，且复测前须确认桌面空闲。
- `holdMs`（仅 `product-window`）：产品窗口打开后保持到正常退出的毫秒数，默认 2000，范围 1–60000。
- `outDir`：trace 与 `summary.json` 的输出目录，相对路径按仓库根解析；省略时为 `.scratch/perf-runs/<UTC 时间戳>-<id>`。

`frame-timing` 的每个 run 以 `winds-test-<名称>-<随机>` 隔离标识启动 `winds --perf-probe`，默认窗口以 `focus:false` 显示而不抢焦点，不截取桌面；每次写出 `runN.json`，实例超时未退出会被强制结束。`product-window` 步骤不启动探针，而是驱动真实产品窗口：首个实例打开窗口并正常退出，同标识二次启动应收单实例锁拦截，另一个标识的实例应能打开自己的窗口，正常退出后应用本体已删除各自标识目录；四项结果均通过时判定 `PASS`，任一失败判定 `FAIL`，不参与 `--criterion`。步骤结束后（无论是否成功）驱动仍清理 `%APPDATA%\Winds\instances\<标识>` 与 `%LOCALAPPDATA%\Winds\instances\<标识>` 兜底，并写出 `summary.json`。

退出码：0 PASS，1 FAIL，2 MEASURE-FAIL 或 INCOMPLETE，3 用法或步骤错误。
