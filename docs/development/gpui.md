# GPUI 开发

本页说明 `src-gpui` 的模块结构、平台边界、GPUI 接入前提与验证方式。GPUI 依赖尚未引入，相关版本由 ADR-0001 的 spike 决定。

## 当前结构

`src-gpui` 的包名是 `winds`，入口为 `src/main.rs`。当前模块均为占位，实际接线随实现票完成。

| 路径 | 当前状态 | 计划职责 |
| --- | --- | --- |
| `src/main.rs` | 读取主题并打印 canvas、mode、platform 与模块数量 | 宿主启动入口 |
| `src/frontend/theme.rs` | 读取 `resources/theme.json`，带一个读取测试 | 主题加载与 Palette 缓存；唯一允许 `rgb(` 的文件 |
| `src/frontend/regions.rs` | 占位 | Region 缓存视图 |
| `src/frontend/tables/` | 占位 | 文件列表；计划使用 `uniform_list` + delegate |
| `src/frontend/pages/`、`dialogs/`、`menus/`、`test_control/` | 占位 | 页面、对话框、菜单与测试控制 |
| `src/platform/` | 占位 | 平台适配与系统集成 |

## 平台边界

- 视图层只持可见窗口，不持有全量条目，不做过滤、排序、分页或路径拼接。
- 不依赖 GPUI 的纯逻辑放在 `winds-view-logic` 或 `winds-core`；界面层只消费它们的输出。
- 副作用经 `winds-app` 的端口 trait 进入宿主实现，不把平台 API 暴露给视图层与纯逻辑层。
- 设计 tokens 的唯一真相源是 `resources/theme.json`；除 `frontend/theme.rs` 外不允许出现 `rgb(`。

## 接入前提

- [ADR-0001](../adr/0001-tech-stack.md) 规定技术栈与 spike 验收；GPUI 与 gpui-kit 的精确版本由 spike 确定，回填前不定稿，文档不重复写死版本号。
- 引入外部依赖前需要用户逐项拍板（T1），并按 ADR-0001 精确锁版，禁止 `^` / `~`。
- 起步不 vendor；只有被上游缺陷阻断时才按[第三方代码与补丁](gpui/vendor.md)处理。

## 测试与验证

- 界面行为测试计划使用 gpui-kit 的 headless 测试（Windows 可用）；离屏像素验证在 Windows 不可用，视觉回归走窗口探针。
- 当前没有可运行的界面、探针或步骤文件；测试与探针的占位说明见 `docs/development/gpui/`。
- 分层与命令见[测试分层](testing.md)，按改动选择验证范围见根 `AGENTS.md`。
