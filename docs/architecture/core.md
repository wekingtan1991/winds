# winds-core

本页说明 `crates/winds-core` 的职责、边界与主题划分。`winds-core` 是文件操作与路径处理的权威来源。

## 职责

`winds-core` 负责以下范围：

- 文件操作：新建、重命名、复制、剪切、粘贴、删除与回收站。
- 分页枚举与过滤、排序、排序键快照。
- 路径拼装、规范化、扩展名、盘符、UNC 与占位文件判定。
- 撤销语义与 Transaction 的回滚边界。
- 对外的逻辑标识契约：`EntryId`、`DirTarget` 与分页上限。

## 边界

- 路径只在 `winds-core` 内拼装；视图层只传逻辑标识与操作意图，不传路径字符串。
- 不依赖 GPUI、窗口或界面类型；`cargo test -p winds-core` 可脱离窗口直接运行。
- 文件系统相关测试使用真实临时目录；路径逻辑必须有 Windows 真实路径测试，含 UNC 与中文路径。
- 单页返回上限是 `MAX_PAGE_SIZE`（500）；禁止新增一次性返回整目录的 API。

## 主题页面

- [分页与文件列表](core/listing.md)：单页上限、枚举、排序口径、快照生命周期与分组投影。
- [目录监视](core/watch.md)：后端归属、`DirTarget` 解析、去抖合并、溢出降级与刷新联动。
- [文件操作](core/operations.md)：文件操作与安全约束。
- [撤销语义](core/undo.md)：Transaction、Undo Scope 与默认深度。
- [路径与标识](core/paths.md)：逻辑标识、路径拼装与边界。
- [数据契约](core/contract.md)：当前已定义的类型与常数。

## 当前实现

`crates/winds-core` 已有 `MAX_PAGE_SIZE`、`contract.rs` 的分页契约与 `EntryId` 签发体系（含 `FileEntry`、`EntryRow`、游标与虚拟根标识）、`diagnostics` 的诊断上下文与脱敏摘要、`batch` 的跳过并汇总结构、`paths` 的路径引擎与地址栏输入解析/位置描述（`parse_address_text`、`describe_location`、`resolve_address`）及占位语义接口位、`listing` 的真实目录枚举与排序键快照（含刷新重枚举与 NTFS 文件身份探测）、`watch` 的目录监视能力接口与去抖合并/溢出降级/刷新联动编排、`undo` 的撤销事务引擎（`Transaction`、`UndoScope`、按条目回滚与冲突恢复名，回收站经能力接口注入），以及 `listing`、`watch`、`operations`、`undo` 各自的 `thiserror` 错误枚举；文件操作与过滤执行逻辑按对应实现补齐。
