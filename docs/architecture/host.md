# 宿主

本页说明 Winds 原生宿主层的职责边界与当前状态。宿主位于 `src-gpui`，负责平台集成与窗口生命周期。

## 计划职责

- 窗口与单实例控制。
- 应用内快捷键注册与托盘等平台集成（不提供全局系统快捷键，见[快捷键](../design/hotkey.md)；具体范围随功能实现票拍板）。
- 将平台副作用通过 `winds-app` 的端口接口提供给用例层，并实现 `winds-core` 定义的文件系统能力接口（占位判定、介质判定、回收站等），启动时注入核心层。
- 启动、退出与更新检查的宿主侧接线。

## 边界

- 平台相关代码放在 `src/platform/`，不混入 `winds-core` 与 `winds-view-logic`；Windows 专属文件系统能力的接口在 `winds-core`，实现由宿主在 `src/platform/` 提供并注入（见 [ADR-0009](../adr/0009-windows-fs-capability-ownership.md)）。
- 宿主负责实现 `ShellPort`、`DialogPort`、`UpdatePort`、`SettingsStore` 的适配，不把平台 API 暴露给视图层与纯逻辑层。

## 当前实现

- 启动准备：实例进入与目录准备位于 `src/platform/instance.rs`（`enter_instance`、`product_start`、`product_start_directory` 等），解析数据目录（真实实例直接使用 `%LOCALAPPDATA%\Winds` 与 `%APPDATA%\Winds`，隔离实例使用其下的 `instances\<测试标识>`），获取单实例锁后创建保留目录；隔离实例启动前清空同标识残留目录，正常退出时由应用本体删除这两个标识目录。`host` 与 `frontend::test_control` 均单向依赖 `platform`。
- 单实例：Windows 会话内命名互斥量；不带测试标识的实例与已安装版共用 `Local\Winds.SingleInstance`，带测试标识的实例使用独立锁，可与其他实例并存；二次启动被锁拦截后直接退出。
- 窗口生命周期：普通启动打开产品窗口并聚焦，关闭最后一个窗口即退出；隔离实例默认不抢焦点，`--probe-active` 可使其成为活动窗口供观测，`--probe-exit-ms` 仅限隔离实例用于驱动正常退出路径，`--test-actions` 仅限隔离实例读取模拟键鼠动作文件并在执行完成后正常退出，`--test-screenshot` 与 `--test-state` 仅限隔离实例在执行动作后写出窗口截图 PNG 与状态 JSON 再正常退出。
- 窗口约束：产品窗口默认 1440×900 逻辑像素、最小 860×560 逻辑像素，沿用系统原生标题栏；根页面 `frontend/pages` 的 `ProductPage` 渲染单窗格三区骨架，数值见[窗口与主题](../design/window.md)。
- 目录监视：产品宿主启动时创建 `winds_core::watch::DirectoryWatch` 并经 `EngineDirectoryPort::with_watch` 注入，平台后端由 `src/platform/watch.rs` 的 `ReadDirectoryChangesW` 实现提供（非 Windows 构建返回不可用）；未注入监视的端口适配器（如体验探针）把声明报为 `Unavailable` 按保守策略降级。监视链路与去抖/溢出口径见[目录监视](core/watch.md)。
- 快捷键、托盘与端口适配尚未实现；隔离实例的标识、清理与输入控制规则见[测试控制](../development/gpui/test-controls.md)。占位判定、介质判定与回收站能力接口的 Windows 实现尚未落地，归属见 [ADR-0009](../adr/0009-windows-fs-capability-ownership.md)。

## 参考

- [ADR-0001](../adr/0001-tech-stack.md) 说明技术栈与 GPUI 接入条件。
- [ADR-0009](../adr/0009-windows-fs-capability-ownership.md) 说明 Windows 专属文件系统能力的接口归属与宿主注入方式。
- 环境与构建命令见[开发指南](../development/README.md)。
