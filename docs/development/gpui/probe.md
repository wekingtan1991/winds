# 窗口探针

本页说明 Winds 窗口探针的用法、当前能力与接入约束。探针入口是 `tools/winds-probe/ui-smoke.mjs`，当前支持 `frame-timing`、`experience`、`product-window` 与 `behavior` 步骤。

## 当前实现

- `node tools/winds-probe/ui-smoke.mjs --steps <步骤文件>` 读取 JSON steps，为每一步生成 `winds-test-<名称>-<随机>` 隔离标识，逐个启动实例并判定结果。
- `frame-timing` 步骤拉起 `winds --perf-probe`，按时间线采集 GPUI 帧事件并写出 trace；步骤字段、trace 字段与判定口径见[帧跟踪](../performance/frame-trace.md)。
- `experience` 步骤拉起 `winds --perf-experience`，驱动真实 `ProductPage`：静止标定、真实分页列表正弦滚动与 3 次地址栏目录切换，trace 同时含帧计时与冷启动 / 切换 / 补页墙钟样本；参与 `--criterion` 判定，另接受 `pageFill` 判据，口径见帧跟踪页。
- `product-window` 步骤驱动真实产品窗口（不带 `--perf-probe`）：检查隔离实例打开窗口并正常退出、同标识二次启动被单实例锁拦截、不同标识实例并存、正常退出后应用本体已删除标识目录；不产出 trace，不参与 `--criterion` 判定，总判定为 `PASS` 或 `FAIL`。步骤字段见 `tools/winds-probe/README.md`。
- `behavior` 步骤以隔离标识启动真实产品窗口，可选传入模拟输入动作（`--test-actions`），截取 Winds 自身窗口画面（`--test-screenshot`，经 `Window::render_to_image` 回读窗口渲染目标，不截取桌面）并读取状态快照（`--test-state`）。判定含进程退出、状态文件、`expect` 子集断言、截图可读、基线像素对照与多次运行稳定性；输出目录写 `actions.json`、`runN.png`、`runN.state.json`、`summary.json`，像素失败另写 `runN.diff.png`。步骤字段见 `tools/winds-probe/README.md`，状态字段见[测试控制](test-controls.md)。
- 退出码沿用现有约定：0 PASS，1 FAIL，2 MEASURE-FAIL 或 INCOMPLETE（缺当前档位基线、实例未写出截图或状态、探针 trace 缺失等），3 用法或步骤错误。`behavior` 的总判定不参与 `--criterion`。
- 仓库内示例场景步骤文件为 `tools/winds-probe/steps/product-skeleton.json`（`product-window` 与三步 `behavior` 共四步：骨架交互、Ctrl+L 进入地址编辑态与非法输入错误展示；三个 `behavior` 各带 1.25 缩放档位基线，文件为 `tools/winds-probe/baselines/skeleton-window@1.25x.png`、`address-editing@1.25x.png` 与 `address-bar@1.25x.png`）。列头排序的 `behavior` 步骤集在 `tools/winds-probe/steps/column-sort.json`（9 步，使用 `fixture: "typical-500"` 自动导航到夹具目录后点击四个列头，断言 `page.sort` 与 `page.listWindow` 状态，不带像素基线；夹具缺失时判 `INCOMPLETE`）。文件列表选区与键盘导航的 `behavior` 步骤集在 `tools/winds-probe/steps/list-selection.json`（7 步，同夹具，断言 `page.selection`、`page.editing` 与 `page.listWindow.start`，不带像素基线）。上下文菜单的 `behavior` 步骤集在 `tools/winds-probe/steps/context-menu.json`（9 步，同夹具，末步不依赖夹具，断言 `page.menu` 的打开态、目标类别、按五类目标与介质分级派生的命令族、置灰项与最近执行命令，含 Shift+右键变体，不带像素基线）；内联改名与新建的 `behavior` 步骤集在 `tools/winds-probe/steps/entry-edit.json`（3 步，同夹具，断言 `page.inlineEdit` 的激活态、错误文案与最近提交类型，不带像素基线；夹具可重复跑，新建文件夹步骤会向夹具追加「新建文件夹」及其后缀，断言与名称无关故幂等）；永久删除强确认的 `behavior` 步骤集在 `tools/winds-probe/steps/delete-confirm.json`（3 步，同夹具，前两步以 Shift+Delete 打开强确认门，断言 `page.confirm` 的打开态、危险主按钮文案含数量与 Escape 取消返回 deny，均不带像素基线；第三步以 Delete 删除首个条目并 Ctrl+Z 撤销还原，断言 `page.delete.last` 与 `page.undo`，删除经回收站、撤销后夹具恢复原样，不带像素基线；确认后永久删除的 allow 路径由无头测试覆盖，不在共享夹具上真实永久删除）；覆盖冲突对话框的 `behavior` 步骤集在 `tools/winds-probe/steps/conflict-dialog.json`（3 步，不依赖夹具，以 `open-conflict` 动作在固定样例冲突上打开对话框，断言可撤销冲突的打开态、差异徽标与主按钮文案、不可撤销批量冲突的危险主按钮与取消后续任务文案，以及 Escape 取消返回 cancel，均不带像素基线；对话框只产生决策、不传输文件，各按钮的决定路径由无头测试覆盖）。操作汇总状态的 `behavior` 步骤集在 `tools/winds-probe/steps/error-summary.json`（2 步，同夹具，删除列表第二行条目触发操作失败，断言 `page.summary` 的槽位、严重级别、失败项与告知框打开态，以及告知框 Escape 关闭后槽位与提醒卡保留，均不带像素基线；两步各会移除夹具中的一个空目录，必要时用 `tools/perf/new-fixture.ps1 -Force` 重建夹具）。
- 探针默认以隐藏方式启动、窗口以 `focus:false` 显示，不抢焦点；隔离实例正常退出时由应用本体删除 `%APPDATA%\Winds\instances\<标识>` 与 `%LOCALAPPDATA%\Winds\instances\<标识>`，驱动在 `finally` 中保留清理作为实例被强杀时的兜底。实例超时未退出时由驱动强制结束；`runN.json`、`runN.png`、`runN.state.json`、`summary.json` 与判定表写入输出目录，默认 `.scratch/perf-runs/<UTC 时间戳>-<id>`。

## 判定与稳定态

- 稳定态：应用在窗口打开后与每批动作后刷新并同步画出一帧，再让出事件循环等待下一次平台帧回调（上限 60 ms）后截图，不依赖固定等待时长。同一窗口同一版本连续两次独立运行截图的像素须一致；默认容差为单通道 0、差异像素 0，可由步骤 `tolerance` 与 `maxDiffPixels` 放宽。
- 像素对照：逐像素比较 RGBA 通道，图像尺寸不同直接 FAIL；失败时写 `runN.diff.png`，红点为差异像素。基线由步骤 `baseline` 指定，实际读取文件按窗口 `window.scaleFactor` 附加 `@<scale>x` 后缀（如 `@1.25x`）。
- 多 DPI：不同缩放档位各用各的基线文件；缺当前档位基线判 INCOMPLETE（退出码 2），在目标档位运行 `--update-baseline` 录制该档基线后再比对，不改系统缩放设置。界面视觉改动后用 `--update-baseline` 更新基线并核对 `runN.diff.png`。
- 状态断言：步骤 `expect` 按对象子集匹配状态快照，数组与标量须完全相等；不匹配给出 `path: expected ..., got ...` 的失败项。

## 接入约束

- 只查看 Winds 自己的窗口，不截取整个桌面或做桌面录制；测试实例使用隔离标识、隐藏启动并避免抢焦点。
- 截图与状态钩子不调用系统抓屏 API；截图来自窗口自己的渲染目标回读，仅存在于隔离测试模式。
- 测试实例正常退出时由应用本体清理其标识在 `%APPDATA%\Winds\instances\` 与 `%LOCALAPPDATA%\Winds\instances\` 下的目录；被强杀的实例由驱动 `finally` 兜底清理。
- 步骤字段 `active: true` 透传 `--probe-active` 使窗口成为活动窗口；按 ADR-0006 属 `MEASURE-FAIL`，只用于停顿来源复测与观测，不作门禁判定（见[已知问题与撞灯留痕](../../known-issues.md)）。
- 测试控制与标识规则见[测试控制](test-controls.md)；界面与宿主接入前提见 [GPUI 开发](../gpui.md) 与 [ADR-0001](../../adr/0001-tech-stack.md)。