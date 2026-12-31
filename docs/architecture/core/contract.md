# 数据契约

本页记录 `winds-core` 已写入代码的公开类型、常量与标识语义，供视图层与宿主按契约对接。

## 现有常量与类型

| 名称 | 位置 | 说明 |
| --- | --- | --- |
| `MAX_PAGE_SIZE` | `src/lib.rs` | 单页返回上限，当前为 500 |
| `EntryId` | `src/contract.rs` | `winds-core` 签发的不透明逻辑标识，不携带路径字符串 |
| `EntryIdIssuer`、`FileIdentity` | `src/contract.rs` | 文件系统身份到 `EntryId` 的签发器与输入 |
| `EntryIdStability`、`EntryIdKind` | `src/contract.rs` | 跨刷新稳定性声明与签发命名空间 |
| `DirTarget` | `src/contract.rs` | 视图层声明的监听目标，只携带 `EntryId` |
| `VirtualRoot` | `src/contract.rs` | 此电脑、回收站与网络位置的确定性虚拟根标识 |
| `RootId`、`PlaceholderState` | `src/contract.rs` | 注册根逻辑标识与占位状态，`paths` 重导出 |
| `EntryName`、`EntryKind`、`EntryAttributes` | `src/contract.rs` | 条目显示名、种类与逻辑属性标志 |
| `FileEntry`、`RowKind`、`GroupHeader`、`EntryRow` | `src/contract.rs` | 条目元数据与分页行形态 |
| `SnapshotId`、`PageCursor` | `src/contract.rs` | 排序快照标识与索引区间游标 |
| `SortIntent`、`SortField`、`SortDirection`、`FilterIntent` | `src/contract.rs` | 排序与过滤意图，执行位置在 `winds-core` |
| `PageRequest`、`PageResponse`、`DirectoryEnumerator` | `src/contract.rs` | 分页请求、受上限约束的响应与唯一枚举契约 |
| `ListingEngine`、`RefreshReport`、`DEFAULT_SORT` | `src/listing.rs` | 真实目录枚举引擎、刷新摘要与默认排序意图 |
| `DirectoryWatch`、`WatchDelivery`、`EntryChange`、`WatchCause`、`WatchSink` | `src/watch.rs` | 目录监视编排、合并后送达结果与条目级差异 |
| `DirectoryWatchBackend`、`WatchSubscription`、`WatchNotification`、`WatchChange`、`WatchAction`、`WatchError` | `src/watch.rs` | 同步监视后端能力接口、原始通知与错误枚举 |
| `DEFAULT_DEBOUNCE` | `src/watch.rs` | 合并突发通知的静默窗口，当前为 120 ms |
| `MessageKey` | `src/diagnostics.rs` | 错误与汇总对应的 `locales/` 键，键位集合由双语文案校验 |
| `DiagnosticContext` | `src/diagnostics.rs` | 内部诊断上下文，保留操作名与路径，仅供本地诊断 |
| `UserFacingSummary` | `src/diagnostics.rs` | 跨视图边界的脱敏摘要，只携带 `MessageKey` |
| `UserFacingError` / `DiagnosedError` | `src/diagnostics.rs` | 错误到脱敏摘要与诊断上下文的契约 |
| `BatchOutcome` | `src/batch.rs` | 批处理的成功、跳过、失败清单及事务完成与撤销状态 |
| `UndoStep`、`Transaction`、`UndoOperation`、`TransactionCompletion`、`RecycleEntry` | `src/undo/transaction.rs` | 事务记录：操作类别、完成度与成功条目的回滚信息 |
| `UndoScope`、`UNDO_SCOPE_DEPTH`、`UndoContext`、`UndoOutcome`、`ConflictRename`、`UndoSkipped`、`RecordOutcome` | `src/undo/scope.rs` | 每窗口撤销栈、回滚上下文与脱敏的回滚结果 |
| `RecycleBin`、`NoReplaceRename`、`UndoStepBudget`、`OverwriteStaging` | `src/undo/scope.rs` | 宿主回收站与不替换移动能力接口、单步预算与覆盖暂存区的接口位 |
| `ConflictNameTemplate` | `src/undo/naming.rs` | 冲突恢复名的本地化格式模板 |
| `PathsError` / `ListingError` / `WatchError` / `OperationsError` / `UndoError` | 各同名模块 | 按模块自带的错误枚举，不跨模块复用 |

`paths`、`listing`、`watch`、`operations` 与 `undo` 的错误枚举内部保留路径与操作名，`Debug` 输出可用于本地诊断；对外只经 `UserFacingSummary` 给出 `MessageKey`，由宿主查 `locales/` 渲染，不把路径或原始异常回传视图层。`BatchOutcome` 以逻辑标识记录条目，承载部分完成与撤销降级两种终态，字段语义见[撤销与事务语义](../../adr/0004-undo-semantics.md)。`UndoOutcome` 中供视图层消费的只有逻辑标识、冲突改名的显示名与 `UndoSkipped::reason` 的 `MessageKey`；跳过条目在 `UndoSkipped` 内保留的领域错误（操作名、路径与错误源）仅用于本地诊断，不进入界面或日志；`UndoStep`、`Transaction`、`UndoSkipped` 与 `UndoOutcome` 的 `Debug` 输出已排除路径与回收站 token。回滚实现见[撤销语义](undo.md)。汇总结构的用户可见呈现（状态栏汇总项、可展开详情、重试与跳过及撤销降级明示）见[错误与跳过汇总](../../design/error-summary.md)。

## EntryId 签发与稳定性

`EntryId` 的字段私有，仅由 `winds-core` 签发。视图层只保存、比较与传递不透明句柄，不构造、不解析标识文本。`EntryId` 的 `Debug` 输出省略内部 token，避免标识内容进入日志。

签发遵循稳定优先。NTFS 下由 `EntryIdIssuer::issue_from_file_identity` 使用卷序列号与 128 位 FileId 签发，文件未被替换时跨页与跨刷新保持不变，与[选区模型](../../guide/selection.md)的刷新保持口径一致。非 NTFS 与网络路径没有持久文件身份，由 `issue_degraded` 按刷新代数签发，允许刷新时重签。

退化策略在 API 契约中显式声明：`PageResponse.id_stability` 取 `Stable`、`ReissuedOnRefresh` 或 `VirtualRoot`，调用方据此判断选区能否跨刷新沿用。`PathEngine::make_entry_id` 产出的路径派生标识标记为 `PathDerived`，仅用于核心内部路径往返解析，不作为分页条目的标识。

## 虚拟根节点标识

`VirtualRoot` 的 `ThisPc`、`RecycleBin` 与 `Network` 由 `winds-core` 以固定 token 签发，分别为 `virtual:this-pc`、`virtual:recycle-bin` 与 `virtual:network`。这些标识不依赖挂载顺序、绝对路径或会话状态，且与文件系统身份签发的标识命名空间隔离。

`Network` 属于契约预留，功能基线尚未启用网络位置。虚拟根标识的稳定性归类为 `VirtualRoot`，在会话内与跨刷新均确定。

## FileEntry 字段清单

`FileEntry` 记录条目的显示元数据，不含路径字符串。字段清单如下。

| 字段 | 类型 | 说明 |
| --- | --- | --- |
| `id` | `EntryId` | 核心签发的不透明标识 |
| `name` | `EntryName` | 单个显示名，拒绝分隔符与遍历段 |
| `kind` | `EntryKind` | 文件、目录或链接 |
| `size` | `Option<u64>` | 字节数，目录为 `None` |
| `modified` | `Option<SystemTime>` | 修改时间，无法获取时为 `None` |
| `attributes` | `EntryAttributes` | 只读、隐藏、系统、归档与重解析点标志 |
| `placeholder` | `PlaceholderState` | 本地、按需下载或未定 |

`EntryName::new` 拒绝空名、`.`、`..`、NUL 以及 Windows 文件名禁用字符，确保显示名不能变成路径片段。

## 分页请求与响应

`PageRequest` 携带 `DirTarget`、快照内起始索引 `start`、`page_size`、可选复用的 `SnapshotId`，以及排序与过滤意图的预留位。过滤、排序与排序键快照全部在 `winds-core` 执行；`FilterIntent` 首版仅含 `None`，新增变体不改动分页形状。

`PageCursor` 随响应下发 `snapshot`、`start`、`end`、`total` 与 `snapshot_valid`，以排序快照索引区间寻址，支持滚动任意跳转，并让调用方识别快照失效。行形态由 `RowKind` 与 `EntryRow` 抽象，区分数据行与组头行；首版只产数据行，分组视图接入时无需改动契约。

`PageResponse` 的字段私有，只能经 `PageResponse::new` 构造，构造函数拒绝超过 `MAX_PAGE_SIZE` 的行。`DirectoryEnumerator::list_page` 是唯一目录枚举入口，接口形状断言以函数指针锁定其签名，并以递归源码形状断言禁止返回整目录 `Vec` 的 API。类型级断言同时排除请求与游标中的路径字符串，并禁止逻辑类型实现 `AsRef<Path>`。

`ListingEngine` 是 `DirectoryEnumerator` 的真实实现，持有 `PathEngine` 与内部快照存储。快照新建、复用、排序重算、刷新与失效响应语义，以及排序与分组口径见[分页与文件列表](listing.md)。`DirectoryWatch` 消费注入的 `DirectoryWatchBackend`，按[目录监视](watch.md)的去抖合并与溢出降级口径产出 `WatchDelivery`。

## 待定项

- 文件操作结果结构与各模块错误变体的扩展随对应实现票确定。
- 虚拟根目录枚举、占位文件探测与介质判定的接口与语义在 `winds-core`，Windows 实现由宿主提供（见 [ADR-0009](../../adr/0009-windows-fs-capability-ownership.md)），随对应实现票落地。
- `FilterIntent` 的具体过滤变体随过滤能力票补充。
- 当前类型的序列化方式、跨层边界与命名在代码审阅中确认。

## 验证

`cargo test -p winds-core` 覆盖 `MAX_PAGE_SIZE` 基线值、分页入口形状与递归无全量返回 API 断言、单页上限构造约束、类型级路径排除、`EntryId` 签发稳定性与虚拟根确定性、目录项元数据、组头行预留、真实临时目录分页与排序、快照复用与排序重算、刷新保持标识、中文与 UNC 路径，以及错误对象诊断上下文与脱敏摘要的完整性。
