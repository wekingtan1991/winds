# .github/ 工作流规则

- `workflows/ci.yml`：L2 PR CI——`cargo fmt --all -- --check`、`cargo clippy --workspace --all-targets -- -D warnings`、`cargo nextest run --workspace`（nextest 版本锁在 ci.yml）；另有 macOS target 的 clippy（只检 `winds-core`、`winds-view-logic`、`winds-app`）、`commit-lint` job（校验 PR 内提交信息与 PR 标题，调用与本地 `commit-msg` 钩子相同的脚本；区间取 `origin/<base>..<PR 头提交>`，因为 `pull_request` 检出的 HEAD 是 GitHub 合成的测试合并提交）与 `docs-lint` job（`node scripts/secret-scan.mjs`、`node scripts/selftest.mjs` 加全量文档检查）。
- `workflows/nightly.yml`：L3 nightly 占位——`cargo build --release --workspace` 与 `cargo test --workspace`；fps 门禁、probe 全套与 `cargo audit` 待接入票补。
- `workflows/release.yml`：L4 release 占位——当前只 echo；NSIS 安装 / 卸载 / 升级冒烟尚未实现。
- nextest 与 commit-lint 已接入：nextest 版本锁在 ci.yml（0.x 精确锁版，季度审查范围）；commit-lint 校验规则在 `scripts/lib/commit-lint.mjs`，type 表镜像 `docs/coding-standards.md` 的「Commit 规范」。`cargo audit` 仍待接入票补；改 workflow 前读 `docs/development/testing.md`。
- 触发方式：CI 在 `pull_request` 与 push 到 main；nightly 定时 03:00 UTC + 手动；release 在 `v*` tag 与手动。
- 不在 workflow 里写密钥或用户数据；release smoke 尚未实现，不要当作已有能力。
