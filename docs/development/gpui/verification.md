# 界面验证

本页说明界面改动与视觉行为的验证方式。当前界面与探针均未实现，以下为已确定的验证范围与接入要求。

## 验证方式

- 界面样式与布局改动：按根 `AGENTS.md` 的「验证范围与频率」，复用或生成开发构建核对受影响画面与相关探针步骤。
- 视觉核对只抓 Winds 自己的窗口，不截取整个桌面；不使用尚未存在的截图脚本或步骤文件。
- 视觉改动需要记录实际完成的验证与遗漏；没有运行探针时不得写成已核对。
- 性能与帧率：帧率门禁属于 L3 nightly；本地验证按[测试分层](../testing.md) 执行。
- 离屏像素验证在 Windows 不可用，计划通过窗口探针截图对照。

## 当前可以做的验证

当前没有界面与探针，以下命令可验证占位宿主与骨架：

- `cargo check --workspace`、`cargo test --workspace`。
- `cargo run -q -p winds` 应输出 `canvas=#010102`、`mode=dark`、`platform` 与模块数量。
- `node scripts/verify.mjs src-gpui/<改动文件>` 会运行 `cargo check -p winds`。
- `node tools/winds-probe/ui-smoke.mjs --help` 只验证入口脚本存在与用法文本。

## 接入后的验证设施

- 窗口探针：截图、步骤文件、帧计时与像素对照（见[窗口探针](probe.md)）。
- 测试实例隔离与控制（见[测试控制](test-controls.md)）。
- 自动检查与阈值纪律见[测试分层](../testing.md)与[性能测量](../performance.md)。
