# 窗口探针

本页说明 Winds 窗口探针的用法、当前能力与接入约束。探针入口是 `tools/winds-probe/ui-smoke.mjs`，当前支持 `frame-timing` 与 `product-window` 步骤，截图与像素对照尚未实现。

## 当前实现

- `node tools/winds-probe/ui-smoke.mjs --steps <步骤文件>` 读取 JSON steps，为每一步生成 `winds-test-<名称>-<随机>` 隔离标识，逐个启动实例并判定结果。
- `frame-timing` 步骤拉起 `winds --perf-probe`，按时间线采集 GPUI 帧事件并写出 trace；步骤字段、trace 字段与判定口径见[帧跟踪](../performance/frame-trace.md)。
- `product-window` 步骤驱动真实产品窗口（不带 `--perf-probe`）：检查隔离实例打开窗口并正常退出、同标识二次启动被单实例锁拦截、不同标识实例并存、正常退出后应用本体已删除标识目录；不产出 trace，不参与 `--criterion` 判定，总判定为 `PASS` 或 `FAIL`。步骤字段见 `tools/winds-probe/README.md`。
- 探针默认以隐藏方式启动、窗口以 `focus:false` 显示，不抢焦点；隔离实例正常退出时由应用本体删除 `%APPDATA%\Winds\instances\<标识>` 与 `%LOCALAPPDATA%\Winds\instances\<标识>`，驱动在 `finally` 中保留清理作为实例被强杀时的兜底。实例超时未退出时由驱动强制结束；`runN.json`、`summary.json` 与判定表写入输出目录，默认 `.scratch/perf-runs/<UTC 时间戳>-<id>`。

## 计划职责

- 截图与像素对照：捕获 Winds 自己的窗口画面，支持改动前后对照；尚未实现。
- 行为步骤：在步骤文件中接入应用侧输入动作、界面状态断言与截图对照；尚未实现，实现前不在文档中写字段名。

## 接入约束

- 只查看 Winds 自己的窗口，不截取整个桌面或做桌面录制；测试实例使用隔离标识、隐藏启动并避免抢焦点。
- 测试实例正常退出时由应用本体清理其标识在 `%APPDATA%\Winds\instances\` 与 `%LOCALAPPDATA%\Winds\instances\` 下的目录；被强杀的实例由驱动 `finally` 兜底清理。
- 步骤字段 `active: true` 透传 `--probe-active` 使窗口成为活动窗口；按 ADR-0006 属 `MEASURE-FAIL`，只用于停顿来源复测与观测，不作门禁判定（见[已知问题与撞灯留痕](../../known-issues.md)）。
- 测试控制与标识规则见[测试控制](test-controls.md)；界面与宿主接入前提见 [GPUI 开发](../gpui.md) 与 [ADR-0001](../../adr/0001-tech-stack.md)。
