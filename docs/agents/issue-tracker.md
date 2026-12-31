# Issue tracker 约定

本页约定 Winds 的 issue 与 PR 分工：Linear 管执行序，GitHub 管代码与 PR，外部 issue 由维护者手动 triage 进 Linear。

现状：Linear 已建 `Winds` 团队（key `WND`）、`Triage` 状态与 Project `Winds`，全部的票归入该 Project；五个 triage 角色标签、分类标签与七个阶段标签已建，阶段用标签表示，执行序用界面的手动排序。Priority 标签改名尚未配置，由用户在 Linear 界面操作；GitHub 侧 Issues 开启并由维护者手动 triage，不配自动同步；建库动作见[建库清单](linear-setup.md)。

## 结构

- **Linear（真相源）**：issue 状态、优先级、执行序（界面手动排序）、阶段标签 `phase:<阶段名>`、`ready-for-agent` 标签、阻塞关系、派单与认领；评论区默认 0 条（见「约定」）。
- **GitHub（代码面）**：代码、PR、CI、review、merge 与对外 issue 入口；外部代码 PR 暂不接受，由维护者关闭。
- **手动 triage**：GitHub issue 不自动同步进 Linear；维护者确认后手动在 Linear 建票或整理进 `Triage` / `Backlog`。执行序只保存在 Linear 内部。

## 约定

- 所有 issue 操作走 Linear MCP，不使用 `gh issue`。
- **读队列**：用 Linear MCP 读带 `phase:<阶段名>` 标签的票，顺序取界面的手动排序；可开工判据为状态 Todo、所有 `blocks` 前置已 Completed 且无 OPEN PR；`ready-for-agent` 标签仅作优先参考，不作为派单判据。
- **建票与票正文规格**：用 Linear `CreateIssue` / `UpdateIssue` 建票与更新。票 `description` 只写 3 个必要要素：目标（一句话）、范围与明确不做（不预写函数签名级实现细节）、可验证验收标准（3–5 条）；常规票正文控制在约 200–500 字，作为唯一生效的票正文规格。
- **原生字段优先**：状态用 `status`、优先级用 `priority`、阶段用标签、执行序用界面手动排序、依赖用 `blocks` 等关系字段；不在正文重复写优先级、执行序号、依赖票号清单或 PR 状态播报，不写散文式执行序。
- **阻塞**：使用 Linear issue relation 的 `blocks`、`related` 与 `duplicate`；一张票可开工当且仅当所有阻塞项已关闭（Completed）。
- **子任务**：使用 Linear sub-issues，`/wayfinder` 的 map 与 children 用这个。票过大时在开工前拆成独立子票并连好 `blocks`，不在单票内拆 PR 栈。
- **P 级**：按 P0–P3 判据（数据不可逆 > 核心卖点 > 用户信任 > 工程护栏 > 体验打磨）排序，写入 Linear `Priority` 字段；P 级只影响处理速度，不改变 T 级权限。
- **评论区默认 0 条**：进展播报、验证输出、CI 结果、评审过程与关票结论一律写 GitHub PR/Checks，不写 Linear 评论；禁止发「以本条为准」「更正上一条」追加式补丁评论。拍板改口径时原位改写票正文（记结论与日期），只有推翻仓库级硬规则（如合并授权、T1/T2 权限、ADR）时才在该条后附一句用户原话短注。唯一豁免：阶段收口真机走查的结论与遗留按[阶段收口真机走查清单](../development/stage-walkthrough.md)的格式写在对应阶段收口票的 Linear 评论。
- **临时未决事项**：只在票正文顶部临时写一行 `> 待拍板：选项与分歧点`；用户拍板后把结论融入正文对应条款并删除该行，不发评论。
- **认领与「下一票」口令**：新会话收到「下一票」时，按 Linear 界面手动排序选第一张状态为 Todo、所有 `blocks` 前置已 Completed 且无 OPEN PR 的票；无可做票则直接报告卡在哪些前置票（不写评论）。收到「做 WND-xx」时先检查该票非 `In Progress` 且无 OPEN PR。选定后立即把 Linear 原生状态改为 `In Progress` 作为认领占用信号（其它窗口选下一票会跳过它），向用户报告一句本窗口票号与标题即开工。任务收口合入后把状态改回 Completed，不留过程评论。
- **关票**：PR 合并确认后直接把状态改为 Completed（`completed` 类型），不在 Linear 写关票总结评论；CI 红或测试失败不得关票。

## 外部 issue 与手动 triage

- GitHub Issues 开启，用于外部用户报告缺陷与提出功能建议；不配置 GitHub 到 Linear 的自动同步。
- 维护者在 GitHub 上手动 triage：确认有效的问题在 Linear 建票并归入 `Winds` Project，必要时在 issue 原处链接对应票号；信息不足或不拟处理的问题在原处说明并关闭。
- 内部任务票的讨论按 0 评论规则处理（在 GitHub PR 或会话内完成）；外部 issue 的讨论留在 GitHub 原处。
- GitHub 侧标签与 Linear 同名，便于手动对应；标签调整时两边同步改名。
- 外部代码 PR 暂不接受，由维护者关闭并在原处说明；接受外部代码贡献需要修订 [ADR-0010](../adr/0010-open-source-license.md)。
- Linear Free 档限制为 250 个未归档 issue、2 个 team；接近上限时归档旧票，是否升级由维护者拍板。

## 技能映射

| Skill 动作 | Linear 实现 |
| --- | --- |
| publish to issue tracker | Linear `CreateIssue` / `UpdateIssue`（含 Team、Project 与阶段标签） |
| fetch the relevant ticket | Linear `RetrieveEntities`（读正文/评论须传 `selectByType`）与 `ListIssues` |
| `/to-spec` 发布 | Linear issue 与 spec 文档指针 |
| `/to-tickets` 拆票 | Linear sub-issues 与 blocks 关系 |
| `/wayfinder` map | 单 issue 加 children，正文写 Notes、Decisions-so-far 与 Fog |
| PR 前收尾 | GitHub PR，代码面不变 |

## 故障处理

- Linear MCP 不可达时停止 issue 操作，向用户报告，不得回退到 `gh` CLI 静默写票，否则会破坏真相源。
