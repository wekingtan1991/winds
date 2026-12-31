# 错误与跳过汇总

本页规定文件操作错误、跳过与撤销降级的用户可见呈现方式，覆盖状态栏汇总项、可展开详情面板、重试与跳过口径及不可撤销终态明示，供界面实现与评审使用。

## 范围与边界

Winds 的单窗格界面由地址区、列表区与状态栏三区组成（见[窗口与主题](window.md)）。文件操作完成后的失败、跳过、冲突改名与撤销降级信息统一由状态栏汇总项承载，展开后显示详情面板；不弹模态对话框，不写入列表体，也不依赖自动消失的瞬时通知。目录加载失败、地址栏输入非法与行内编辑失败各自使用列表区占位或就地提示，口径见「单次失败与就地反馈」。

数据、日志与呈现三层分工如下：

| 层 | 职责 | 产物 |
| --- | --- | --- |
| 领域错误模型 | 定义结构化结果、错误枚举与脱敏摘要 | `BatchOutcome`、`UndoOutcome`、`UserFacingSummary`、`MessageKey` |
| 诊断日志 | 输出本地诊断日志并统一脱敏 | `tracing` 日志通道，只在诊断档供缺陷排查 |
| 用户可见呈现 | 把结构化结果渲染为状态栏汇总项、详情面板与瞬时通知 | 本页规定的界面与交互 |

本页不重新定义 `MessageKey` 与汇总结构的字段含义，字段对齐见「汇总结构字段对齐」；不覆盖进度与取消的进度呈现，长任务进度与取消入口仍由进度通知承载，状态栏不出进度条。

## 承载位置

状态栏保持三区骨架的高度与配色：高 28 px（`status-h`）、surface-1 底、顶部发丝线、左右内边距 12 px、字号与行高为 `fs-xs`/`lh-xs`、默认文字色 `fg-faint`。状态栏左侧保留项目总数与选区计数等常驻信息，右侧承载汇总项。汇总项不改变状态栏高度，不挤压或推动列表区。

汇总项是可聚焦的按钮式区域，显示严重度图标、汇总文案与展开指示；点击、Enter 或空格切换详情面板。详情面板锚定在状态栏上方右侧，距状态栏 12 px，宽 360 px（窗口宽不足时取窗口宽减 24 px），使用 surface-3 底、`line-strong` 边框与 `radius.pop` 圆角；面板最大高度为窗口高度的 60%，超出时面板内容区内部滚动。面板不遮挡地址区，不改变窗口布局；点击面板外或按 Escape 关闭，焦点回到汇总项。

| 结果 | 状态栏汇总项 | 详情默认状态 | 消失条件 |
| --- | --- | --- | --- |
| 批量操作全部成功且无降级（`Complete`、`Undoable`） | 不显示 | 不适用 | 不适用；瞬时成功通知可单独出现 |
| 批量操作部分完成（`BatchCompletion::Partial`） | 显示，含未完成计数 | 收起 | 关闭汇总或开始下一次操作 |
| 存在撤销降级或冲突改名 | 显示，含不可撤销明示或冲突计数 | 收起 | 关闭汇总或开始下一次操作 |
| 批量操作无处理项（`BatchCompletion::None`） | 不显示 | 不适用 | 不适用 |
| 操作被取消或撤销未完成 | 显示，含取消或未还原计数 | 收起 | 关闭汇总或开始下一次操作 |

每个窗口只保留一个活跃汇总槽：开始下一次操作时清除上一汇总，操作完成后按结果安装新汇总；不保留历史汇总列表，被替换的汇总不可再重试。同一窗口内的标签页与分栏共享状态栏，汇总槽也按窗口唯一。

严重度由结果决定，不靠文字颜色单独表达；同时存在多类信息时，错误级优先于警告级：

| 条件 | 级别 | 令牌与标记 |
| --- | --- | --- |
| `failed` 非空或撤销 `skipped` 非空 | 错误 | `danger` 图标与 3 px 左侧条 |
| 无失败项，但存在 `skipped`、撤销降级或冲突改名 | 警告 | `warn` 图标与 3 px 左侧条 |
| 全部成功或 `None` | 无 | 无标记，不显示汇总项 |

呈现只使用 `resources/theme.json` 的语义令牌，不新增主题令牌，不在界面模块硬编码色值；面板阴影与原型通知条同级，由主题层统一处理。

## 详情面板内容

详情面板按以下顺序组织，空分组不显示：

1. 顶部告警行：仅当撤销降级成立时显示，文案取 `error.undo.degraded`（“本次操作无法撤销”），用 `warn` 色与加粗字重，位于所有分组之前，不因收起面板而消失。
2. 标题行：左侧严重度图标与标题 `summary.title`（“操作汇总”），右侧**关闭**（`dialog.close`）；面板为 `role="dialog"` 且 `aria-modal="false"`。
3. 计数行：批量结果使用 `summary.completed_count`（“已完成 {count} 项”），撤销结果使用 `summary.undo_restored_count`（“已还原 {count} 项”）。
4. 分组列表：失败、跳过、冲突改名与未还原按结果出现，分组标题带计数，条目按「显示名 + 原因」两列呈现；文本超长时以省略号截断，无障碍名称保留完整文本。

分组的数据来源与交互如下：

| 分组 | 来源 | 行内容 | 交互 |
| --- | --- | --- | --- |
| 失败项目 | `BatchOutcome::failed` | 显示名 + `reason` 文案 | 分组标题行提供**重试失败项** |
| 已跳过项目 | `BatchOutcome::skipped` | 显示名 + `reason` 文案 | 只读，无重试入口 |
| 冲突改名 | `UndoOutcome::conflict_renames` | `summary.conflict_item` 模板中的 `name` 显示名 | 只读，无重试入口 |
| 未还原项目 | `UndoOutcome::skipped` | 显示名 + `reason()` 文案 | 只读，无重试入口 |

失败分组排在跳过分组之前，组内保持 `BatchOutcome` 列表顺序；撤销结果先列冲突改名再列未还原，组内保持 `UndoOutcome` 返回顺序。显示名优先从当前页可见窗口按 `EntryId` 匹配，匹配不到时显示 `summary.unknown_entry`（“某个项目”）；冲突改名直接使用 `ConflictRename::name` 的显示名。条目超过一屏时滚动，不截断计数；行数超过 50 时只按可见窗口渲染。

失败分组标题行右侧的**重试失败项（{count}）**为主动作，使用 `accent` 底与 `on-accent` 文字，高 26 px（`ctl-h-sm`）；重试在途时按钮禁用并显示忙碌状态。面板不提供撤销入口。面板打开时焦点落在**重试失败项**，无该按钮时落在**关闭**；Tab 与 Shift+Tab 在面板内循环，Escape 关闭并把焦点交回汇总项，焦点移出面板也关闭。面板入场用 `motion.enter`（240 ms）做淡入与 8 px 上移，`prefers-reduced-motion` 下只保留淡入；开关面板不触发列表重新布局。

## 汇总结构字段对齐

`BatchOutcome` 的字段与呈现对应关系如下：

| 字段 | 类型或方法 | 呈现规则 |
| --- | --- | --- |
| `completion` | `BatchCompletion` | `Complete` 且无降级或冲突改名时不显示；`Partial` 显示汇总项；`None` 不显示 |
| `succeeded` | `Vec<BatchSuccess>`（`entry_id`、`overwrote`） | 只用于已完成计数；不逐条展开，`overwrote` 不单独显示 |
| `skipped` | `Vec<BatchSkipped>`（`entry_id`、`reason`） | 已跳过分组行，`reason` 直接查文案 |
| `failed` | `Vec<BatchFailure>`（`entry_id`、`reason`） | 失败分组行，也是重试集合的唯一来源 |
| `undo_state` | `BatchUndoState` | `Degraded` 触发不可撤销明示；`Undoable` 不额外提示；`NotApplicable` 不暗示可撤销 |
| `summary()` | `UserFacingSummary`（`error.batch.*`） | 只给出完成度主文案键，不包含降级状态；降级必须另读 `undo_state` |
| `total()` | 方法 | 计数校验基准；等于成功、跳过与失败三组条目数之和 |

`UndoOutcome` 的字段与呈现对应关系如下：

| 字段 | 类型或方法 | 呈现规则 |
| --- | --- | --- |
| `operation` | `UndoOperation` | 不进入用户文案，只供用例侧判断与本地诊断 |
| `source_completion` | `TransactionCompletion` | 不单独显示，只说明原事务完成度 |
| `rolled_back` | `&[EntryId]` | 已还原计数，条目不逐条列出 |
| `conflict_renames` | `Vec<ConflictRename>` | 冲突改名分组，直接使用 `name` 显示名 |
| `skipped` | `Vec<UndoSkipped>` | 未还原分组，只调用 `reason()` 取 `MessageKey`，不读取 `error()` |

视图层只消费 `EntryId`、`EntryName`、`MessageKey`、计数与完成度枚举；`DiagnosticContext`、`UndoSkipped::error()`、领域错误的 `Debug` 与 `Display` 文本、路径字符串及原始系统错误均不得进入界面、提示或无障碍名称。原因与汇总文案全部从 `locales/` 按 `MessageKey` 解析，不拼接原始异常；`EntryId` 匹配不到显示名时使用兜底文案，不向核心层索取路径或名称。

## 重试与跳过

批量操作的单条失败不中断整批：失败与跳过由核心层按条目记录在 `BatchOutcome` 中，事务语义见 [ADR-0004](../adr/0004-undo-semantics.md)。界面不逐条弹窗，也不要求逐条确认跳过；跳过是批处理的默认续行结果。覆盖冲突在操作开始前的对话框中选择处理策略，其结果分别表现为成功、跳过或冲突改名，汇总面板内不改变策略。

各类结果的记录位置与重试口径如下：

| 情形 | 记录位置 | 重试口径 |
| --- | --- | --- |
| 单条目尝试失败 | `BatchOutcome::failed` | 可经**重试失败项**重试 |
| 单条目被跳过 | `BatchOutcome::skipped` | 不可重试，解除原因后重新发起原操作 |
| 操作取消后未处理 | 不记录为失败或跳过 | 不可重试，重新发起操作 |
| 撤销回滚跳过 | `UndoOutcome::skipped` | 不可重试，撤销步已弹出且不重新进栈 |
| 撤销降级（`undoDegraded`） | `undo_state == Degraded` 或 `undo_degraded == true` | 不提供撤销入口，只明示不可撤销 |

重试的其余口径如下：

- **重试范围**：只重试 `failed` 清单，`succeeded` 与 `skipped` 不重跑；重试沿用原操作意图，重新发起一次操作并生成新的 `Transaction`，结果替换上一汇总，上一汇总的跳过项不随重试带入。
- **跳过处理**：`skipped` 属于前置条件或策略未满足，面板不提供重试；解除条件后由用户重新发起原操作。
- **撤销不重试**：`UndoOutcome::skipped` 对应的撤销步已弹出，按 ADR-0004 没有 redo，不提供重试或再次撤销入口。
- **不可逆操作**：原操作属于不可逆或强确认范围的，重试前重新走同一确认门；确认被取消时保留原汇总，不发起重试。
- **进行中与失效**：重试在途时按钮禁用并拒绝重复触发；操作上下文已替换、清除或逻辑目标无法解析时隐藏重试按钮，不提供假入口。
- **取消**：用户取消后未处理的条目不记为失败或跳过；汇总项显示 `error.operations.cancelled` 与已处理计数，不提供失败项重试。

## 撤销降级明示

[ADR-0004](../adr/0004-undo-semantics.md) 规定单步撤销超过上限时事务不进栈并降级为不可撤销，界面须明示“本次操作无法撤销”。呈现层从以下信号读取降级状态：

| 信号 | 产生路径 | 呈现处理 |
| --- | --- | --- |
| `BatchOutcome::undo_state == Degraded` | `BatchOutcome::mark_undo_degraded()` | 汇总项与详情顶部显示“本次操作无法撤销” |
| `TransferOutcome.undo_degraded == true` | `OperationsPort` 的传输终态，单步预算拒绝时由端口置位 | 用例层并入汇总并把 `undo_state` 置为 `Degraded` |
| `UndoScope::push` 返回 `RecordOutcome::Degraded` | 单步预算拒绝事务入栈，栈内既有步骤保留 | 用例层把降级标记随操作结果上送，不得丢弃 |

明示规则如下：

- 文案只使用 `error.undo.degraded`（“本次操作无法撤销”），出现在状态栏汇总项的文字部分；汇总项收起时仍可见，不能只靠图标或详情内部提示。
- 明示常驻到用户关闭或下一次操作开始，不自动消失，也不用瞬时通知替代。
- 与部分完成并存时，汇总项同时给出未完成计数与不可撤销明示；详情顶部告警行重复该文案，分组照常列出失败与跳过。
- 不得显示“可撤销”“撤销成功”或提供撤销入口；不得与 `error.undo.failed`、`error.undo.entry_unavailable` 等撤销回滚原因混用：前者是操作已执行但事务未进栈，后者是撤销执行中按条目失败或跳过。
- 严重级别为警告；若同时存在失败项，整体按错误级渲染，左侧条与图标取 `danger`，不可撤销文案仍以文字保留。
- `TransferOutcome.undo_degraded` 是传输终态的唯一口径，不另造平行状态；单步预算接入前该字段保持 `false`，界面按字段值判断而不按操作类型猜测。

## 单次失败与就地反馈

不产生多条汇总的单次失败使用就地反馈或列表占位，不进入状态栏汇总槽：

| 场景 | 承载 | 行为与重试 |
| --- | --- | --- |
| 目录加载失败 | 列表区居中占位，`danger` 图标与本地化脱敏摘要 | 提供**重试**重发当前页请求；当前目录非根时提供**打开上级文件夹**；成功清除，失败保留 |
| 地址栏输入非法 | 地址栏右侧 `fg-muted` 文案，保持编辑态 | 修正后按 Enter 重新提交，Escape 取消；不弹窗、不写汇总 |
| 行内编辑或新建失败 | 编辑器保留并保持焦点，错误沿用状态栏左侧提示位 | 在编辑器内修改后重新提交；不进入详情面板 |

行内编辑错误与右侧汇总项并存，不互相替换。目录加载失败占位不遮挡地址区与状态栏；错误文案取 `DirectoryPort` 的 `UserFacingError` 摘要键，不显示路径或原始异常。

## 与其他反馈通道的边界

- **诊断日志**：结构化日志由宿主日志门面记录脱敏后的 `MessageKey` 与上下文，只在诊断档供缺陷排查；日志不渲染到界面，界面不读取日志文件，汇总面板不显示日志原文或路径，规则见[安全](../development/security.md)。
- **进度通知**：长任务进度与取消沿用右下角的进度通知，状态栏上方显示，承载进度条与**取消**；状态栏不出进度条。取消后的终态按「重试与跳过」呈现。
- **瞬时成功通知**：全部成功可用自动消失的瞬时成功通知提示；任何带失败、跳过、冲突改名或降级的汇总不使用自动消失通知承载，只进状态栏汇总项。
- **确认对话框**：不可逆操作确认与覆盖冲突策略属于操作前置流程，汇总面板不重复确认；重试不可逆操作时重新走确认流程。

## 文案键与排版

汇总项与详情面板复用以下已有文案键，并按界面域新增 `summary.*` 文案：

| 键 | 来源 | 中文源文案 | 用途 |
| --- | --- | --- | --- |
| `error.batch.partial` | 已有 | 部分项目已跳过或失败 | `BatchOutcome::summary()` 的完成度主文案键 |
| `error.undo.degraded` | 已有 | 本次操作无法撤销 | 不可撤销明示，状态栏与详情顶部共用 |
| `error.operations.cancelled` | 已有 | 操作已取消 | 取消终态 |
| `dialog.close` | 已有 | 关闭 | 详情面板关闭按钮 |
| `summary.entry_partial` | 新增 | 部分项目未完成（{count} 项） | 状态栏汇总项，部分完成 |
| `summary.entry_undo_skipped` | 新增 | 撤销未完成（{count} 项） | 状态栏汇总项，撤销存在未还原 |
| `summary.entry_conflict` | 新增 | 冲突改名（{count} 项） | 状态栏汇总项，存在冲突改名 |
| `summary.toggle_expand` | 新增 | 展开汇总 | 汇总项收起时的操作提示与无障碍标签 |
| `summary.toggle_collapse` | 新增 | 收起汇总 | 汇总项展开时的操作提示与无障碍标签 |
| `summary.title` | 新增 | 操作汇总 | 详情面板标题 |
| `summary.completed_count` | 新增 | 已完成 {count} 项 | 批量结果已处理计数 |
| `summary.undo_restored_count` | 新增 | 已还原 {count} 项 | 撤销结果已还原计数 |
| `summary.failed_section` | 新增 | 失败项目（{count}） | 失败分组标题 |
| `summary.skipped_section` | 新增 | 已跳过项目（{count}） | 跳过分组标题 |
| `summary.undo_skipped_section` | 新增 | 未还原项目（{count}） | 撤销未还原分组标题 |
| `summary.conflict_section` | 新增 | 冲突改名（{count}） | 冲突改名分组标题 |
| `summary.conflict_item` | 新增 | 已还原为“{name}” | 冲突改名条目 |
| `summary.unknown_entry` | 新增 | 某个项目 | 无法从可见窗口解析显示名时的兜底 |
| `summary.retry_failed` | 新增 | 重试失败项（{count}） | 重试按钮 |

汇总项文本最多两段，按“完成度或撤销结果文案 · 不可撤销或冲突补充文案”的次序以“ · ”连接；只有不可撤销明示时单独显示 `error.undo.degraded`。`{count}` 为非负整数，`{name}` 为显示名，占位符集合与双语对齐；原因文案直接使用现有 `error.operations.*`、`error.undo.*` 与 `error.paths.*` 键，不另造同义原因。新键由实现界面时同时写入 `locales/zh-CN/ui.json` 与 `locales/en-US/ui.json`，并通过 `node scripts/locale-check.mjs`。界面上显示的文字使用中文引号，术语与量词与现有界面文案一致。

## 实现挂点与现状

`winds-core` 已提供 `BatchOutcome`、`BatchCompletion`、`BatchUndoState`、`UndoOutcome`、`UndoSkipped::reason()`、`MessageKey` 与 `UserFacingSummary`；`winds-app` 的 `OperationsPort::transfer` 已返回带 `undo_degraded` 的 `TransferOutcome`。字段定义见[数据契约](../architecture/core/contract.md)与[撤销语义](../architecture/core/undo.md)。

当前接线缺口如下，由消费本规范的界面票补齐：

- `EntryOperations::record` 丢弃 `UndoScope::push` 返回的 `RecordOutcome::Degraded`，创建与重命名结果尚未携带降级标记。
- `EngineOperationsPort` 构造的 `TransferOutcome::undo_degraded` 恒为 `false`，单步预算与覆盖暂存区只留接口位。
- `ProductPage` 状态栏当前只显示项目总数与行内编辑错误，尚无汇总项、详情面板与重试入口；列表加载失败只渲染摘要文案，尚无**重试**与**打开上级文件夹**操作。

## 界面消费约束

消费本规范的界面票以以下三组约束作为验收范围：

- **汇总呈现**：状态栏汇总项与详情面板按「承载位置」「汇总结构字段对齐」渲染；原因与标题全部来自 `MessageKey`，显示名取自当前页可见窗口或兜底；路径、原始异常与诊断文本不进入界面；单汇总槽、替换、关闭与 Escape 行为符合状态表；计数不截断。
- **重试与跳过**：仅 `failed` 提供**重试失败项**，不重跑 `succeeded` 与 `skipped`；`skipped`、取消后未处理与撤销跳过没有重试入口；不可逆操作重试前重新确认；重试在途禁用按钮。
- **不可撤销明示**：`BatchOutcome::undo_state == Degraded`、`TransferOutcome.undo_degraded == true` 与 `RecordOutcome::Degraded` 任一成立时，状态栏汇总项文字直接显示“本次操作无法撤销”，不自动消失，不提供撤销入口，且不与撤销回滚失败文案混用。
