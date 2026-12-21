# Triage 标签

工程 skill 以五个规范的 triage 角色称呼状态，本文把这些角色映射到本项目 issue tracker 实际使用的标签字符串。

| 规范角色 | 本项目标签 | 含义 |
| --- | --- | --- |
| `needs-triage` | `needs-triage` | 维护者需要评估该 issue |
| `needs-info` | `needs-info` | 等待报告人补充信息 |
| `ready-for-agent` | `ready-for-agent` | 已明确，可由 AFK agent 接手 |
| `ready-for-human` | `ready-for-human` | 需要人工实现 |
| `wontfix` | `wontfix` | 不处理 |

skill 提到某个角色时（例如“打上 AFK-ready 标签”），使用上表对应的本项目标签字符串。

> [!IMPORTANT]
> Linear 已建 `Winds` 团队，标签尚未在 tracker 中创建。上表是约定的词汇，建库清单执行到「建标签」一步后按此落地；创建前不得据此认定标签已存在。

标签字符串需要调整时，改动“本项目标签”列；team 与标签的落地状态见 `docs/agents/issue-tracker.md`。
