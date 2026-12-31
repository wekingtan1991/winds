# tools/ 工具约定

## 现在有什么

- `winds-probe/`：窗口探针。入口 `winds-probe/ui-smoke.mjs --steps <步骤文件>`，当前支持 `frame-timing` 步骤（合成列表帧计时，隔离标识、窗口不抢焦点、超时结束、清理标识目录）、`experience` 步骤（真实列表帧计时与冷启动 / 切换 / 补页墙钟，判据另接受 `pageFill`）、`product-window` 步骤（真实产品窗口生命周期，不参与 `--criterion`）与 `behavior` 步骤（模拟输入、可选 `fixture` 先导航进夹具目录、状态断言含 `page.sort`、`page.listWindow`、`page.selection`、`page.editing`、`page.menu` 与 `page.inlineEdit`、仅含 Winds 窗口的截图、按缩放档位分档的基线像素对照与多次运行稳定性，不参与 `--criterion`）。步骤文件示例在 `winds-probe/steps/`，基线在 `winds-probe/baselines/`；说明见 `winds-probe/README.md`。
- `perf/`：`new-fixture.ps1` 确定性生成 typical-500 稀疏文件夹具、临时超规模的 arch 档（后者豁免规模上限、用完清理）与四档边界家族（boundary-reserved / boundary-deep / boundary-unicode / boundary-content，保留名、深嵌套长路径、Unicode 边界与真实文本内容，固定计划，供走查与探针，不用于判据测量）；`perf-check.ps1` 串起夹具、构建、探针与判定，`-Layer experience|regression|arch` 选层，experience 层跑真实列表探针且 `-Criterion` 接受三帧判据加 `pageFill`，regression 层跑合成探针且只接受三帧判据；`frame-timing.mjs` 重判已有 trace；`regression.mjs` 管回归层滚动基线（generate / check / reset / judge，基线在 `%LOCALAPPDATA%\Winds\perf-baselines`，不进仓库）。判定逻辑与层阈值常量单点定义在 `scripts/lib/perf-judge.mjs` 与 `scripts/lib/frame-timing.mjs`（补页尾 200 ms），改阈值须先改 ADR-0006。
- `dev/`：`clean-temp.ps1` 清理 `.scratch/` 下除 README 与 `dev-hold` 暂停标记外的一次性产物；支持 `-DryRun`。

## 约束

- PowerShell 脚本只用 ASCII：PS 5.1 对无 BOM 的 .ps1 按 ANSI 读取，中文会乱码；由 `node scripts/ps1-ascii.mjs` 机器检查，`verify.mjs` 已映射 `.ps1` 改动。
- Node 工具为零依赖 `.mjs`；新增依赖属 T1。
- 帧计时判据口径以 ADR-0001、ADR-0006 为准；`perf-check.ps1` 的 `-Criterion` 必选；`frame-timing.mjs` 与 `ui-smoke.mjs` 的 `--criterion` 给总判定必须显式传入，不设默认，省略时 `frame-timing.mjs` 只打印各 trace 报告并以退出码 2 结束、不给总判定；接受 `frameWork`、`drawDuration`、`dirtyToPresent`，体验层另接受 `pageFill`（补页尾预算 200 ms，取值记录见 ADR-0006）；`presentInterval` 仅作观测，作为判据传入时 `perf-check.ps1` 以退出码 2 拒绝。
- 探针运行会短暂显示不抢焦点的窗口（合成探针默认 3 次约 45 s，真实列表探针约 2 分钟）；测量前确认桌面空闲，运行中不要操作桌面，避免窗口变为活动窗口导致该次测量无效。
- 工具输出不写进用户桌面路径；夹具只放 `%LOCALAPPDATA%\Winds\perf-fixtures`，trace 与 summary 放 `.scratch/perf-runs/`。
- 界面核对与桌面礼仪规则见根 `AGENTS.md` 与 `src-gpui/AGENTS.md`。
