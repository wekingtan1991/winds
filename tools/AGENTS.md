# tools/ 工具约定

## 现在有什么

- `winds-probe/`：窗口探针。入口 `winds-probe/ui-smoke.mjs --steps <步骤文件>`，当前支持 `frame-timing` 步骤（隔离标识、窗口不抢焦点、超时结束、清理标识目录）；截图与像素对照尚未实现。说明见 `winds-probe/README.md`。
- `perf/`：`new-fixture.ps1` 已实现 typical-500 确定性稀疏夹具生成（500 项、75 目录，支持 `-Count`、`-DryRun`、`-Force`、`-Remove`）；`perf-check.ps1`（本地性能检查）仍是占位脚本；另有 `frame-timing.mjs`（已有 trace 的四口径判定命令行）。
- `dev/`：`clean-temp.ps1` 清理 `.scratch/` 下除 README 与 `dev-hold` 暂停标记外的一次性产物；支持 `-DryRun`。

## 约束

- PowerShell 脚本只用 ASCII：PS 5.1 对无 BOM 的 .ps1 按 ANSI 读取，中文会乱码；由 `node scripts/ps1-ascii.mjs` 机器检查，`verify.mjs` 已映射 `.ps1` 改动。
- Node 工具为零依赖 `.mjs`；新增依赖属 T1。
- `perf-check.ps1` 仍是骨架占位：没有实现前不要把它当真实门禁运行，或引用为已测结果；`new-fixture.ps1` 已实现夹具生成，`ui-smoke.mjs` 已实现 `frame-timing` 步骤。
- 帧计时判据口径以 ADR-0001、ADR-0006 为准；`frame-timing.mjs` 与 `ui-smoke.mjs` 的 `--criterion` 必须显式传入，不设默认，只接受 `frameWork`、`drawDuration`、`dirtyToPresent`，`presentInterval` 仅作观测。
- 探针运行会短暂显示不抢焦点的窗口（默认 3 次约 45 s）；测量前确认桌面空闲，运行中不要操作桌面，避免窗口变为活动窗口导致该次测量无效。
- 工具输出不写进用户桌面路径；夹具只放 `%LOCALAPPDATA%\Winds\perf-fixtures`，trace 与 summary 放 `.scratch/perf-runs/`。
- 界面核对与桌面礼仪规则见根 `AGENTS.md` 与 `src-gpui/AGENTS.md`。
