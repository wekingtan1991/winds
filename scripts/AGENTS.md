# scripts/ 胶水脚本约定

## 现在有什么

- `verify.mjs`：按文件映射最小检查集，`--plan` 只列不跑；映射纯函数在 `lib/verify.mjs`，无自动检查的改动输出手工核对提示。
- `lib/docs-lint.mjs`：文档 lint 纯引擎，规则与禁词表对齐 `docs/development/docs-style.md` 的「检查方式」。
- `docs-lint.mjs`：文档 lint 入口，无参数时检查 `docs/**/*.md` 与根 `README.md`，各级 `AGENTS.md` 不在范围。
- `lib/commit-lint.mjs`：提交信息校验纯引擎；允许的 type 镜像 `docs/coding-standards.md` 的「Commit 规范」，改 type 表须两处同步。
- `commit-lint.mjs`：提交信息校验入口，支持消息文件、`--git-log <范围>`（跳过 merge 提交）、`--stdin`（管道单条消息）、`--title <文本>` 与 `--title-env <变量>`（PR 标题）；CI 的 commit-lint job 调用它。
- `lib/ps1-lint.mjs`：PowerShell 脚本 ASCII 检查纯引擎；规则背景见 `tools/AGENTS.md`。
- `ps1-ascii.mjs`：ASCII 检查入口；`verify.mjs` 把 `.ps1` 改动映射到这里。
- `selftest.mjs`：脚本自检，覆盖 lint 引擎与 verify 映射，并保证每条 lint 规则至少被一个用例覆盖。
- `module-cycles.mjs`：检查各 crate 顶层模块之间的依赖环，发现环时退出码 1。
- `dev-hold.mjs`：`on [原因] | off | status`，开关 `.scratch/dev-hold`；存在时暂停 dev-watch 重建。
- `dev-watch.mjs`：监听 `crates/`、`src-gpui/`、`Cargo.toml` 的变更并运行 `cargo build -p winds`；`start.bat` 调用它。
- `stage-part.mjs`：列出某文件未暂存的各 hunk，可选暂存指定块（不改工作区）。

## 约束

- 全部脚本为零依赖 `.mjs`，只用 Node 内置模块；不引入 pnpm / node_modules（新增依赖属 T1）。
- 改脚本后至少跑 `node --check <脚本>`；改 `verify.mjs` 映射时用 `node scripts/verify.mjs --plan <样例文件…>` 核对。
- 改 `lib/` 下的引擎或映射后运行 `node scripts/selftest.mjs`；新增 lint 规则时同步 `docs/development/docs-style.md` 的「检查方式」并补自检用例。
- 新增被检查的目录（如新的脚本目录）时同步更新 `verify.mjs` 的映射与说明。
- 写交互式脚本或静默执行破坏性操作都不行；参数错误时退出非 0 并打印用法。
- `stage-part.mjs` 只改 Git index，不改工作区。
