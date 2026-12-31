# 用例与端口

本页说明 `crates/winds-app` 的用例编排职责，以及端口 trait 对副作用的隔离方式。

## 当前端口

`crates/winds-app/src/ports/` 提供下列端口 trait，各自携带独立错误枚举：

| 端口 | 用途 | 专属错误枚举 |
| --- | --- | --- |
| `DirectoryPort` | 目录分页枚举、地址栏文本解析与目录监视声明/注销 | `DirectoryError` |
| `OperationsPort` | 条目新建、重命名、删除与撤销、粘贴传输 | `OperationsPortError` |
| `ShellPort` | 外壳交互 | `ShellError` |
| `DialogPort` | 原生对话框 | `DialogError` |
| `UpdatePort` | 应用更新 | `UpdateError` |
| `SettingsStore` | 设置持久化 | `SettingsError` |

`DirectoryPort` 已提供分页枚举的异步 `list_page` 签名，同步的 `resolve_address`（接收地址栏原始输入并返回核心解析的 `AddressLocation`，失败包装为 `DirectoryError::Paths` 并映射脱敏 `MessageKey`）、`resolve_child_directory`（接收父目录逻辑目标与页内条目名，返回子目录的 `AddressLocation`，路径拼装留在核心侧），以及 `watch_directory` / `unwatch_directory`（把监视声明与注销路由给宿主适配器，默认实现不监视并把声明报为 `WatchError::Unavailable`）；监视能力接口与编排在 `winds-core::watch`，见[目录监视](core/watch.md)；`OperationsPort` 已提供粘贴传输的异步 `transfer` 签名（接收 `TransferRequest` 与 `CancelToken`，按条目粒度回调 `TransferProgress`，返回带 ADR-0004 `undoDegraded` 挂点的 `TransferOutcome`）、条目新建与重命名的 `create_entry` / `rename_entry`（返回带事务的变更结果）、删除的 `delete_entry`（接收 `DeleteRequest`，返回 `DeleteOutcome`）与撤销的 `undo_transaction`（回滚弹出的事务，返回 `UndoRecord`）；其余四个端口仍是空 trait 占位，方法签名随对应用例票补齐。新增端口属于架构变化，需要同步核对[编码规范](../coding-standards.md)的“架构红线”与对应 ADR。

## 边界

- 用例编排放在 `winds-app`，不直接调用系统或平台 API；副作用经端口 trait 由宿主实现。
- 文件操作与路径逻辑在 `winds-core`，纯视图逻辑在 `winds-view-logic`，不在本 crate 重复实现。
- 底层文件系统能力（占位判定、介质判定、回收站）不由端口承载，接口与语义在 `winds-core`，Windows 实现由宿主注入（见 [ADR-0009](../adr/0009-windows-fs-capability-ownership.md)）；端口只承载用例层编排的副作用。
- 每个端口自带错误枚举（`thiserror`），不跨端口复用，变体随对应用例票补齐；端口错误不携带路径，`UserFacingError` 只输出 `locales/` 键对应的脱敏摘要（脱敏红线见[编码规范](../coding-standards.md)）。
- 各 crate 顶层模块之间不新增依赖环，由 `node scripts/module-cycles.mjs` 检查。

## 导航与枚举用例

`usecases::directory_navigation::DirectoryNavigation` 编排目录导航、分页枚举与地址解析。用例以泛型参数接受 `DirectoryPort` 实现，由宿主注入具体类型。`DirectoryPort::list_page` 使用原生 AFIT 异步签名，接收 `PageRequest` 与 `CancelToken`，返回 `PageResponse` 或 `DirectoryError`；`DirectoryNavigation::resolve_address` 透传地址栏文本给端口解析，不切换当前导航目录，成功时返回 `AddressLocation`，失败时保持当前目标不变。

导航切换与取消语义：

- 调用 `navigate` 切换到新目录时，旧导航的 `CancelToken` 立即取消，新导航获得独立令牌；切换目标不同时经 `DirectoryPort::unwatch_directory` 注销上一目录的监视声明（导航离开即注销），重复导航到同一目录不注销当前监视。
- `watch` 为当前导航目标经端口声明监视并把合并后的送达转给注入的 `WatchSink`；没有活动导航时不调用端口。监视的去抖、合并与溢出降级语义见[目录监视](core/watch.md)的编排部分。
- 请求目标不是当前导航目录时，`load_page` 直接返回 `PageLoad::Cancelled`，不调用端口。
- 已取消导航的在途请求返回后，结果按 `PageLoad::Cancelled` 丢弃，不产出页面，也不上报旧导航的错误。
- 端口实现须在产出页面前检查 `CancelToken`；令牌已取消时返回 `DirectoryError::Cancelled`，不产出页面。用例层同时丢弃迟到页面。

## 异步模型与执行器边界

异步端口模型见 [ADR-0007](../adr/0007-async-port-model.md)：端口方法使用原生 async fn in trait（AFIT），用例泛型注入，`winds-app` 与 `winds-core` 不依赖异步运行时，`winds-core` 公开 API 保持同步。`winds-app` 的用例测试使用 `futures-lite::block_on` 驱动端口调用，测试替身与用例测试同文件定义。

宿主执行器与 Send 边界已按 GPUI 0.3.0 源码签名与 rustc 1.100.1 编译检查核实：

- `BackgroundExecutor::spawn` 要求 Future 与输出满足 `Send + 'static`；`App::spawn` 与 `ForegroundExecutor::spawn` 只要求 `'static`，不要求 `Send`。
- 原生 AFIT 无法在 trait 层声明返回的 Future 满足 `Send`，泛型用例 Future 不能依赖 `Send` 约束（rustc 编译检查报 E0277）。
- 用例 Future 在宿主主线程 executor 上驱动。`DirectoryPort` 的宿主实现在方法内部把同步的 `winds-core` 枚举调度到 `BackgroundExecutor::spawn`，跨后台边界只传递满足 `Send + 'static` 的 `PageRequest`、`PageResponse` 与 `CancelToken`。
- 当前宿主边界下端口 trait 不添加 `Send` 约束；若未来必须由后台 executor 驱动用例 Future，需要修订 ADR-0007。