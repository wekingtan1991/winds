# 撤销语义

本页说明 Winds 撤销模型已经拍板的语义、回滚粒度与作用域，以及 `winds-core` 撤销事务引擎的当前实现。

## 粒度与作用域

- **Transaction** 是撤销的最小回滚粒度：一次撤销回到该 Transaction 开始前的状态。
- 一个 Operation 可以包含多个条目；Transaction 边界的具体场景见 [ADR-0004](../../adr/0004-undo-semantics.md)。
- **Undo Scope** 为会话内、每窗口独立，默认深度为 20 步。

## 约束

- 撤销状态由 `winds-core` 管理；视图层只发出撤销意图（不做 redo，见 [ADR-0004](../../adr/0004-undo-semantics.md)），不复制操作日志。
- 涉及真实的文件系统副作用时必须可回滚或明确提示不可回滚，具体交互待界面票拍板。
- 术语统一使用 `Operation`、`Transaction`、`Undo Scope`，定义见根目录 `GLOSSARY.md`。

## 当前实现

`crates/winds-core/src/undo.rs` 与 `undo/` 子模块实现撤销事务引擎；新建、重命名、回收站删除、移动与替换粘贴已把事务写入窗口撤销栈，无替换的复制产物不进撤销栈（ADR-0004），后续文件操作随对应票接入。

- `Transaction`（`undo/transaction.rs`）：记录操作类别 `UndoOperation`（删除、移动、重命名、新建文件夹、新建文件；复制仅作不可撤销事务的类别标记，不进撤销栈）、完成度 `TransactionCompletion`（完整、部分完成）与成功条目的 `UndoStep`。部分完成的事务只收录成功条目，回滚时与完整事务一样整体撤销这些条目。
- `UndoScope`（`undo/scope.rs`）：每窗口一个实例的会话内栈，容量固定为 `UNDO_SCOPE_DEPTH`（20 步），超出丢弃最旧一步；不持久化，窗口关闭即丢弃。`undo` 弹出栈顶并回滚，不提供 redo，被撤销的一步不会重新进栈。
- 回滚按条目逆序执行。重命名与移动把条目移回原路径，跨卷移动的回滚与正向一样降级为复制加删除、不假装原子；新建文件夹仅在其仍为空目录时删除，非空或被其他条目替换时跳过并保留；新建文件仅在其仍为空文件时删除，出现内容后跳过并保留；删除条目经 `UndoContext` 注入的 `RecycleBin` 能力从回收站还原。
- 目标路径预检只作提示，不构成占用保证。重命名的回滚经 `UndoContext` 注入的 `NoReplaceRename` 能力执行原子不替换移动；回收站还原能力同样不覆盖已占用目标。目标在预检后被占用时，改用冲突恢复名重试；恢复名也被占用则跳过该条目并保留占用者。未注入 `NoReplaceRename` 时移动与重命名回滚保守跳过，不退回替换语义。Windows 宿主以 `SetFileInformationByHandle(FileRenameInfoEx)`、不设置替换标志实现该能力，跨卷降级用独占创建避免覆盖。
- 仅大小写不同的改名按同一条目处理：正向改名放行占用预检，撤销时直接改回原路径，不触发冲突恢复名。
- 目标位置已被占用时不覆盖占用者，改为在同一目录下使用冲突恢复名，格式来自 `locales/` 的 `undo.conflict_recovery_name` 键（`{stem}` 与 `{ext}` 占位符，花括号转义遵循 `docs/development/i18n.md`，经 `ConflictNameTemplate` 注入），改名清单由 `UndoOutcome::conflict_renames` 回传。冲突恢复名也被占用时按条目跳过。
- 回滚失败按条目跳过并汇总在 `UndoOutcome` 中：视图层只消费 `EntryId`、冲突改名显示名与 `UndoSkipped::reason` 给出的 `MessageKey`；`UndoSkipped::error` 保留领域错误（操作名、路径与错误源）仅供本地诊断，不进入界面或日志。跳过原因按语义分键：非空目录保留用 `error.undo.directory_not_empty`，目标被占用或替换用 `error.undo.target_occupied`，条目不可用用 `error.undo.entry_unavailable`，其余回滚 IO 失败用 `error.undo.failed`。`UndoStep`、`Transaction`、`UndoSkipped` 与 `UndoOutcome` 的 `Debug` 实现排除路径与回收站 token，使脱敏不依赖调用点自觉。
- 覆盖替换的回滚已实现（ADR-0004）：`Overwrote` 步骤经 `UndoContext` 注入的 `OverwriteStageSink` 能力把暂存备份还原到目标路径；宿主暂存区的还原移动经不替换改名执行，预检窗口内出现的占用者以占用错误拒绝，绝不覆盖（ADR-0004「还原语义」）。目标被占用时与删除还原一样改用冲突恢复名，未注入能力时保守跳过。移动加覆盖的正向按「先暂存占用者、再移动产物」入栈，回滚逆序执行：先把产物移回源位置腾出目标，再把占用者还原到目标，一个事务撤销整次替换移动。复制加覆盖只撤销被替换的占用者，复制产物保留在目标；占用者还原时被产物占位则走冲突恢复名。
- 暂存备份的释放与单步上限降级已实现：`OverwriteStaging` 在事务的暂存备份不再可达时收到释放通知（步骤被挤出栈、被撤销，或因预算被拒绝而丢弃），宿主实现据此删除会话暂存区的备份文件；弹出待回滚的事务不立即释放——用例在端口报告回滚完成后经 `UndoScope::release_staging` 释放，防止回滚仍需要的备份被提前删除。宿主暂存区的容量按 ADR-0004 以 FIFO 淘汰最旧备份，可能淘汰仍被在栈步骤引用的备份：之后撤销该步按条目跳过还原，这是淘汰规则蕴含的退化语义，不会产生覆盖。`UndoStepBudget` 在事务入栈前做预算判定，拒绝时不进栈也不挤出已有步骤，用例层以 `RecordOutcome::Degraded` 映射为 `undoDegraded`（ADR-0004）。单步预算由用例层以 `StaticStepBudget` 安装：条目数上限 20000，字节数按事务记录的路径与回收站 / 暂存 token 长度估算，上限 4 MiB——估算对象是步骤元数据的驻留字节，不是被操作文件的大小。
- 回滚是真实阻塞 I/O，按 [ADR-0007](../../adr/0007-async-port-model.md) 由宿主调度到后台执行器执行：`RecycleBin`、`NoReplaceRename`、`UndoStepBudget` 与 `OverwriteStaging` 四个能力 trait 均要求 `Send + Sync`，`UndoScope`、`UndoContext` 与 `UndoOutcome` 可跨线程转移，测试以静态断言锁定该约束。

回收站能力的 Windows 实现由宿主注入，归属边界见 [ADR-0009](../../adr/0009-windows-fs-capability-ownership.md)。回滚跳过、冲突改名与 `undoDegraded` 的用户可见呈现见[错误与跳过汇总](../../design/error-summary.md)。
