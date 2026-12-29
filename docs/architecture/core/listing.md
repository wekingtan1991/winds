# 分页与文件列表

本页说明 `winds-core` 的分页枚举、过滤与排序分工，以及视图层与核心层之间的数据边界。

## 分页

- 单次枚举最多返回 `MAX_PAGE_SIZE` 条，当前拍板值为 500。
- 枚举接口按页返回，禁止一次性返回整个目录；视图层只持可见窗口。
- 结构断言夹具允许超过 500 条（需要大于 `MAX_PAGE_SIZE` 才能证明过滤在后端完成），该项属于测试夹具豁免，不改变产品接口上限。

## 过滤与排序

- 过滤、排序与排序键快照都在 `winds-core` 完成；视图层不重做，也不得把过滤或排序逻辑搬到前端。
- 视图层声明过滤条件与排序意图，结果按页返回后再由 `winds-view-logic` 计算可见窗口。

## 当前实现

- 分页请求、响应、排序快照游标与 `RowKind` 行形态已写入 `crates/winds-core/src/contract.rs`，字段与标识语义见[数据契约](contract.md)。
- 单页上限由 `PageResponse::new` 与 `PageRequest::validate` 守住；接口形状断言锁定 `DirectoryEnumerator::list_page` 为唯一枚举入口，禁止一次性返回整目录的 API。
- 真实目录 IO 枚举、平台文件身份读取与过滤排序执行尚未落地，实现随对应票补齐。

## 相关规则

- 架构红线见根 `AGENTS.md` 与[编码规范](../../coding-standards.md)。
- 测试分层与夹具规模见[测试分层](../../development/testing.md)。
