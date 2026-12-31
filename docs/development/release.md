# 发布

本页说明 Winds 的持续集成与发布流程现状，以及已经拍板的发布方向。当前没有发布包、版本号流程、安装程序或签名配置。

## 工作流现状

当前仓库有三条工作流：

| 工作流 | 触发条件 | 当前内容 |
| --- | --- | --- |
| `.github/workflows/ci.yml` | `pull_request`、push 到 `main` | Windows 运行 fmt、clippy、nextest；Linux 上对 macOS target 检查三个逻辑 crate；另有 commit-lint 与 docs-lint job；带 concurrency |
| `.github/workflows/nightly.yml` | 每日定时与 `workflow_dispatch` | release 构建与全量测试；fps 采数观测（不判红）；探针全套与 `cargo audit` 尚未接入 |
| `.github/workflows/release.yml` | 推送 `v*` 标签与 `workflow_dispatch` | echo 占位；没有构建、安装包或发布步骤 |

`ci.yml` 在 Windows 上运行 `cargo fmt --all -- --check`、`cargo clippy --workspace --all-targets -- -D warnings` 与 `cargo nextest run --workspace`；另有 `commit-lint` job（校验 PR 内提交信息与 PR 标题）与 `docs-lint` job（敏感信息扫描、脚本自检、workflow 检查与文档检查）。

Linux runner 对 `winds-core`、`winds-view-logic`、`winds-app` 运行 `cargo clippy --target aarch64-apple-darwin`，并取消同组旧任务。检查范围由目标 triple 决定，与主机系统无关；放在 Linux 上是因为 macOS runner 常因容量排队。

三条工作流都把 `permissions` 限定为 `contents: read`。全部 action 固定到完整 commit SHA，版本写在行尾注释里，季度审查时手工更新，不接 Dependabot；盘点清单见[技术栈](../architecture/tech-stack.md)的「依赖约束」。

CI 当前未接入 `cargo audit`；nextest 与 commit-lint 已接入，检查分层见[测试分层](testing.md)。

## 发布分层与约束

- L2 PR CI 是当前唯一阻塞层：fmt、clippy 与 test 失败即阻塞；CI 全绿不等于授权合并，合并必须用户明说。
- L3 nightly 不阻塞任何人；nightly 的 fps 步骤只采数不判红，构建或测试红时开跟踪票，不就地放宽。
- L4 release 只在打 tag 时运行；目标是干净的双架构构建、NSIS 安装包校验、静默安装、卸载与升级冒烟。
- 打标签与发布需要用户明确要求；docs-only 改动允许直接推 main，其余按一票一 PR 经用户授权与守门脚本合并，规则见 [Commit 规范](../coding-standards.md#commit-规范)。
- 更新通道只保留单一稳定通道；alpha、beta 等预发布通道需要时另立 ADR。
- Windows 代码签名：测试构建不签名，签名方案在首次公开发布安装包前另行确定。更新包验签独立于代码签名且不可省略，公钥随应用发布，私钥不入库、不进日志或构建产物。详见 [ADR-0005](../adr/0005-packaging-and-update.md) 与[签名](signing.md)。
- 安装包格式、更新插件、发布源与 `latest.json` 等载体、版本号与变更日志流程、密钥存储位置另立 ADR；当前没有可执行的版本号脚本或发布命令。

## 当前缺失

- `scripts/build.mjs`、打包脚本与 NSIS 安装脚本均未实现。
- 更新检查与更新来源未实现，见[更新](../guide/settings/updates.md)与[签名](signing.md)。
- 发布工作流目前只是占位，不能用来产出安装包；在实现并验证前，不把它视为可用发布通道。

## 相关页面

- [测试分层](testing.md)：L0–L4 的检查与命令来源
- [构建](build.md)：workspace、profile 与构建命令
- [签名](signing.md)：代码签名与更新包验签的当前状态与待定事项
