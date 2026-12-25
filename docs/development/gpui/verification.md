# 界面验证

本页说明界面改动与视觉行为的验证方式。当前真实窗口界面尚未接入，窗口探针已实现帧计时步骤，截图与像素对照待补。

## 验证方式

- 界面样式与布局改动：按根 `AGENTS.md` 的「验证范围与频率」，复用或生成开发构建核对受影响画面与相关探针步骤。
- 视觉核对只抓 Winds 自己的窗口，不截取整个桌面；截图脚本尚未实现。
- 视觉改动需要记录实际完成的验证与遗漏；没有运行探针时不得写成已核对。
- 性能与帧率：帧率门禁属于 L3 nightly；本地用 `tools/perf/perf-check.ps1` 按[测试分层](../testing.md) 执行。
- 离屏像素验证在 Windows 不可用，计划通过窗口探针截图对照。

## 当前可以做的验证

界面接入前，以下命令可验证占位宿主、骨架与探针工具：

- `cargo check --workspace`、`cargo test --workspace`。
- `cargo run -q -p winds` 应输出 `canvas=#010102`、`mode=dark`、`platform` 与模块数量。
- `node scripts/verify.mjs src-gpui/<改动文件>` 会运行 `cargo check -p winds`。
- `node tools/winds-probe/ui-smoke.mjs --help` 验证入口脚本与用法文本；带 `--steps` 时驱动隔离探针实例，需要带 `--perf-probe` 的构建（见[窗口探针](probe.md)）。

## 接入后的验证设施

- 窗口探针：截图、其他步骤类型与像素对照（见[窗口探针](probe.md)）。
- 测试实例隔离与控制（见[测试控制](test-controls.md)）。
- 自动检查与阈值纪律见[测试分层](../testing.md)与[性能测量](../performance.md)。
