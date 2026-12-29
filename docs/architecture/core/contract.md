# 数据契约

本页记录 `winds-core` 当前已经写入代码的公开类型与常量。

## 现有常量与类型

| 名称 | 位置 | 说明 |
| --- | --- | --- |
| `MAX_PAGE_SIZE` | `src/lib.rs` | 单页返回上限，当前为 500 |
| `EntryId` | `src/contract.rs` | 视图层传入的逻辑条目标识，不携带路径字符串 |
| `DirTarget` | `src/contract.rs` | 视图层声明的监听目标，只携带逻辑标识 |
| `MessageKey` | `src/diagnostics.rs` | 错误与汇总对应的 `locales/` 键，键位集合由双语文案校验 |
| `DiagnosticContext` | `src/diagnostics.rs` | 内部诊断上下文，保留操作名与路径，仅供本地诊断 |
| `UserFacingSummary` | `src/diagnostics.rs` | 跨视图边界的脱敏摘要，只携带 `MessageKey` |
| `UserFacingError` / `DiagnosedError` | `src/diagnostics.rs` | 错误到脱敏摘要与诊断上下文的契约 |
| `BatchOutcome` | `src/batch.rs` | 批处理的成功、跳过、失败清单及事务完成与撤销状态 |
| `PathsError` / `ListingError` / `OperationsError` / `UndoError` | 各同名模块 | 按模块自带的错误枚举，不跨模块复用 |

`paths`、`listing`、`operations` 与 `undo` 的错误枚举内部保留路径与操作名，`Debug` 输出可用于本地诊断；对外只经 `UserFacingSummary` 给出 `MessageKey`，由宿主查 `locales/` 渲染，不把路径或原始异常回传视图层。`BatchOutcome` 以逻辑标识记录条目，承载部分完成与撤销降级两种终态，字段语义见[撤销与事务语义](../../adr/0004-undo-semantics.md)。

## 待定项

- 文件操作结果结构与各模块错误变体的扩展随对应实现票确定。
- 分页请求与响应结构的字段名以对应实现票为准。
- 当前类型的序列化方式、跨层边界与命名在代码审阅中确认；本页只记录已存在的定义，不预写未实现 API。

## 验证

`cargo test -p winds-core` 覆盖 `MAX_PAGE_SIZE` 基线值、`DirTarget` 的标识携带行为、错误对象 `Debug` 含路径与用户可见输出不含路径、键位在双语文案中的完整性，以及批处理部分完成与撤销降级语义。
