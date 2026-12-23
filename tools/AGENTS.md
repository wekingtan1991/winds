# tools/ 工具约定

## 现在有什么

- `winds-probe/`：窗口探针（截图、JSON steps、帧计时、像素对照）。入口 `winds-probe/ui-smoke.mjs` 当前仅占位（目标接口 `--steps <步骤文件>`）；说明见 `winds-probe/README.md`。
- `perf/`：`new-fixture.ps1` 已实现 typical-500 确定性稀疏夹具生成（500 项、75 目录，支持 `-Count`、`-DryRun`、`-Force`、`-Remove`）；`perf-check.ps1`（本地性能检查）仍是占位脚本；另有 `frame-timing.mjs`（已有 trace 的四口径判定命令行）。
- `dev/`：`clean-temp.ps1` 清理 `.scratch/` 下除 README 与 `dev-hold` 暂停标记外的一次性产物；支持 `-DryRun`。

## 约束

- PowerShell 脚本只用 ASCII：PS 5.1 对无 BOM 的 .ps1 按 ANSI 读取，中文会乱码；由 `node scripts/ps1-ascii.mjs` 机器检查，`verify.mjs` 已映射 `.ps1` 改动。
- Node 工具为零依赖 `.mjs`；新增依赖属 T1。
- 窗口探针与性能检查脚本（`ui-smoke.mjs`、`perf-check.ps1`）现在是骨架占位：没有实现前不要把它们当真实门禁运行，或引用为已测结果；`new-fixture.ps1` 已实现夹具生成，可独立运行。
- 帧计时判据口径以 ADR-0001、ADR-0006 为准；`frame-timing.mjs` 的 `--criterion` 必须显式传入，不设默认。
- 工具输出不写进用户桌面路径；夹具只放 `%LOCALAPPDATA%\Winds\perf-fixtures`。
- 界面核对与桌面礼仪规则见根 `AGENTS.md` 与 `src-gpui/AGENTS.md`。
