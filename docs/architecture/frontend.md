# 前端与界面

本页说明 `src-gpui` 的界面层职责与模块划分。包名为 `winds`，GPUI 依赖已按 ADR-0001 接入，主题、表格动画、帧计时探针、产品窗口宿主、单窗格三区骨架、分页列表与地址栏导航已落地，其余界面模块仍待实现。

## 模块

| 模块 | 当前状态 | 计划职责 |
| --- | --- | --- |
| `src/main.rs` | 产品窗口默认入口，并提供 `--perf-probe` 探针入口 | 宿主启动入口 |
| `src/host.rs` | 已实现产品窗口生命周期、启动参数解析与单实例拦截退出 | 宿主编排与窗口生命周期 |
| `src/directory_port.rs` | 已实现 `DirectoryPort` 到 `winds-core` 分页枚举引擎与地址解析的适配 | 宿主侧目录枚举端口实现 |
| `src/frontend/theme.rs` | 读取 `theme.json`，含调色板与字体解析、数值范围校验及测试 | 主题加载与 Palette 缓存，唯一允许 `rgb(` 的文件 |
| `src/frontend/i18n.rs` | 读取 `locales/<locale>/ui.json`，含缺失键回退、占位符解析及测试 | 界面文案装载与格式化 |
| `src/frontend/regions.rs` | 已实现单窗格三区区域渲染（地址/面包屑与输入编辑态、列表区、状态栏）与列表状态文案 | 区域视图与缓存 |
| `src/frontend/keys.rs` | 已实现 GPUI 按键到 `KeyChord` / 命令意图的转换，使用 `winds-view-logic` 默认键表 | 宿主按键转换与页面命令分发 |
| `src/frontend/tables/` | 已实现基于 `winds-core` 条目行的虚拟化列表、探针动画与空/加载/失败态 | 文件列表（`uniform_list` + delegate） |
| `src/frontend/pages/` | 已实现产品窗口根页面 `ProductPage`（经 `winds-app` 导航用例翻页、解析地址栏输入并维护导航历史栈） | 页面视图 |
| `src/frontend/dialogs/` | 已实现永久删除强确认对话框基座与覆盖冲突对话框（组件库 `Dialog` 自绘壳，决定回调回传页面；冲突对话框只返回意图，接入粘贴流程的接线在对应票完成） | 对话框 |
| `src/frontend/menus/` | 已实现自绘上下文菜单基座（组件库 `PopupMenu`，按选区生成命令） | 右键菜单与菜单 |
| `src/frontend/test_control/` | 已实现探针参数、时间线、帧事件记录、trace 序列化、隔离实例模拟输入动作、窗口截图与状态快照 | 测试控制钩子与隔离实例 |
| `src/platform/` | 已实现数据目录布局、Windows 单实例锁、实例准备（`instance.rs`）与目录监视后端（`watch.rs`） | 平台适配（叶子模块，不依赖 `frontend` 或 `host`） |

## 边界

- 视图层只持可见窗口，不持有全量条目，不做过滤、排序、分页或路径拼接。
- 新纯逻辑放在 `winds-view-logic` 或 `winds-core`，不要堆在前端。
- 界面文案只从 `locales/` 读取，不硬编码在界面代码中。
- 顶层模块依赖保持单向：`host` 可依赖 `frontend` 与 `platform`，`frontend` 不反向依赖 `host`，`platform` 不依赖 `frontend` 或 `host`；模块内部引用用 `self::` / `super::` 相对路径，避免文本扫描形成自环。

## 当前实现

`cargo check -p winds` 与 `cargo run -q -p winds` 可运行产品窗口宿主；GPUI 依赖已接入，主题、文案装载、表格动画、帧计时探针、单实例锁、数据目录布局、单窗格三区骨架、分页列表与地址栏导航已落地。真实实例启动时在用户目录中经 `winds-app` 导航用例打开一页真实目录，隔离实例在其隔离暂存目录中打开；视口内只保留至多一页条目，滚动到未加载区间再请求下一页。地址栏支持面包屑展示、Ctrl+L 编辑、Enter 提交经核心解析的地址、Escape 取消，以及 Alt+Left/Right/Up 历史与父目录导航；窗口标题与各区域文案取自 `locales/`，其余界面模块仍为占位。
