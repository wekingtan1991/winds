# GPUI 开发

本页说明 `src-gpui` 的模块结构、平台边界、GPUI 接入前提与验证方式。GPUI 依赖已按 ADR-0001 接入，定版版本与 spike 结论见 ADR-0001。

## 当前结构

`src-gpui` 的包名是 `winds`，入口为 `src/main.rs`。主题、表格动画、帧计时探针、产品窗口宿主底座、单窗格三区骨架、分页列表、地址栏导航与行选区/键盘导航已落地，其余界面模块随实现票完成。

| 路径 | 当前状态 | 计划职责 |
| --- | --- | --- |
| `src/main.rs` | 产品窗口默认入口，并提供 `--perf-probe` 探针入口 | 宿主启动入口 |
| `src/host.rs` | 已实现产品窗口生命周期、参数解析与单实例拦截退出 | 宿主编排与窗口生命周期 |
| `src/directory_port.rs` | 已实现基于 `winds-core` 分页枚举引擎与地址解析的后台目录端口 | 宿主侧目录枚举端口实现 |
| `src/frontend/theme.rs` | 读取 `resources/theme.json`，含调色板与字体解析、数值范围校验及测试 | 主题加载与 Palette 缓存；唯一允许 `rgb(` 的文件 |
| src/frontend/i18n.rs | 已实现文案装载、缺失键回退 zh-CN 与占位符格式化 | 多语言文案装载与格式化 |
| `src/frontend/regions.rs` | 已实现单窗格三区区域渲染、地址栏/面包屑与编辑态、可点击排序列头（指示箭头与无障碍标签）及列表状态文案 | 区域视图与缓存 |
| `src/frontend/keys.rs` | 已实现 GPUI 按键到 `KeyChord` / 命令意图转换、修饰键归一与 Shift 导航键解析，复用默认键表 | 宿主按键转换与分发 |
| `src/frontend/tables/` | 已实现基于 `winds-core` 条目行的虚拟化列表、行点击与主题色选区高亮、探针动画与时间/大小格式化 | 文件列表（`uniform_list` + delegate） |
| `src/frontend/pages/` | 已实现产品窗口根页面 `ProductPage`（经 `winds-app` 用例分页加载、地址栏解析与导航历史，持有 `SortController`、`SelectionModel` 与键盘导航焦点） | 页面视图 |
| `src/frontend/dialogs/`、`menus/` | 占位 | 对话框与菜单 |
| `src/frontend/test_control/` | 已实现探针参数、时间线、帧事件记录、trace 序列化、隔离实例模拟输入动作、窗口截图与状态快照 | 测试控制钩子 |
| `src/platform/` | 已实现数据目录布局、隔离目录清理、实例准备（`instance.rs`）与 Windows 单实例锁 | 平台适配与系统集成（叶子模块，不依赖 `frontend` 或 `host`） |

## 平台边界

- 视图层只持可见窗口，不持有全量条目，不做过滤、排序、分页或路径拼接。
- 不依赖 GPUI 的纯逻辑放在 `winds-view-logic` 或 `winds-core`；界面层只消费它们的输出。
- 副作用经 `winds-app` 的端口 trait 进入宿主实现，不把平台 API 暴露给视图层与纯逻辑层。
- 设计 tokens 的唯一真相源是 `resources/theme.json`；除 `frontend/theme.rs` 外不允许出现 `rgb(`。

## 接入前提

- [ADR-0001](../adr/0001-tech-stack.md) 记录技术栈定版版本、接入时的工具链要求与 spike 结论；文档不重复写死版本号。
- 引入外部依赖前需要用户逐项拍板（T1），并按 ADR-0001 精确锁版，禁止 `^` / `~`。
- 起步不 vendor；只有被上游缺陷阻断时才按[第三方代码与补丁](gpui/vendor.md)处理。

## 测试与验证

- 界面行为测试使用 gpui-kit 的 headless 测试（`#[gpui_kit::test]`，Windows 已实证可用），最小用例在 `src-gpui/src/frontend/tests.rs`，列头排序与快照游标衔接用例在 `src-gpui/src/frontend/sort_tests.rs`，选区、键盘导航与分页衔接用例在 `src-gpui/src/frontend/selection_tests.rs`；能力边界与限制见测试分层页的测试金字塔一节。headless 平台不读像素，视觉回归走窗口探针的 `behavior` 步骤（真实窗口截图回读、状态断言与像素对照）与[窗口探针](gpui/probe.md)。
- 产品窗口宿主与单窗格三区骨架已接入，数据目录布局、隔离实例入口与帧计时探针步骤文件的说明见 `docs/development/gpui/`。
- 分层与命令见[测试分层](testing.md)，按改动选择验证范围见根 `AGENTS.md`。
