# 开发指南

本页说明 Winds 的开发环境要求、常用命令、按改动运行检查、Git 钩子、模块依赖环与开发版重建方式。尚未接入的命令与工具会在文中明确标注。

## 环境要求

在 Windows 上开发，需要以下工具：

- Rust：MSVC 工具链，实际版本见 `rust-toolchain.toml`，最低版本见 `Cargo.toml` 的 `rust-version`。
- Node.js：版本见 `.node-version`。
- Visual Studio 的 C++ 生成工具：提供 MSVC 链接器与 Windows SDK。
- Windows PowerShell：使用系统自带版本，不依赖 pwsh。
- 仓库钩子：克隆后执行一次 `git config core.hooksPath .githooks`，职责与例外见[Git 钩子](#git-钩子)。

只需 `x86_64-pc-windows-msvc` target。使用 macOS target 做分层检查前，运行 `rustup target add aarch64-apple-darwin`。工具链与环境坑的细节见[开发环境](environment.md)与根 `AGENTS.md` 的「环境与工具」。

## 常用命令

下表列出当前骨架可运行的命令，均在仓库根目录运行。

| 命令 | 用途 |
| --- | --- |
| `cargo check --workspace` | 编译检查 |
| `cargo check -p winds-core -p winds-view-logic` | 内环编译检查，不检查宿主 |
| `cargo test --workspace` | 全部测试 |
| `cargo fmt --all -- --check` | 格式检查 |
| `cargo clippy --workspace --all-targets -- -D warnings` | Lint，警告即错误 |
| `cargo run -q -p winds` | 运行产品窗口宿主；带 `--perf-probe` 时运行帧计时探针 |
| `node scripts/verify.mjs <文件…>` | 按改动文件映射最小检查集 |
| `node scripts/verify.mjs --plan <文件…>` | 只列出要运行的检查，不运行 |
| `node scripts/docs-lint.mjs <文件…>` | 文档检查（结构、导语、链接、禁词与表格数据行数）；无参数时检查全部文档，每次调用同时核对场景登记表与漂移 |
| `node scripts/locale-check.mjs [<文件…>]` | 文案校验：格式、重复键、键格式、占位符与双语音键位及占位符对齐；无参数时检查全部文案 |
| `node scripts/scenario-registry.mjs` | 核对 22 场景登记表、基线一致性与两类 Rust 测试漂移 |
| `node scripts/external-links.mjs [--dry-run]` | 外链检查；只挂 nightly 报警，`--dry-run` 只收集与去重，不发网络请求 |
| `node scripts/selftest.mjs` | 脚本自检：各 lint 引擎、文案校验引擎、secret-scan 引擎与 verify 映射 |
| `node scripts/commit-lint.mjs <消息文件…>`、`--git-log <范围>`、`--title <文本>` | 校验提交信息符合 Conventional Commits；作者邮箱非 GitHub noreply 时只输出警告，退出码保持 0 |
| `node scripts/ps1-ascii.mjs <文件…>` | 校验 PowerShell 脚本为纯 ASCII |
| `node scripts/workflow-lint.mjs [<文件…>]` | 检查 workflow 文件：不做 YAML 解析，只查推送后 GitHub 才报错的写法与未固定 SHA 的 action；无参数时检查全部 workflow |
| `node scripts/secret-scan.mjs [<文件…>]`、`--staged`、`--diff <范围>`、`--history`、`--message <文件>` | 敏感信息扫描；无参数时扫描全部已跟踪文件与未忽略文件的文件名和内容，`--staged` 扫暂存区内容与路径，`--diff` 扫区间内提交新增的行与涉及路径，`--history` 遍历所有引用可达提交的元数据、历史路径与去重后的 blob（仅本地按需运行），`--message` 只扫提交说明内容（供 `commit-msg` 钩子）；额外身份字面量见下方说明 |
| `node scripts/module-cycles.mjs` | 检查 crate 顶层模块之间的依赖环 |
| `node scripts/manifest-longpath.mjs [<exe>]`、`--check [<exe>]` | 把 `longPathAware` 合入目标 exe 内嵌清单（保留 PerMonitorV2 与 SegmentHeap，含自检）；`--check` 只校验；`dev-watch` 构建成功后自动执行，语义边界见[路径与标识](../architecture/core/paths.md) |
| `start.bat` | 启动 dev-watch 的自动重建循环 |
| `node scripts/dev-hold.mjs on [原因]`、`off`、`status` | 暂停、恢复或查看自动重建 |
| `node scripts/stage-part.mjs <文件>` | 列出或暂存单个文件的部分 hunk，不改工作区 |
| `node scripts/worktree.mjs add <票号> <短名>`、`remove <票号>` | 独立工作树助手：在主仓库兄弟目录建工作树与分支，打印该工作树用的 `CARGO_TARGET_DIR` 与 `WINDS_TEST_ID`；仅主工作树被占用或多窗口手动并行时使用，用完后移除 |
| `node scripts/pr-merge-gate.mjs <check\|authorize\|review\|merge> …` | 自动合并守门入口：`check <PR号>` 查闸门、`authorize <票号>` 写本地单票授权、`review` 发绑定 head 的评审标记、`merge <PR号>` 验授权与全局锁后执行 squash |
| `node tools/dev/clean-temp.ps1 [-DryRun]` | 清理 `.scratch/` 一次性产物，保留 README 与 `dev-hold` 暂停标记 |
| `powershell.exe -NoProfile -ExecutionPolicy Bypass -File tools/perf/perf-check.ps1 -Layer experience -Criterion frameWork` | 本地性能检查：`-Layer experience\|regression\|arch` 选层；experience 层跑真实列表探针且另接受 `-Criterion pageFill`，regression 层对照本地滚动基线判三态，arch 层临时生成超规模夹具测两档增量并自动清理 |
| `powershell.exe -NoProfile -ExecutionPolicy Bypass -File tools/perf/new-fixture.ps1` | 生成 typical-500 夹具；`-Profile arch` 生成临时超规模基准夹具，`-Remove` 清理 |
| `node tools/winds-probe/ui-smoke.mjs --steps <步骤文件>` | 按步骤文件驱动隔离探针实例，当前支持 `frame-timing`、`experience`、`product-window`、`behavior` 与 `arch-scale` 步骤 |
| `node tools/perf/frame-timing.mjs <trace.json…>` | 打印已有 trace 的各口径帧计时判定 |
| `node tools/perf/regression.mjs <generate\|check\|reset\|judge> --criterion frameWork` | 回归层滚动基线：录制、判定（未回退自动滚动）、留痕重设与重判既有 trace |

敏感信息扫描的额外身份字面量（如历史私人邮箱）通过 `WINDS_SECRET_SCAN_IDENTITIES` 环境变量（换行、逗号或分号分隔）或未跟踪的 `.scratch/secret-scan-identities.txt` 逐行配置；可用 `WINDS_SECRET_SCAN_IDENTITIES_FILE` 指向其他未跟踪文件，默认配置文件若被 Git 跟踪会直接拒绝运行。配置值只做运行时匹配，不写进仓库脚本、测试或文档。

## 按改动运行检查

`node scripts/verify.mjs <文件…>` 按改动文件映射最小检查集，规则定义在 `scripts/lib/verify.mjs` 内；无自动检查的改动会输出对应的手工核对提示。当前映射如下：

| 改动文件 | 运行的检查 |
| --- | --- |
| 任意文件，每次调用的第一步 | `node scripts/secret-scan.mjs`，无参数时扫描全部已跟踪文件与未忽略文件的文件名和内容 |
| `crates/` 下的 Rust 文件 | `node scripts/module-cycles.mjs` 与 `cargo test -p <crate>`，仅识别 `winds-core`、`winds-view-logic`、`winds-app` |
| `src-gpui/` 下的文件 | `node scripts/module-cycles.mjs` 与 `cargo check -p winds` |
| `docs/` 下的 `.md` 与根 `README.md` | `node scripts/docs-lint.mjs`，并提示手工核对项 |
| `locales/` 下的 `.json` 文件 | `node scripts/locale-check.mjs <文件…>`，并检查对端语言同名文件 |
| 各级 `AGENTS.md`、`GLOSSARY.md`、`locales/` 下的 `.md` 与未被映射的路径 | 无自动检查；输出对应的核对提示 |
| `.githooks/` 下的钩子垫片 | 无自动检查；输出核对提示，逻辑在 `scripts/git-hooks.mjs` |
| `scripts/module-cycles.mjs` | `node --check`、`node scripts/selftest.mjs` 与 `node scripts/module-cycles.mjs` |
| `scripts/` 或 `tools/` 下的其余 `.mjs` 文件 | `node --check <文件>`，并运行 `node scripts/selftest.mjs` |
| `scripts/` 或 `tools/` 下的 `.ps1` 文件 | `node scripts/ps1-ascii.mjs` |
| `.github/workflows/` 下的 `.yml` 文件 | `node scripts/workflow-lint.mjs` |
| `Cargo.toml`、`resources/` 下的文件 | `cargo check --workspace` |

传入 `--plan` 时只打印映射结果，不执行命令。外链检查 `node scripts/external-links.mjs` 不在此映射内，只在 nightly 运行并报警。新增目录或新增文件类型时，需要同步更新 `scripts/verify.mjs` 的映射。CI 与发布层级的完整说明见[测试分层](testing.md)。

## Git 钩子

仓库在 `.githooks/` 放三个 sh 垫片，逻辑在零依赖的 `scripts/git-hooks.mjs`。`core.hooksPath` 不随仓库入库，每个克隆执行一次启用命令：

```powershell
git config core.hooksPath .githooks
```

启用后的行为如下：

| 钩子 | 时机 | 检查内容 | 被拦下时 |
| --- | --- | --- | --- |
| `commit-msg` | 提交信息写入历史前 | 提交信息符合 Conventional Commits；用 `secret-scan` 扫描提交说明；作者邮箱非 GitHub noreply 时打印警告但不拦截；merge 提交跳过 | 按提示改写信息后重新提交 |
| `pre-commit` | 提交写入历史前 | 对暂存区内容与路径运行 `node scripts/secret-scan.mjs --staged`（含拒绝带 `tEXt` / `iTXt` / `zTXt` / `eXIf` 元数据块的 PNG），对暂存的 `.mjs` 做 `node --check`、`.ps1` 做 ASCII 检查；不运行 cargo | 改掉命中的内容后重新暂存 |
| `pre-push` | 推送传输前 | 对 `<远端>..<本地>` 区间的改动文件运行 `node scripts/verify.mjs`，对区间内新增的行与涉及路径运行 secret-scan；直推 `main` 且含非文档改动时拒绝 | 检查红先修实现；直推被拒改为推送分支并开 PR |

- 钩子按暂存区与提交区间取内容，不看工作区：只暂存了一部分的文件按将要提交的内容检查。推送新分支时，区间起点取与 `origin/main` 的分叉点。
- 垫片需要 `node` 在 `PATH` 上。从找不到 Node 的图形工具提交会明确报错，不会静默放行；此时改在配好环境的终端提交。
- 钩子拦下时改内容，不绕过。`--no-verify` 只用于向空远端的首次推送（没有基线可比，`pre-push` 会把全部文件当作本次改动），并在提交或 PR 说明里写明原因。
- `git revert` 生成的默认信息不合规范，会被 `commit-msg` 拦下；用 `git revert --no-commit` 后手写信息提交。

## 模块依赖环

`node scripts/module-cycles.mjs` 检查各 crate 顶层模块之间的依赖环，覆盖 `crates/*` 与 `src-gpui`。

脚本的做法如下：

- 读取每个 crate 根部的 `lib.rs` 或 `main.rs`，收集顶层 `mod` 声明，定位到对应的 `name.rs` 或 `name/mod.rs`。
- 递归读取模块文件（含子目录）中的 `crate::<模块名>` 引用，建立顶层模块之间的有向图。
- 从各模块做深度优先遍历，发现环时输出 `cycle in <crate>: A -> B -> A` 并以退出码 1 结束。

每个 crate 正常时输出 `ok (N top-level modules)`。注意脚本按文本匹配 `crate::<模块名>`：在 `frontend` 内部写 `crate::frontend::…` 也会构成自环 `frontend -> frontend`，模块内引用请用 `self::` 或 `super::` 相对路径。脚本基于文本匹配，不做完整语法与错误分析，结果作为依赖结构的下限；要新增跨模块依赖时先跑此脚本。存在环时把共用类型移到更低层模块或反向依赖一个方向，不把环写进基线。`crates/` 与 `src-gpui/` 下文件以及 `scripts/module-cycles.mjs` 的改动已由 `verify.mjs` 自动映射到该检查。

## 开发版与自动重建

`start.bat` 调用 `node scripts/dev-watch.mjs`：

- 监听 `crates/`、`src-gpui/`（递归）的文件变化与 `Cargo.toml`，忽略路径中包含 `target` 或 `.scratch` 的事件。
- 变更事件后等待约 300 ms 再执行 `cargo build -p winds`，避免同一批保存触发多次构建。
- 构建进行中收到新变更时记录 `pending`，本次构建结束后再调度一次构建。
- 当前构建的是产品窗口宿主，构建完成后不会自动启动或显示窗口；需手动运行 `cargo run -p winds`，窗口生命周期由宿主负责。

### 暂停自动重建

一次改动涉及多个文件，或中途无法编译时，先暂停自动重建，改完后再恢复：

```powershell
node scripts/dev-hold.mjs on 修改跨模块类型
node scripts/dev-hold.mjs status
node scripts/dev-hold.mjs off
```

暂停状态保存在 `.scratch/dev-hold`，内容为写入时间与原因。文件存在时 `dev-watch` 不执行构建并把变更记为待处理；文件删除后，`dev-watch` 在 500 ms 轮询中发现状态解除，随后调度一次构建。

## 文档

文档规范见[文档规范](docs-style.md)，全部文档入口见 `docs/README.md`。`node scripts/docs-lint.mjs` 检查标题结构、导语、链接与禁词，自动与手工检查的分工见文档规范的「检查方式」；脚本管不到的事实、格式语义与排版仍需手工核对。

编码规则见[编码规范](../coding-standards.md)；架构与模块边界见[架构](../architecture/README.md)；发布与 CI 的规则见[测试分层](testing.md)与[发布](release.md)。

## 尚未接入

以下能力尚未实现，不要在文档或脚本中当作可用命令使用：

- 回归层滚动基线与架构层两档增量判定已落地（`perf-check.ps1 -Layer`、`tools/perf/regression.mjs`）；跨环境（VM、独立环境）的对照设施仍待后续票。nightly 已接入 fps 采数观测（不判红），判据判定仍用本地 `tools/perf/perf-check.ps1`。
- `cargo audit` 外部检查工具；评估结论见[安全](security.md)的「依赖与供应链」，当前未接入 CI。当前工作流运行 fmt、clippy、nextest、commit-lint、macOS target clippy、敏感信息扫描、workflow 检查与文档检查。
- 文件操作、右键菜单、导航窗格与多标签页等真实文件管理界面其余部分；GPUI 依赖已按 ADR-0001 接入，主题、表格动画、帧计时探针、产品窗口宿主、单窗格三区骨架、分页列表与地址栏导航已落地，其余界面随实现票完成。

新增工具或命令时，同步更新本页、`package.json` 的脚本入口（如需要）与 `verify.mjs` 的映射。
