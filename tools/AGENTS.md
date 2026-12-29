# tools/ 工具约定

## 现在有什么

- `winds-probe/`：窗口探针。入口 `winds-probe/ui-smoke.mjs --steps <步骤文件>`，当前支持 `frame-timing` 步骤（隔离标识、窗口不抢焦点、超时结束、清理标识目录）、`product-window` 步骤（真实产品窗口生命周期，不参与 `--criterion`）与 `behavior` 步骤（模拟输入、状态断言、仅含 Winds 窗口的截图、按缩放档位分档的基线像素对照与多次运行稳定性，不参与 `--criterion`）。步骤文件示例在 `winds-probe/steps/`，基线在 `winds-probe/baselines/`；说明见 `winds-probe/README.md`。
- `perf/`：`new-fixture.ps1` 确定性生成 typical-500 稀疏文件夹具与临时超规模的 arch 档（后者豁免规模上限、用完清理）；`perf-check.ps1` 串起夹具、构建、探针与判定，`-Layer experience|regression|arch` 选层，experience 与 regression 层 `-Criterion` 必选且只接受三判据；`frame-timing.mjs` 重判已有 trace；`regression.mjs` 管回归层滚动基线（generate / check / reset / judge，基线在 `%LOCALAPPDATA%\Winds\perf-baselines`，不进仓库）。判定逻辑与层阈值常量单点定义在 `scripts/lib/perf-judge.mjs`，改阈值须先改 ADR-0006。
- `dev/`：`clean-temp.ps1` 清理 `.scratch/` 下除 README 与 `dev-hold` 暂停标记外的一次性产物；支持 `-DryRun`。

## 约束

- PowerShell 脚本只用 ASCII：PS 5.1 对无 BOM 的 .ps1 按 ANSI 读取，中文会乱码；由 `node scripts/ps1-ascii.mjs` 机器检查，`verify.mjs` 已映射 `.ps1` 改动。
- Node 工具为零依赖 `.mjs`；新增依赖属 T1。
- 帧计时判据口径以 ADR-0001、ADR-0006 为准；`perf-check.ps1` 的 `-Criterion` 必选；`frame-timing.mjs` 与 `ui-smoke.mjs` 的 `--criterion` 给总判定必须显式传入，不设默认，省略时 `frame-timing.mjs` 只打印各 trace 报告并以退出码 2 结束、不给总判定；只接受 `frameWork`、`drawDuration`、`dirtyToPresent`；`presentInterval` 仅作观测，作为判据传入时 `perf-check.ps1` 以退出码 2 拒绝。
- 探针运行会短暂显示不抢焦点的窗口（默认 3 次约 45 s）；测量前确认桌面空闲，运行中不要操作桌面，避免窗口变为活动窗口导致该次测量无效。
- 工具输出不写进用户桌面路径；夹具只放 `%LOCALAPPDATA%\Winds\perf-fixtures`，trace 与 summary 放 `.scratch/perf-runs/`。
- 界面核对与桌面礼仪规则见根 `AGENTS.md` 与 `src-gpui/AGENTS.md`。
