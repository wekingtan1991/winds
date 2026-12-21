# 宿主

本页说明 Winds 原生宿主层的职责边界与当前状态。宿主位于 `src-gpui`，负责平台集成与窗口生命周期。

## 计划职责

- 窗口与单实例控制。
- 应用内快捷键注册与托盘等平台集成（不提供全局系统快捷键，见[快捷键](../design/hotkey.md)；具体范围随功能实现票拍板）。
- 将平台副作用通过 `winds-app` 的端口接口提供给用例层。
- 启动、退出与更新检查的宿主侧接线。

## 边界

- 平台相关代码放在 `src/platform/`，不混入 `winds-core` 与 `winds-view-logic`。
- 宿主负责实现 `ShellPort`、`DialogPort`、`UpdatePort`、`SettingsStore` 的适配，不把平台 API 暴露给视图层与纯逻辑层。
- 当前骨架的宿主只输出主题信息；窗口、单实例与快捷键尚未实现。

## 参考

- [ADR-0001](../adr/0001-tech-stack.md) 说明技术栈与 GPUI 接入条件。
- 环境与构建命令见[开发指南](../development/README.md)。
