# 前端与界面

本页说明 `src-gpui` 的界面层职责与模块划分。包名为 `winds`，GPUI 依赖已按 ADR-0001 接入，主题、表格动画与帧计时探针已落地，真实窗口宿主仍待后续票。

## 模块

| 模块 | 当前状态 | 计划职责 |
| --- | --- | --- |
| `src/main.rs` | 读取主题信息，并提供 `--perf-probe` 探针入口 | 宿主启动入口与窗口生命周期 |
| `src/frontend/theme.rs` | 读取 `theme.json`，含调色板与字体解析及测试 | 主题加载与 Palette 缓存，唯一允许 `rgb(` 的文件 |
| `src/frontend/regions.rs` | 占位 | Region 缓存视图 |
| `src/frontend/tables/` | 已实现表格渲染与动画 | 文件列表（`uniform_list` + delegate） |
| `src/frontend/pages/` | 占位 | 页面视图 |
| `src/frontend/dialogs/` | 占位 | 对话框 |
| `src/frontend/menus/` | 占位 | 右键菜单与菜单 |
| `src/frontend/test_control/` | 已实现探针参数、时间线、帧事件记录与 trace 序列化 | 测试控制钩子与隔离实例 |
| `src/platform/` | 占位 | 平台适配 |

## 边界

- 视图层只持可见窗口，不持有全量条目，不做过滤、排序、分页或路径拼接。
- 新纯逻辑放在 `winds-view-logic` 或 `winds-core`，不要堆在前端。
- 界面文案只从 `locales/` 读取，不硬编码在界面代码中。

## 当前实现

`cargo check -p winds` 与 `cargo run -q -p winds` 可运行宿主骨架；GPUI 依赖已接入，主题、表格动画与帧计时探针已落地，真实窗口宿主与其余界面模块仍为占位。
