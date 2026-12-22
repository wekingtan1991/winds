# Issue tracker 约定

本页约定 Winds 的 issue 与 PR 分工：Linear 管执行序，GitHub 管代码与 PR，外部 issue 单向流入 Linear。

现状：Linear 已建 `Winds` 团队（key `WND`）、`Triage` 状态与 Project `Winds`，全部的票归入该 Project；五个 triage 角色标签、分类标签与七个阶段标签已建，阶段用标签表示，执行序用界面的手动排序。Priority 标签改名与 GitHub 单向同步尚未配置，由用户在 Linear 界面操作；建库动作见[建库清单](linear-setup.md)。

## 结构

- **Linear（真相源）**：issue 状态、优先级、执行序（界面手动排序）、阶段标签 `phase:<阶段名>`、`ready-for-agent` 标签、阻塞关系、评论与派单。
- **GitHub（代码面）**：代码、PR、CI、review、merge；未来接收外部用户 issue。
- **同步方向**：GitHub issue 新建后单向同步为 Linear 副本，绝不开启双向同步。自定义字段、详细状态、Project、Cycle 与 Milestone 不同步；执行序只保存在 Linear 内部。

## 约定

- 所有 issue 操作走 Linear MCP，不使用 `gh issue`。
- **读队列**：用 Linear MCP 读带 `phase:<阶段名>` 标签的票，顺序取界面的手动排序；待派指带 `ready-for-agent` 标签且没有未解阻塞。
- **建票**：用 Linear `save_issue`；正文写清做什么与验收，不写散文式执行序。
- **阻塞**：使用 Linear issue relation 的 `blocks`、`related` 与 `duplicate`；一张票可开工当且仅当所有阻塞项已关闭。
- **子任务**：使用 Linear sub-issues，`/wayfinder` 的 map 与 children 用这个。
- **P 级**：按 P0–P3 判据（数据不可逆 > 核心卖点 > 用户信任 > 工程护栏 > 体验打磨）排序，写入 Linear `Priority` 字段；P 级只影响处理速度，不改变 T 级权限。
- **评论**：拍板留痕必须包含用户原话与时点；事后追认标注“追认”，不得回填成事前授权。
- **关票**：先在评论写结论，再改状态为 Completed；CI 红或测试失败不得关票。

## 外部 issue 单向同步

- 外部用户在 GitHub 提 issue 后，单向同步进 Linear，落在 Triage 或 Backlog。
- 内部讨论写在 Linear 普通 comment，不同步回 GitHub；只有 synced thread 里的回复才回 GitHub。
- 标签命名先统一：Linear team 或 workspace label 与 GitHub label 同名，否则同步冲突。
- Linear Free 档硬限制为 250 个未归档 issue、2 个 team；接近上限时归档旧票，或由用户拍板是否升级 Basic（$10/user/月）。

## 技能映射

| Skill 动作 | Linear 实现 |
| --- | --- |
| publish to issue tracker | Linear `save_issue`（含 Team、Project 与阶段标签） |
| fetch the relevant ticket | Linear `get_issue` 与 `list_issues` |
| `/to-spec` 发布 | Linear issue 与 spec 文档指针 |
| `/to-tickets` 拆票 | Linear sub-issues 与 blocks 关系 |
| `/wayfinder` map | 单 issue 加 children，正文写 Notes、Decisions-so-far 与 Fog |
| PR 前收尾 | GitHub PR，代码面不变 |

## 故障处理

- Linear MCP 不可达时停止 issue 操作，向用户报告，不得回退到 `gh` CLI 静默写票，否则会破坏真相源。
- GitHub 同步异常时记录到 `docs/known-issues.md`，不手工双写。
