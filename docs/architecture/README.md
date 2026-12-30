# 架构

本页概述 Winds 的分层、各目录职责与整体数据流。当前实现为骨架，各分页给出已经拍板的边界与仍需对应票确认的部分。

## 目录与职责

| 目录 | 职责 |
| --- | --- |
| `crates/winds-core` | 文件操作、分页枚举、过滤与排序、路径拼装、撤销语义 |
| `crates/winds-view-logic` | 选区、键盘、列定义、布局数学等纯逻辑，不依赖 GPUI |
| `crates/winds-app` | 用例编排与端口 trait（DirectoryPort、ShellPort、DialogPort、UpdatePort、SettingsStore） |
| `src-gpui` | 原生宿主、窗口、主题与界面，包名 `winds` |
| `resources` | 设计 tokens（`theme.json`）与资源 |
| `tools` | 窗口探针、性能夹具与开发工具；探针与 `perf-check.ps1` 占位，夹具生成器与 `dev/` 工具可用 |
| `scripts` | 零依赖 Node `.mjs` 胶水脚本 |
| `docs` | 面向人的文档，约束 AI 代理的规则在各级 `AGENTS.md` |

## 分层与边界

- 文件与路径归 `winds-core`：分页、过滤、排序与撤销语义在这里实现；路径只在该 crate 内用 `std::path::Path` / `PathBuf` 拼装，对外只接收逻辑标识与操作意图。
- 视图逻辑归 `winds-view-logic`：只做无副作用的纯计算，不依赖 GPUI 或文件系统，`cargo test -p winds-view-logic` 可脱离窗口直接运行。
- 编排与端口归 `winds-app`：用例编排依赖端口 trait，不直接调用系统或平台 API，副作用实现由宿主层提供。
- 宿主与界面归 `src-gpui`：只持可见窗口，不持有全量条目，不做过滤、排序、分页或路径拼接，监听只声明 `DirTarget`。
- 各 crate 顶层模块之间不新增依赖环，由 `node scripts/module-cycles.mjs` 检查。

## 目标数据流

用户操作经 `winds-app` 的用例与端口进入 `winds-core` 的文件操作与分页枚举。结果按页返回后，由 `winds-view-logic` 计算可见窗口与列布局，最后由 `src-gpui` 绘制。视图层不保存全量列表，避免一次性返回整目录或让全量条目进入视图内存。

## 卷内页面

- [技术栈](tech-stack.md)：语言、界面栈、脚本工具与依赖约束
- [winds-core](core.md)：核心层职责与五个主题分页
- [界面逻辑](view-logic.md)：纯逻辑层的职责边界
- [用例与端口](app.md)：用例编排与端口 trait
- [剪贴板格式](clipboard.md)：剪贴板载荷与归属边界
- [前端与界面](frontend.md)：GPUI 界面层模块划分
- [宿主](host.md)：窗口、平台适配与生命周期
- [平台边界](platform.md)：普通权限、平台调用与安全边界
- [非目标](out-of-scope.md)：明确不做或暂缓的能力

## 当前实现状态

上表列出的 crate、模块与占位文件均已建立，测试与命令见[开发指南](../development/README.md)。GPUI 版本已由 [ADR-0001](../adr/0001-tech-stack.md) 定版，尚未接入。
