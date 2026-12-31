# AGENTS.md

给在本仓库工作的 AI 代理看的规则与经验。面向人的说明在 `README.md` 和 `docs/`（索引：`docs/README.md`），这里不重复。本文件只放处处适用的规则；改动下列目录中的文件之前，先读该目录的 AGENTS.md：

- `crates/winds-core/AGENTS.md`：文件操作、分页枚举与撤销语义
- `crates/winds-view-logic/AGENTS.md`：选区、键盘、列定义与布局数学
- `crates/winds-app/AGENTS.md`：用例编排与端口 trait
- `src-gpui/AGENTS.md`：原生宿主、窗口与界面
- `docs/AGENTS.md`：文档的组织、写法与索引维护
- `scripts/AGENTS.md`：胶水脚本的写法与验证
- `tools/AGENTS.md`：窗口探针、性能夹具与开发工具
- `locales/AGENTS.md`：文案源语言与翻译规则
- `resources/AGENTS.md`：设计 tokens 真相源
- `.github/AGENTS.md`：工作流触发方式与 action 版本

## 项目

Winds 是 Windows 文件管理器：Rust + GPUI Kit 原生界面。`winds-core` 管文件操作与 undo，`winds-view-logic` 管选区 / 键盘 / 列定义 / 布局数学（纯逻辑、不起窗口），`winds-app` 管用例编排与端口 trait，`src-gpui` 是原生宿主。范围见 `docs/specs/feature-baseline.md`；路线图见 `docs/roadmap.md`，进度与执行序在 Linear（阶段标签 `phase:<阶段名>` 与界面的手动排序）。

当前骨架已落地，大部分业务模块为占位：`cargo test --workspace`、`cargo check --workspace`、`cargo fmt --all -- --check`、`cargo clippy --workspace --all-targets -- -D warnings`、`node --check scripts/verify.mjs` 已实测通过。`src-gpui` 的 GPUI 接入与模块落地现状以 `docs/development/gpui.md` 为准；未实现的命令不捏造运行结果。

## 公开仓库与内部流程

仓库公开可见，`AGENTS.md`、`docs/` 与 `docs/agents/` 都是公开内容，只写可公开的技术事实与协作约定，不写内部账号、凭据、价格或未公开的计划。Linear 票、阶段标签、界面手动排序与合并守门属于维护者内部流程，细节只保留在本文件与 `docs/agents/`，不扩散到其他公开文档。Issues 由维护者手动 triage 进 Linear，不配自动同步；外部代码 PR 暂不接受，由维护者关闭。

## 硬性约束

- **合并须用户授权**：全走 PR，CI 全绿本身不等于授权合并；用户在票会话发出开工口令（「下一票」或「做 WND-xx」）或明确要求合并即构成本票合并授权，由 `node scripts/pr-merge-gate.mjs` 核验本地一次性授权与守门闸门后执行 squash，不手工绕过。仅 docs-only 改动允许直接推到 main。
- 需用户逐项拍板：进阶段 / 改 wedge / 止损、当前阶段加票或换票、新增依赖、改 ADR、改红线，以及发版 / 打 tag / 删数据 / 改 Linear 结构 / 动本仓库以外的项目。
- 当前阶段内的票可自主完成写码 / 测试 / 文档 / 开 PR / CI 红自修（合并按上述授权规则经守门执行）。P 级（P0–P3）是票的紧急度，与 T 级权限正交。
- 0.x 依赖必须精确锁版（`=x.y.z`）+ 季度审查 + 退出条件（ADR-0001）；禁止 `^` / `~`。`gpui-kit` 1.x 已转常规依赖管理（仍精确锁版并季度审查），`gpui` 0.3.x 继续按 0.x 治理；接入前仍需用户拍板。
- **架构红线**：禁一次性返回整目录；分页、过滤、排序、排序键快照都在 `winds-core`，视图层只持可见窗口；监听只声明 `DirTarget`。**路径只在 Rust 拼**：视图层只传逻辑标识 + 操作意图，不传路径字符串。细则见 `docs/coding-standards.md` 的「架构红线」与各 crate 的 AGENTS.md。
- 代码规范以 `docs/coding-standards.md` 为 code-review「Standards 轴」的唯一依据。
- 按改动面选择证据：功能缺陷优先用现有复现 / 日志 / 相关测试；性能结论须有测量依据；视觉问题用窗口捕获核对实际画面。文档、注释和静态文案改动按「验证范围与频率」核对。
- 开工前先看 `git status` 与 `git diff`：以当前工作区为准，识别其他人或其他代理尚未提交的改动，不要悄悄覆盖；构建在没碰过的符号上失败，通常是别人的改动正写到一半，稍后重试或在独立工作树里构建。
- 破坏性变更（删数据、改 Linear 结构、动本仓库以外的项目）每次都要先征得用户同意；一次同意只对那一项有效。推送、打标签和发布要等用户明确要求。
- 撞灯即停：留存反面证据（改 wedge 不堆功能 / alpha 依赖失控 / 需改 ADR 或预算），记入 `docs/known-issues.md` 并上报。
- 范围冻结：阶段开工时锁定票集，新票一律 Backlog，不带阶段标签，当前阶段收口前不得开工下一批。
- 顺序是状态，不是文档：执行序只在 Linear 界面的手动排序，禁写进 issue 正文或散文式「修订 N」。

## 权限与闸门（T0 / T1 / T2）

| 层 | agent 可自主动作 | 需用户明说 |
|---|---|---|
| T0 | 当前阶段内的票：写码 / 测试 / 文档 / 开 PR / CI 红自修；已获本票授权时经守门合并 | 未获本票授权的合并 |
| T1 | 当前阶段加票 / 换票、新增依赖、改 ADR、改红线 | 逐项拍板 |
| T2 | 发版 / 打 tag、删数据、改 Linear 结构、动本仓库以外的项目 | 逐项拍板 |

## 不要打扰正在使用的桌面

开发机可能同时有人在用。仓库脚本清单以 `scripts/AGENTS.md` 与 `tools/AGENTS.md` 为准；探针测试标识与清理逻辑见 `tools/AGENTS.md` 与 `docs/development/gpui/`。

- 不要把窗口调到前台、抢焦点，也不要截取整个桌面或桌面复制录屏；要看 Winds 只抓它自己的窗口。
- 启动测试实例须用独立标识与隐藏启动、不激活地显示；结束时清理 `%APPDATA%\Winds\instances\<标识>` 与 `%LOCALAPPDATA%\Winds\instances\<标识>`。不换标识的实例与已安装版共用单实例锁和设置。
- 可能显示界面的操作（外壳处理、文件关联、浏览器）先单独试一次，确认安静后再重复，次数尽量少，并清理临时注册的条目。
- 不要改机器上真实的系统设置（启动项、服务等）；需要测试用临时条目，测完清理。
- 保留开发者自行启动的开发实例（`start.bat` 启动的 `scripts/dev-watch.mjs` 重建循环）。可以改监视范围内的源文件，由 `dev-watch` 自动重建。一次改动涉及多个文件、中途无法编译或画面只完成一半时，动手前运行 `node scripts/dev-hold.mjs on <原因>`，改完并自查后运行 `node scripts/dev-hold.mjs off`。
- 自己启动的实例用完就关；测试控制只使用隔离标识。

## 构建与界面核对

- 开发构建用 `cargo build -p winds`；GPUI 接入与模块落地现状见 `docs/development/gpui.md`。release 构建与耗时说明待后续票补。
- 界面改动须核对实际画面，不凭想象：用 `tools/winds-probe/ui-smoke.mjs --steps <步骤文件>` 跑受影响步骤（当前支持 `frame-timing`、`product-window` 与 `behavior` 步骤，见 `docs/development/gpui/probe.md`），并遵循 `tools/AGENTS.md`。
- 不改变画面的改动可用改动前后截图对照：对受影响的 `behavior` 步骤用 `--update-baseline` 更新基线并核对 `runN.diff.png`（基线按窗口缩放档位分档，见 `tools/AGENTS.md`）。
- 完整检查入口与各层命令见 `docs/development/testing.md`；本地验证按「验证范围与频率」执行，不每次全量。

## 验证范围与频率

按改动的实际影响选择最小且充分的验证，同一批改动收敛后集中执行一次；不做每次全量。

| 改动 | 默认验证范围 |
|---|---|
| 文档 / `AGENTS.md` / 注释 | 核对差异、事实与本次新增或修改的链接；`docs/` 与根 `README.md` 改动跑 `node scripts/docs-lint.mjs`；无需构建、代码测试或截图 |
| locales 文案 | `node scripts/locale-check.mjs`；影响排版才看相关界面 |
| 局部 Rust 逻辑（core / view-logic） | `cargo test -p <crate>`，按需 `cargo check` |
| 界面样式 / 布局 | 复用 dev 构建，核对受影响画面与相关 probe 步骤 |
| 广泛变更 / 发布前 | 才跑完整的提交前清单（fmt、clippy、全量测试） |

- `node scripts/verify.mjs <文件…>` 按文件映射最小检查集（`--plan` 只列不跑），已实测；每次调用先对全部已跟踪文件跑一次 `node scripts/secret-scan.mjs`，再按当前映射：`crates/` 下 Rust 改 → `node scripts/module-cycles.mjs` 加 `cargo test -p <crate>`，`src-gpui` → `node scripts/module-cycles.mjs` 加 `cargo check -p winds`，`scripts/module-cycles.mjs` → `node --check` 加 `node scripts/selftest.mjs` 加 `node scripts/module-cycles.mjs`，其余 `scripts/`、`tools/` 下 `.mjs` → `node --check` 加 `node scripts/selftest.mjs`，`scripts/`、`tools/` 下 `.ps1` → `node scripts/ps1-ascii.mjs`，`.github/workflows/` 下的 `.yml` → `node scripts/workflow-lint.mjs`，`Cargo.toml`、`resources/` → `cargo check --workspace`，`docs/` 与根 `README.md` → `node scripts/docs-lint.mjs`，`locales/` 下 `.json` → `node scripts/locale-check.mjs`，其余文档与各级 `AGENTS.md` → 无自动检查、脚本输出手工核对提示。新增目录时同步改脚本映射。
- 已有检查覆盖当前改动时复用结果；后续只改文档、注释或提交信息时不重跑代码检查。完整检查只用于用户明确要求全检、正式发布前，或公共接口 / 数据格式 / 依赖 / 构建链广泛变更。
- 验证通过后即可收尾，回复简要说明实际完成的验证及与本次改动直接相关的遗漏。

## 提交

- 完成与改动范围相符的验证后可直接提交到当前分支，不必先征得用户同意；合并按「硬性约束」的本票授权规则执行。
- 提交信息用 Conventional Commits，格式见 `docs/coding-standards.md` 的「Commit 规范」；按改动实际性质选 type，不一律写 feat 或 chore：修缺陷 fix、纯性能 perf、只改文档 docs、新能力 feat，跨几类时按类拆提交。
- 首行写用户能看懂的变化；正文补充原因、影响与必要的实现细节。常规检查、测试或构建通过结果不写入提交信息。
- 不兼容改动（数据格式、协议、删除功能或快捷键、命令行参数）在首行冒号前加 `!`，并写 `BREAKING CHANGE:` 页脚。
- 需要把同一文件的不同改动拆进多个提交时，用 `node scripts/stage-part.mjs <文件>` 列出各 hunk，再 `node scripts/stage-part.mjs <文件> <块号,…>` 只暂存选中块；它不改动工作区。提交前用 `git diff --cached` 核对暂存内容。
- **一票一 PR**：一张票对应一个分支、一个 PR、一次 squash（trunk-based + 短命分支 ≤1 天），不拆 PR 栈、不设固定行数上限；分支命名与垂直切片要求见 `docs/coding-standards.md` 的「Commit 规范」。
- **一票一会话**：每张票（spike 亦同）在专用新会话里完成，一个会话只做一张票；收口以 Linear 状态改为 Completed 与 GitHub PR 合入为准，不写票评论（票正文规格与 0 评论纪律见 `docs/agents/issue-tracker.md`）。
- **「下一票」口令与单票预授权**：收到「下一票」或「做 WND-xx」按 `docs/agents/issue-tracker.md` 在 Linear 查状态与 `blocks` 前置并改 `In Progress` 认领；开工口令即本票合并授权，认领后运行 `node scripts/pr-merge-gate.mjs authorize <票号>` 写本地一次性授权（不写 Linear 评论）。
- **开发目录与并行边界**：默认在主工作树目录开发——确认 `git status` 干净后基于最新 `origin/main` 切 `<票号>-<短名>` 分支，共享主目录 `target/` 热缓存，不每票新建 worktree；仅主工作树被占用或不干净、或手动多窗口并行写不同票时用 `worktree.mjs add` 隔离（Agent 写码窗口同时不超过 2 个，不自建并行 Worker 池）。合入后切回 `main` 快进 `origin/main`、删已合本地分支、保持工作区干净，`target/` 保留复用；临时 worktree 用 `worktree.mjs remove` 连工作树清理，不在主工作树删共享 `target/`。
- **开 PR 前自检与中断条件**：开 PR 前先跑 `node scripts/verify.mjs <本次改动文件…>` 全绿再推送；评审规则（低风险免独立评审、代码改动一次独立评审包裹、一次列全与复审限增量）见 `docs/coding-standards.md` 的「代码评审」。仅在以下情况中断停下汇报：① 方向歧义或 T1 事项待用户拍板（票正文顶部写一行 `> 待拍板` 后暂停）；② CI、测试或评审自修连续 3 轮仍失败；③ `blocks` 前置未合入或 rebase 语义冲突解不动；④ 用户喊停或本票完成（简报一屏内）。
- docs-only 改动允许直推 main（范围见 `docs/coding-standards.md` 的「Commit 规范」）；CI 红先修实现再重跑，连续 3 轮不绿停下上报。
- 仓库钩子需要每个克隆启用一次：`git config core.hooksPath .githooks`。commit-msg 校验提交信息、用 secret-scan 扫提交说明，非 noreply 作者邮箱只打印警告不拦截；pre-commit 扫暂存区（含文件名与 PNG 文本元数据块），pre-push 推送前验证并拒绝含非文档改动的直推；被拦下时改内容，`--no-verify` 仅限 `docs/development/README.md`「Git 钩子」列出的场景。

## 日志与隐私

- 日志会附在公开缺陷报告里：不要写入进程命令行、凭据、URL 参数、账户名、文件内容或未经筛选的异常原文。
- 日志路径为 `%LOCALAPPDATA%\Winds\logs\`；门面为 `tracing`，普通档 `info`、诊断档（`--diagnostics`）`debug`，脱敏由日志格式化层统一出口，细则见 `docs/development/security.md` 的「日志与隐私」。文件路径不得进入日志、遥测或错误文案；后端错误对象内部可保留路径供本地诊断，用户可见错误只给摘要。
- 提交进仓库的内容（文档、AGENTS、注释、模拟数据）不描述开发者自己的机器与使用习惯：不写用户名、用户目录、装了哪些软件、后台在跑什么、真实序列号 / MAC / IP。验证环境的硬件规格可以写；模拟数据用虚构值。
- `scripts/secret-scan.mjs` 扫文件内容、文件名与路径、提交说明与历史提交元数据，并拦截带 `tEXt` / `iTXt` / `zTXt` / `eXIf` 元数据块的 PNG；额外身份字面量只从环境变量或未跟踪的 `.scratch/secret-scan-identities.txt` 读取，不写进仓库；`--history` 全引用历史扫描仅供本地按需运行。非 noreply 作者邮箱只警告不拦截，本地钩子与 CI `commit-lint` 退出码均为 0。

## 性能测量

- 修改帧调度、动画、绘制路径、缓存或采样频率等影响持续开销的逻辑时，用窗口探针测量实际呈现帧率、CPU、GPU 与内存；静态布局、字体、数值格式与文案变更默认只核对相关画面，出现性能回归迹象再测量。
- 判据、预算与红线纪律见 `docs/coding-standards.md` 的「性能与阈值纪律」；不得改阈值凑绿。
- 帧计时探针链为 `tools/perf/perf-check.ps1`、`tools/perf/new-fixture.ps1`、`tools/winds-probe/ui-smoke.mjs` 与 `tools/perf/frame-timing.mjs`；判据口径见 ADR-0001、ADR-0006，`-Criterion` 或 `--criterion` 必须显式传入且只接受三判据；测量前读 `tools/AGENTS.md`。
- 架构红线（分页枚举、视图层只持可见窗口）不因测试夹具规模收窄而取消。

## 约定

- 与用户交流（回复、进度说明、报告）用用户语言；代码注释用英文。
- 用户可见文字不写进代码，写进 `locales/`：先写简体中文源文案，再补其它语言。中文界面文案与 README 用书面语，不用第二人称和口语。
- 中文为文档唯一真相源，README 中英并列，不建 docs-en。
- 改了行为（快捷键、设置项、默认值、模块职责）要同步对应中文文档；新增内容前先问：这句话的唯一真相源是不是在别处？是 → 不写，只留指针；会不会随某票完成而过期？会 → 不写，进度归 Linear。

## 环境与工具

- Rust 最低版本见 `Cargo.toml` 的 `rust-version`；仓库用 MSVC 工具链，只装了 `x86_64-pc-windows-msvc` target。用 macOS target 强制分层前须 `rustup target add aarch64-apple-darwin`（clippy `--target` 只需 std，不需链接器）。
- Node 版本见 `.node-version`；使用系统自带的 Windows PowerShell，不依赖 pwsh。工程胶水用零依赖 `.mjs`，不引入 pnpm / node_modules。Windows PowerShell 引号坑：从 Bash 调 PowerShell 被安全策略拦，须用专用工具；传给原生程序的参数里的双引号会被剥掉（把 JS 写进文件再传路径）；无 BOM 的 .ps1 按 ANSI 读取，仓库内 .ps1 一律纯 ASCII（`node scripts/ps1-ascii.mjs` 检查）。
- `gh` 用于代码 / PR / CI，issue 操作走 Linear MCP（见 `docs/agents/issue-tracker.md`）。
- 改源文件用编辑工具；大文件先搜索出行号，用读取工具的偏移与行数只读相关段落，再编辑那一段。不要写脚本按锚点替换：跨许多文件的机械替换才用脚本，且每个锚点必须恰好匹配一次。
- Git Bash 里用 `node -e "…"`、`sed` 或 heredoc 写含反引号、`$` 或反斜杠的文本会被 shell 悄悄改坏；这类脚本先写成文件再运行。Git Bash 的 `/c/…` 路径传给 node 会被当成 `D:\c\…`，传给 node 的路径写成 `C:/…`。不要运行 `python -`，它会一直等待标准输入。
- Cargo 按文件时间判断是否需要重编：用保留原时间的复制来还原文件，会让按另一份内容编出的产物看起来仍是最新；还原后更新文件时间，或用写入的方式还原。
- `findstr /i` 在含中文的 UTF-8 文件上会漏匹配；全库检索写零依赖 `.mjs` 到 `.scratch/` 运行，不把 findstr 的「无命中」当证据。

## 临时文件纪律

- 唯一临时区：`.scratch/<票号或日期>-<用途>/`。仓库根禁止散落文件。
- 一次性产物（payload / 日志 / 截图）收口即删，运行中禁止清。
- 夹具只走 `%LOCALAPPDATA%\Winds\perf-fixtures`，禁止盘符根手建。
- `git status --porcelain` 应干净；出现未跟踪条目先问「是不是我造的」。

## Agent skills

### Issue tracker

Linear 管执行序、优先级、阶段、阻塞与派单，GitHub 管代码与 PR，外部 issue 单向流入 Linear。见 `docs/agents/issue-tracker.md`。

### Triage labels

五个规范角色映射到本项目的标签字符串，见 `docs/agents/triage-labels.md`。

### Domain docs

单上下文布局：根目录 `GLOSSARY.md` 与 `docs/adr/`；布局规则见 `docs/agents/domain.md` 与 `docs/adr/README.md`。

## Skills 闸门

立项拷问 / 需求定稿 / 拆票 / 实现 / 大图规划 / 复盘 / 续接这些节点由用户显式发令，不自行代跑；当前环境未装对应 skill 时按等价流程执行或向用户说明，不自行安装。model-invoked 的（research / tdd / code-review / codebase-design / domain-modeling / prototype / diagnosing-bugs / writing-for-agents / pr）按描述自动调用。
