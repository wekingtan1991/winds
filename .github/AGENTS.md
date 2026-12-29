# .github/ 工作流规则

- `workflows/ci.yml`：L2 PR CI——`cargo fmt --all -- --check`、`cargo clippy --workspace --all-targets -- -D warnings`、`cargo nextest run --workspace`（nextest 版本锁在 ci.yml）；另有 macOS target 的 clippy（在 `ubuntu-latest` 上运行，只检 `winds-core`、`winds-view-logic`、`winds-app`；检查范围由目标 triple 决定，与主机系统无关，放在 Linux 上是因为 macOS runner 常因容量排队）、`commit-lint` job（校验 PR 内提交信息与 PR 标题，调用与本地 `commit-msg` 钩子相同的脚本；区间取 `origin/<base>..<PR 头提交>`，因为 `pull_request` 检出的 HEAD 是 GitHub 合成的测试合并提交）与 `docs-lint` job（`node scripts/secret-scan.mjs`、`node scripts/selftest.mjs`、`node scripts/workflow-lint.mjs` 加全量文档检查）。
- `workflows/nightly.yml`：L3 nightly——`cargo build --release --workspace`、`cargo test --workspace`、fps 采数观测（生成 typical-500 夹具后跑 `ui-smoke.mjs`，不传 `--criterion`，退出码 2 是设计内的「无判定」，按成功处理、只留痕不判红）与 `external-links` job（`node scripts/external-links.mjs`，`continue-on-error: true`，只报警不阻塞）；probe 全套与 `cargo audit` 待接入票补。
- `workflows/release.yml`：L4 release 占位——当前只 echo；NSIS 安装 / 卸载 / 升级冒烟尚未实现。
- nextest 与 commit-lint 已接入：nextest 版本锁在 ci.yml（0.x 精确锁版，季度审查范围）；commit-lint 校验规则在 `scripts/lib/commit-lint.mjs`，type 表镜像 `docs/coding-standards.md` 的「Commit 规范」。`cargo audit` 仍待接入票补；改 workflow 前读 `docs/development/testing.md`，改完先跑 `node scripts/workflow-lint.mjs <文件>`。workflow 写错时 GitHub 只在推送后报一句不透明的「workflow file issue」，连该 workflow 自己的 CI 都跑不起来，所以本地先查。
- 触发方式：CI 在 `pull_request` 与 push 到 main；nightly 定时 03:00 UTC + 手动；release 在 `v*` tag 与手动。
- 三条 workflow 都把 `permissions` 限定为 `contents: read`，不随仓库默认的 token 权限走；某个 job 确实需要更多权限时在 job 上单独声明，并在 PR 里写明用途。
- 全部 action 固定到完整 commit SHA，行尾注释版本号，不写 tag；这条由 `node scripts/workflow-lint.mjs` 机器检查，它同时查「一行写了两个映射」这类 YAML 语法错误，但不是完整的 YAML 解析器，完整校验仍以 GitHub 为准。更新纳入季度审查时手工改三个 workflow 里的 SHA，不接 Dependabot（盘点清单见 `docs/architecture/tech-stack.md` 的「依赖约束」）。`actions/checkout` 与 `actions/setup-node` 用不依赖 Node.js 20 的大版本。
- 不在 workflow 里写密钥或用户数据；release smoke 尚未实现，不要当作已有能力。
