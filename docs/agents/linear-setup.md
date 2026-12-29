# Linear 建库清单

照此清单建立 Winds 的 Linear 工作区，让依赖 issue tracker 的 skill 有地方读写。规则与语义约定的真相源在 [Issue tracker 约定](issue-tracker.md)，阶段名的真相源在[路线图](../roadmap.md)；本文只记录建库动作。

## 建 workspace 与 team

先建工作区与团队，它们是所有 issue 的归属：

- [x] 创建 Linear workspace，先用 Free 档：上限 250 个未归档 issue、2 个 team。
- [x] 建 team：`Winds`，key `WND`（2026-12-19 完成）。不再新建 team：Free 档 2 个 team 配额已占满，多 team 徒增同步冲突。
- [x] 接入 Linear MCP 并授权该 workspace。所有 issue 操作走 MCP，不可达时停止操作，不回退到 `gh` 静默写票。

## 配阶段与执行序

阶段与执行序不建自定义字段：Linear MCP 读写不了自定义字段，建了代理也无法按阶段读队列。改用标签与界面排序表示。

> [!IMPORTANT]
> 阶段标签只用阶段角色名，不写具体里程碑名。

- [x] 执行序：用 Linear 界面的手动排序，读队列按该顺序。Linear MCP 只能读该排序，调整由用户在界面拖拽。
- [x] 阶段：建七个标签 `phase:<阶段名>`，阶段名严格按[路线图](../roadmap.md)：基建期、骨架可用期、文件操作期、多栏预览期、拖拽集成期、打磨门禁期、发布链期。新票不带阶段标签。
- [x] Agent-ready：不单设，并入 `ready-for-agent` 标签（见[Triage 标签](triage-labels.md)）。

## 配 Priority

把内置优先级标签改成项目的 P 级命名，由用户在 Linear 界面操作：

- [ ] 将 Linear 内置 Priority 标签改名为 `P0`、`P1`、`P2`、`P3`，保留 `None`。

判据按数据不可逆 > 核心卖点 > 用户信任 > 工程护栏 > 体验打磨排序。P 级只影响处理速度，不改变 T0 / T1 / T2 权限。

## 配 workflow 状态

团队的状态如下。`Triage` 由代理开启，其余为 Linear 默认状态，名称不改：

- [x] `Backlog`：新票落点，不带阶段标签。
- [x] `Triage`：外部 issue 同步进来落这里。
- [x] `Todo`：已明确、待开工。
- [x] `In Progress`：正在处理。
- [x] `Done`：普通关票不写评论；仅阶段收口真机走查留痕在关票前写结论评论（见 issue-tracker.md）。
- [x] `Canceled`：对应 `wontfix`。
- [x] `Duplicate`：与其他票重复。

## 建标签

标签分组建立，名字须与对应文档一致：

- [x] 五个 triage 角色：`needs-triage`、`needs-info`、`ready-for-agent`、`ready-for-human`、`wontfix`，见[Triage 标签](triage-labels.md)。
- [x] 分类标签：`bug`、`enhancement`。`bug` 由 workspace 默认标签 `Bug` 改名而来。
- [x] 七个阶段标签：`phase:<阶段名>`，见[配阶段与执行序](#配阶段与执行序)。
- [ ] wayfinder 标签：`wayfinder:map`、`wayfinder:research`、`wayfinder:prototype`、`wayfinder:grilling`、`wayfinder:task`。

> [!IMPORTANT]
> GitHub 侧标签须与 Linear 同名，否则单向同步会冲突。先统一命名，再开同步。

## 确认内置能力

以下为 Linear 内置能力，确认可用即可，无需新建：

- [ ] Issue relations：`blocks`、`related`、`duplicate`。阻塞关系靠它，`to-tickets` 与 `wayfinder` 要用。
- [ ] Sub-issues：`to-tickets` 拆票与 `wayfinder` 的 map / children 要用。

## 建 Project

建一个 Project 归拢全部的票：

- [x] 建 Project `Winds`。`issueCreate` 会同时带 Team 与 Project。
- [ ] 确认 Project 不参与 GitHub 同步。

## 配 GitHub 单向同步

由用户在 Linear 界面操作，按以下约定配单向同步：

- [ ] GitHub 新建 issue 后单向同步为 Linear 副本，落在 Triage 或 Backlog。
- [ ] 不开双向同步。自定义字段、详细状态、Project、Cycle、Milestone 均不同步。
- [ ] 验证：在 GitHub 提一张测试 issue，确认 Linear 出现副本且落点正确。

## 收尾验证

建完后逐项核对：

- [ ] 用 Linear MCP 建一张测试票，填齐 Team、Project、阶段标签、Priority。
- [ ] 确认队列查询能按阶段标签返回结果，顺序与界面的手动排序一致。
- [ ] 确认能设置 `blocks` 关系、能建 sub-issue。
- [ ] 测试票用完删除或归档。
- [x] 建库完成后通知维护代理更新 [Issue tracker 约定](issue-tracker.md) 的“现状”行与 [Triage 标签](triage-labels.md) 的未建库告警。
