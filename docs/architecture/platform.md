# 平台边界

本页说明 Winds 的平台调用边界与权限范围。

## 权限与范围

- Winds 是普通权限的桌面文件管理器，不含管理员启动器、内核驱动或任何 Windows 服务。
- 文件访问遵循操作系统的用户权限与 ACL；跨权限操作的具体提示与拒绝路径待实现票拍板。
- 平台集成（窗口、快捷键、托盘、对话框）限定在 `src/platform/` 与宿主的端口实现中。

## 副作用隔离

- 文件系统与路径处理经 `winds-core`；平台副作用经 `winds-app` 的 `ShellPort`、`DialogPort`、`UpdatePort`、`SettingsStore` 走端口。Windows 专属文件系统能力（占位判定、介质判定、回收站）由 `winds-core` 定义接口、`src/platform/` 实现并注入核心层（见 [ADR-0009](../adr/0009-windows-fs-capability-ownership.md)）；目录监视沿用同一归属规则，后端位于 `src/platform/watch.rs`。
- 视图层与纯逻辑层不直接调用 Windows API，也不直接读写系统设置。

## 待定项

- 单实例锁、数据目录布局与实例准备（`instance.rs`：`enter_instance`、`Instance`、`EnterInstance`、`product_start`、`ProductStart`、`home_directory`、`product_start_directory`）已在 `src/platform/` 实现；目录监视的 `ReadDirectoryChangesW` 后端位于 `platform/watch.rs`，由宿主启动时注入。`platform` 作为叶子模块只依赖同模块内部项与 `winds-core` / 系统 API，不反向依赖 `frontend` 或 `host`。托盘与快捷键的具体范围随对应实现票拍板，当前没有实现。
