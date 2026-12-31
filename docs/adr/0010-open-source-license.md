# 开源许可与公开仓库协作

本 ADR 规定 Winds 的开源许可证、Git 历史处理与公开仓库的 issue、PR 与安全设置协作方式。

## 决策

- **许可证**：以 Apache-2.0 单证开源，根目录提供 `LICENSE` 全文。
- **社区文件**：根目录提供 `CONTRIBUTING.md` 与 `SECURITY.md`，`.github/ISSUE_TEMPLATE/` 提供缺陷与功能请求模板，并关闭空白 issue；不维护行为准则、CODEOWNERS、FUNDING 与 CHANGELOG。
- **Git 历史**：不重写历史，既有提交的作者信息（含个人邮箱）随历史公开；提交作者邮箱不强制 noreply，非 noreply 只提示不拦截，本地钩子输出警告，CI 发 warning 且退出码为 0。
- **外部 issue**：GitHub Issues 开启，由维护者手动 triage 进 Linear，不配置 GitHub 到 Linear 的自动同步。
- **外部代码 PR**：暂不接受，由维护者关闭并在原处说明；接受外部代码贡献时另行修订本 ADR。
- **仓库安全与分支保护**：开启 Secret Scanning、push protection 与 Dependabot alerts，关闭 Dependabot 自动修复 PR 与 CodeQL。`main` 要求线性历史与对话解决，禁止强推与删除，不要求审批数，不要求管理员强制通过，也不要求分支与最新 `main` 同步；必需检查项为 `ci.yml` 的 `windows-check`、`macos-target-clippy`、`commit-lint` 与 `docs-lint`。
- **内部流程文档**：根 `AGENTS.md` 与 `docs/agents/` 随仓库公开，内部流程说明保留在其中，价格等内部信息不写入公开文档。

## 理由

- Apache-2.0 提供明确的专利授权与免责条款，是 Rust 生态常用的宽松许可证；单证避免多重许可带来的理解成本。
- 不重写历史保持提交哈希与已有引用的稳定；代价是历史中的个人邮箱随仓库公开，已由维护者接受，因而作者邮箱只提示不拦截。
- 单维护者阶段手动 triage 足以把外部反馈整理进 Linear，自动同步会引入双写与标签映射维护成本。
- 当前没有承载外部代码贡献评审与响应的余量，先以 issue 收集反馈；外部 PR 的处置方式明确写出，避免贡献者等待。
- 安全扫描与分支保护降低公开后误推凭据、强推与直接改写 `main` 的风险；自动修复 PR 会引入非预期的依赖升级，与精确锁版和季度审查的依赖治理冲突（见 [ADR-0001](0001-tech-stack.md)）。
- 不维护行为准则等社区治理文件，是因为当前协作面只有 issue 反馈与维护者内部开发，增加文件徒增维护负担。

## 后果

- 根目录新增 `LICENSE`、`CONTRIBUTING.md` 与 `SECURITY.md`，README 标明许可证与协作方式；功能基线的非目标同步更新。
- 公开后外部 issue 需要维护者定期手动整理；外部 PR 由维护者关闭并说明，不接受代码贡献。
- 历史中的个人邮箱不可撤回；若未来要求隐藏，只能另行决策是否重写历史或迁移仓库。
- 依赖升级仍由季度审查手工处理（见[技术栈](../architecture/tech-stack.md)的「依赖约束」），不依赖 Dependabot 自动修复 PR。
- 开启新的外部渠道、接受外部代码 PR 或调整许可条款，均须修订本 ADR 并经维护者同意。
