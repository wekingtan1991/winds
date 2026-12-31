# 目录监视

本页说明目录监视的后端归属、`DirTarget` 解析、事件去抖合并、缓冲区溢出降级与刷新联动口径。

## 归属与接口

- **能力接口在 `winds-core`**：同步的 `DirectoryWatchBackend` 与 `WatchSubscription` 定义在 `winds_core::watch`，语义与 `PlaceholderProbe` 同模式（[ADR-0009](../../adr/0009-windows-fs-capability-ownership.md)）。后端只接收核心解析出的内部目录路径与原始通知回调，不接触逻辑标识或视图类型。
- **Windows 实现归宿主**：`src-gpui/src/platform/watch.rs` 用 `ReadDirectoryChangesW` 实现后端，宿主启动时注入；非 Windows 构建与未注入监视的端口按保守策略返回 `WatchError::Unavailable`。
- **声明与注销经用例端口**：`DirectoryPort::watch_directory` / `unwatch_directory` 是导航用例的副作用口，宿主适配器委托给 `DirectoryWatch`；接口形状与默认降级见[用例与端口](../app.md)。
- **`DirTarget` 只在 `winds-core` 解析**：`DirectoryWatch::declare` 复用快照条目索引与路径引擎把逻辑目标解析为内部绝对路径，再经 `extended_io_path` 转扩展长度形式交给后端；快照签发的条目 id 与路径派生 id 均可解析，解析失败返回 `WatchError::UnresolvedTarget` 且不改变已有声明。

## 生命周期

- **声明**：`DirectoryWatch::declare(target, sink)` 返回后后端已就绪，返回之后发生的变更不会漏掉；对同一目标重复声明会替换旧声明、停止旧订阅，旧声明已进入送达的批次在本次调用返回前完成。
- **注销**：`DirectoryWatch::release(target)` 停止后端订阅并置目标失效，排队中与迟到的通知一律丢弃；已交给 sink 的一次送达在注销返回前完成，返回后不再开始新的送达。`DirectoryNavigation::navigate` 切换到不同目录时对上一目标调用 `DirectoryPort::unwatch_directory`，离开即注销；重复导航到同一目录不注销当前监视。
- **sink 约束**：`WatchSink::deliver` 在后台线程执行；实现不得在同一目标上同步调用 `DirectoryWatch::release` / `declare`，需要反应时经自身事件循环派发。核心对送达线程重入 `release` 有防自锁保护，但不作为契约，调用方仍应异步派发。
- **当前目标声明**：`DirectoryNavigation::watch(sink)` 为活动导航目标声明监视；没有活动导航时不调用端口并返回成功。

## 去抖合并与送达

- 后端按批次投递原始通知 `WatchNotification::Changes(Vec<WatchChange>)` 或 `WatchNotification::Overflow`。
- `DirectoryWatch` 以静默窗口（`DEFAULT_DEBOUNCE` 为 120 ms）合并突发事件：窗口内的新通知顺延窗口，不产生提前送达；一次突发合并为一次 `WatchDelivery`，同一目标的刷新与送达串行执行。
- 合并后的条目级差异为 `EntryChange`：同名多次变化合并为一个净变化（先增后删抵消，先删后增记为更新）；`RenamedOldName` 与 `RenamedNewName` 成对合并为 `Renamed`，未配对的旧名降级为移除、未配对的新名降级为新增，同一窗口内先新建后改名记为新增新名；输出按名称字典序与固定种类次序排序，结果确定。
- 每次送达前调用 `ListingEngine::refresh(target)` 重枚举并替换活动快照，`WatchDelivery.refresh` 携带 `RefreshReport`（新增、移除、更新计数与新快照标识）；消费者以该快照标识分页即可读到刷新后的列表。`WatchCause` 区分普通变更（`Changes`）、缓冲溢出降级（`Overflow`）与后端终止的最终送达（`Stopped`）。

## 缓冲区溢出降级

- 后端缓冲区溢出时（`ReadDirectoryChangesW` 完成字节数为 0）投递 `WatchNotification::Overflow`，不当作空事件流丢弃。
- `DirectoryWatch` 收到溢出后在静默窗口到点执行与普通批次相同的刷新重枚举，送达 `cause` 为 `WatchCause::Overflow`：即使溢出期间丢失了具体事件，`RefreshReport` 与替换快照仍按 `EntryId` token 比较恢复丢失的增删更新。
- 溢出与已知变更同时存在时，已知的条目级差异保留在 `changes` 中，重枚举结果同样完整。

## 后端终止

- 后端在就绪之后遇到不可恢复的读失败时投递终态信号 `WatchNotification::Stopped`，与可恢复的缓冲溢出区分。
- `DirectoryWatch` 收到终止信号后置声明失效，并把最终降级重枚举交给核心自己的线程执行（后端 worker 立即返回，避免订阅回收等待后端线程时互相阻塞）。最终送达的 `cause` 为 `WatchCause::Stopped`：恢复订阅失效期间可能丢失的变更并告知消费者声明已失效。
- 声明失效后 `is_watching` 返回 `false` 并在查询时清理失效声明；注销或替换会取消尚未开始的最终送达并等待已开始的送达结束。需要继续监视时重新 `declare`。

## 当前实现

- 能力接口、编排与合并规则位于 `crates/winds-core/src/watch.rs`；集成测试 `crates/winds-core/tests/watch.rs` 用可控后端与真实临时目录覆盖去抖合并、刷新联动、溢出降级与注销生命周期。
- Windows 后端位于 `src-gpui/src/platform/watch.rs`：每个声明的目录由一个后台线程执行 overlapped `ReadDirectoryChangesW` 非递归监视，停止时以 `CancelIoEx` 唤醒并回收线程；解析 `FILE_NOTIFY_INFORMATION` 记录时跳过无法表示或非法的名字。后端就绪后遇到读失败时投递 `WatchNotification::Stopped`，由核心做最后一次降级重枚举并清除失效声明，不静默丢事件。场景测试 `scenario_case_watch_merges_events_and_unregisters_on_leave` 用真实临时目录与真实后端覆盖增删改名合并送达与离开注销。
- 宿主 `src-gpui/src/host.rs` 启动时创建 `DirectoryWatch` 并经 `EngineDirectoryPort::with_watch` 注入；`EngineDirectoryPort::new` 不注入监视，声明返回 `Unavailable`。未注入监视的端口与未带监视的测试适配器沿用同一保守降级。
- 视图层消费送达并重新请求页面的联动随界面票接入；当前刷新在 `winds-core` 快照层完成。契约类型见[数据契约](contract.md)。

## 相关规则

- 平台能力归属见 [ADR-0009](../../adr/0009-windows-fs-capability-ownership.md)。
- 架构红线（监听只声明 `DirTarget`、视图层只持可见窗口）见[编码规范](../../coding-standards.md)。
- 刷新与快照语义见[分页与文件列表](listing.md)。
