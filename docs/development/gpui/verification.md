# 界面验证

本页说明界面改动与视觉行为的验证方式。产品窗口宿主底座与单窗格三区骨架已接入；窗口探针已实现 `frame-timing`、`product-window` 与 `behavior` 步骤，支持窗口截图、状态断言与按缩放档位分档的像素对照。

## 验证方式

- 界面样式与布局改动：按根 `AGENTS.md` 的「验证范围与频率」，复用或生成开发构建核对受影响画面与相关探针步骤。
- 视觉核对只抓 Winds 自己的窗口，不截取整个桌面；`behavior` 步骤通过 `--test-screenshot` 经 `Window::render_to_image` 回读窗口渲染目标，并同时写状态快照。
- 改动前后对照：先运行步骤文件确认当前状态，或对受影响的 `behavior` 步骤用 `--update-baseline` 录制新基线，再复跑确认 `PASS`；像素失败时查看输出目录的 `runN.diff.png`（红点为差异像素）。
- 多 DPI 档位核对：基线文件按窗口 `window.scaleFactor` 附加 `@<scale>x` 后缀分档保存；每个目标缩放档位首次运行需 `--update-baseline` 录制本档基线，再核对同档位截图 `PASS`。不修改系统缩放设置。
- 视觉改动需要记录实际完成的验证与遗漏；没有运行探针时不得写成已核对。
- 性能与帧率：帧率判据的判定与硬门禁在本地固定环境执行，本地用 `tools/perf/perf-check.ps1` 按[测试分层](../testing.md) 执行；nightly 只宽松采数，不判红。
- headless 交互测试不读像素；像素验证走真窗口探针的窗口截图，不用 headless 截图。

## 当前可以做的验证

以下命令可验证产品窗口宿主、单窗格三区骨架与探针工具：

- `cargo check --workspace`、`cargo test --workspace`。
- `cargo run -p winds` 应打开 1440×900 产品窗口并显示单窗格三区（地址/面包屑区、列表区、状态栏，普通启动会聚焦窗口，验证时先确认桌面空闲）；隔离实例验证见窗口探针。
- `node scripts/verify.mjs src-gpui/<改动文件>` 会运行 `node scripts/module-cycles.mjs` 与 `cargo check -p winds`。
- `node tools/winds-probe/ui-smoke.mjs --steps tools/winds-probe/steps/product-skeleton.json`：运行骨架窗口的 `product-window` 与 `behavior` 步骤，核对状态断言、基线与两次运行稳定性；当前基线为 1.25 缩放档位，其他档位先加 `--update-baseline` 录制。
- `node tools/winds-probe/ui-smoke.mjs --steps tools/winds-probe/steps/column-sort.json`：运行列头排序的 9 个 `behavior` 步骤，核对三态循环、四列字段映射、指示状态与无障碍标签、清除回落默认排序与切目录保留排序；需先用 `tools/perf/new-fixture.ps1 -Profile typical-500` 生成 `typical-500` 夹具。
- `node tools/winds-probe/ui-smoke.mjs --help` 验证入口脚本与用法文本；`frame-timing` 需带 `--perf-probe` 的构建（见[窗口探针](probe.md)）。

## 接入后的验证设施

- 场景步骤文件随各功能场景的界面落地后登记（见[验证场景](../performance/scenarios.md)）。
- 测试实例隔离与控制（见[测试控制](test-controls.md)）。
- 自动检查与阈值纪律见[测试分层](../testing.md)与[性能测量](../performance.md)。
