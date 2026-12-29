# 前端与界面

本页说明 `src-gpui` 的界面层职责与模块划分。包名为 `winds`，GPUI 依赖已按 ADR-0001 接入，主题、表格动画、帧计时探针、产品窗口宿主与单窗格三区骨架已落地，其余界面模块仍待实现。

## 模块

| 模块 | 当前状态 | 计划职责 |
| --- | --- | --- |
| `src/main.rs` | 产品窗口默认入口，并提供 `--perf-probe` 探针入口 | 宿主启动入口 |
| `src/host.rs` | 已实现实例准备、产品窗口生命周期与单实例拦截 | 宿主编排与窗口生命周期 |
| `src/frontend/theme.rs` | 读取 `theme.json`，含调色板与字体解析及测试 | 主题加载与 Palette 缓存，唯一允许 `rgb(` 的文件 |
| `src/frontend/i18n.rs` | 读取 `locales/<locale>/ui.json`，含缺失键回退、占位符解析及测试 | 界面文案装载与格式化 |
| `src/frontend/regions.rs` | 已实现单窗格三区区域渲染（地址/面包屑区、列表区、状态栏） | 区域视图与缓存 |
| `src/frontend/tables/` | 已实现表格渲染与动画 | 文件列表（`uniform_list` + delegate） |
| `src/frontend/pages/` | 已实现产品窗口根页面 `ProductPage`（单窗格三区骨架） | 页面视图 |
| `src/frontend/dialogs/` | 占位 | 对话框 |
| `src/frontend/menus/` | 占位 | 右键菜单与菜单 |
| `src/frontend/test_control/` | 已实现探针参数、时间线、帧事件记录、trace 序列化、隔离实例模拟输入动作、窗口截图与状态快照 | 测试控制钩子与隔离实例 |
| `src/platform/` | 已实现数据目录布局与 Windows 单实例锁 | 平台适配 |

## 边界

- 视图层只持可见窗口，不持有全量条目，不做过滤、排序、分页或路径拼接。
- 新纯逻辑放在 `winds-view-logic` 或 `winds-core`，不要堆在前端。
- 界面文案只从 `locales/` 读取，不硬编码在界面代码中。

## 当前实现

`cargo check -p winds` 与 `cargo run -q -p winds` 可运行产品窗口宿主；GPUI 依赖已接入，主题、文案装载、表格动画、帧计时探针、单实例锁、数据目录布局与单窗格三区骨架已落地，窗口标题与三区文案取自 `locales/`，其余界面模块仍为占位。
