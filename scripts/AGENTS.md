# scripts/ 胶水脚本约定

## 现在有什么

- `verify.mjs`：按文件映射最小检查集，`--plan` 只列不跑；每次调用先跑一次全库 secret-scan；映射纯函数在 `lib/verify.mjs`，无自动检查的改动输出手工核对提示。
- `lib/docs-lint.mjs`：文档 lint 纯引擎，规则与禁词表对齐 `docs/development/docs-style.md` 的「检查方式」。
- `lib/locale-check.mjs`：文案校验纯引擎，核对 JSON 格式、重复键、键格式、占位符语法、双语音键位与占位符对齐；无 I/O，规则见 `docs/development/i18n.md`。
- `locale-check.mjs`：文案校验入口，无参数时扫描 `locales/` 下全部文案文件，传文件时连带检查对端语言同名文件；`verify.mjs` 把 `locales/` 下 JSON 改动映射到该入口。
- `docs-lint.mjs`：文档 lint 入口，无参数时检查 `docs/**/*.md` 与根 `README.md`，各级 `AGENTS.md` 不在范围；每次调用同时核对 22 场景登记表与漂移。
- `lib/scenario-registry.mjs`：场景登记表核对纯引擎，解析功能基线与登记表，检出结构缺失、重复、音视频分支与两类测试漂移；无 I/O。
- `scenario-registry.mjs`：登记表核对入口，扫描 Rust 测试与步骤文件路径并调用纯引擎；CI 的 `docs-lint` job 通过 `docs-lint.mjs` 间接执行。
- `lib/external-links.mjs`：外链检查纯引擎，负责链接收集、去重、排除匹配、状态分类、退避计算与报告渲染；不碰文件系统与网络，排除项集中登记并带理由。
- `external-links.mjs`：外链检查入口，只挂 nightly，不接 `verify` 映射；逐个发 HEAD（被拒退回只取响应头的 GET），带超时、重试与 429 退避；输出只有位置、主机与状态码，不回显查询串。
- `lib/commit-lint.mjs`：提交信息校验纯引擎；允许的 type 镜像 `docs/coding-standards.md` 的「Commit 规范」，改 type 表须两处同步；作者邮箱判定只警告不拦截，非 `*@users.noreply.github.com` 返回告警文案且不回显地址。
- `commit-lint.mjs`：提交信息校验入口，支持消息文件、`--git-log <范围>`（跳过 merge 提交）、`--stdin`（管道单条消息）、`--title <文本>` 与 `--title-env <变量>`（PR 标题）；CI 的 commit-lint job 调用它。消息文件或 `--git-log` 模式检查作者邮箱：非 noreply 只输出警告（本地 stderr，CI 输出 `::warning::`），退出码保持 0。
- `lib/frame-timing.mjs`：探针判定纯引擎，只处理已解析的 trace，不认识窗口与路径：trace 解析（合成 `winds-frame-timing` 与体验层 `winds-experience-timing` 两种）、最近秩百分位与汇总、帧配对、阶段划分、静止标定（不可信时按 60 Hz 兜底并记录原因）、场景四口径测量、体验层墙钟汇总（`firstWindow` / `switch` / `pageFill` 的 p95 与样本数）、补页尾 200 ms 判据、有效性检查与连续 3 次判定；口径定义见 ADR-0006，消费者为 `tools/perf/frame-timing.mjs` 与 `tools/winds-probe/ui-smoke.mjs`。
- `lib/perf-judge.mjs`：回归层与架构层判定纯引擎，层阈值常量单点定义在此（口径见 ADR-0006，改阈值须先经用户批准修订 ADR-0006）；回归层做同机滚动基线比对（`STABLE` / `REGRESSED` / `INVALID` 与 `MEASURE-FAIL`），架构层按两档规模的进程私有内存增量差判规模无关性警戒，无文件 I/O。
- `lib/pixel-compare.mjs`：零依赖 PNG 编解码与像素比对纯引擎，仅接受 8-bit 非隔行 RGB/RGBA，支持单通道容差、最大差异像素数与差异图生成，无文件 I/O；供窗口探针 `behavior` 步骤截图比对使用。
- `lib/ps1-lint.mjs`：PowerShell 脚本 ASCII 检查纯引擎；规则背景见 `tools/AGENTS.md`。
- `ps1-ascii.mjs`：ASCII 检查入口；`verify.mjs` 把 `.ps1` 改动映射到这里。
- `lib/workflow-lint.mjs`：workflow 检查纯引擎（一行两个映射、action 未固定到完整 commit SHA）；不是 YAML 解析器，规则镜像 `.github/AGENTS.md`。
- `workflow-lint.mjs`：检查入口，无参数时检查 `.github/workflows/` 下全部文件；`verify.mjs` 把 workflow 改动映射到这里，CI 的 docs-lint job 也运行它。
- `lib/secret-scan.mjs`：敏感信息扫描纯引擎；凭据规则覆盖常用令牌家族，隐私规则对齐 `docs/development/security.md` 的「日志与隐私」，身份值由调用方运行时传入；另有文件路径字符串扫描、提交元数据（提交说明、作者/提交者姓名与邮箱）扫描、额外身份字面量解析与 PNG `tEXt`/`iTXt`/`zTXt`/`eXIf` 元数据块检测，均无 I/O。
- `secret-scan.mjs`：扫描入口，五种来源：无参数时扫描全部已跟踪文件与未忽略文件的文件名和内容，显式传文件时只扫这些文件，`--staged` 扫暂存区内容与路径，`--diff <范围>` 扫区间内各提交新增的行与涉及路径，`--history` 遍历所有引用可达提交（含远端与 PR 引用）的提交元数据、历史路径并按 blob 哈希去重扫描文件内容（仅供本地按需运行），`--message <文件>` 只扫提交说明内容且不扫路径（供 `commit-msg` 钩子）；额外身份字面量从 `WINDS_SECRET_SCAN_IDENTITIES` 或未跟踪配置 `.scratch/secret-scan-identities.txt`（可用 `WINDS_SECRET_SCAN_IDENTITIES_FILE` 改路径）读取，若配置文件被 Git 跟踪则直接报错。输出只含位置、规则与长度，不回显命中原文，路径命中的位置段同样替换为字符长度；`verify.mjs`、CI 的 docs-lint job 与 git 钩子调用它。
- `lib/git-hooks.mjs`：git 钩子的纯逻辑（docs-only 判定、`pre-push` 输入解析、暂存脚本分组）；docs-only 的定义以 `docs/coding-standards.md`「Commit 规范」为准，改一处须同步另一处。
- `git-hooks.mjs`：钩子入口，由 `.githooks/` 的 sh 垫片按钩子名调用；垫片只做转发，逻辑不写进垫片。`commit-msg` 在提交信息 lint 之外用 secret-scan `--message` 扫描提交说明内容；`pre-commit` 通过 secret-scan 拦截暂存区敏感内容与带文本元数据块的 PNG。
- `selftest.mjs`：脚本自检，覆盖各 lint 引擎、文案校验引擎、secret-scan 引擎（含路径、提交元数据、额外身份与 PNG 元数据检测）、帧计时判定引擎、性能层判定引擎、像素比对引擎、git 钩子纯逻辑、worktree 助手纯逻辑、守门纯引擎与 verify 映射，并保证每条 lint 规则、文案校验规则至少被一个用例覆盖、每条 secret 规则至少有一个正例。
- `module-cycles.mjs`：检查各 crate 顶层模块之间的依赖环，发现环时退出码 1；`verify.mjs` 把 `src-gpui/`、`crates/` 下文件及本脚本映射到该检查。
- `dev-hold.mjs`：`on [原因] | off | status`，开关 `.scratch/dev-hold`；存在时暂停 dev-watch 重建。
- `dev-watch.mjs`：监听 `crates/`、`src-gpui/`、`Cargo.toml` 的变更并运行 `cargo build -p winds`；构建成功后调用 `manifest-longpath.mjs` 合并清单（失败只告警不中断重建）；`start.bat` 调用它。
- `manifest-longpath.mjs`：链接后把 `<longPathAware>true</longPathAware>` 合入目标 exe 的 `RT_MANIFEST` 资源 #1（定位 Windows Kits 最新版 `mt.exe`，保留既有 PerMonitorV2 与 SegmentHeap，重抽取自检，幂等）；`--check` 只校验不写。缺显式目标时默认取 `CARGO_TARGET_DIR`（缺省仓库 `target/`）下 `debug/winds.exe`。`dev-watch` 每次构建成功后调用；纯函数（`inspect_manifest` / `insert_long_path_aware` / `find_mt_exe`）供 `selftest.mjs` 覆盖。
- `stage-part.mjs`：列出某文件未暂存的各 hunk，可选暂存指定块（不改工作区）。
- `worktree.mjs`：单票工作树助手。`add <票号> <短名>` 在主仓库的兄弟目录 `winds-worktrees/<票号>` 基于最新 `origin/main` 建工作树与分支 `<票号>-<短名>`（分支或目录已存在即停下，不覆盖），建 `.scratch/`，最后打印该工作树使用的 `CARGO_TARGET_DIR` 与 `WINDS_TEST_ID`，并列出主工作树里未归类的忽略文件供复查；`remove <票号>` 在工作树无未提交改动且该分支的 PR 已合入（以 PR 状态为准）后移除工作树、本地分支与独立 target。target 根目录依次取环境变量 `WINDS_PARALLEL_TARGET_ROOT`、`%LOCALAPPDATA%\Winds\parallel-gate\config.json` 的 `targetRoot`、该目录下的 `targets\`；机器路径不写进仓库。
- `lib/worktree.mjs`：worktree 助手的纯逻辑（参数、路径推导、播种白名单、忽略文件分类、删除前校验）；无 I/O。
- `pr-merge-gate.mjs`：自动合并守门生产入口。`check <PR号>` 输出 JSON 闸门报告；`authorize <票号> [--ttl-minutes N]` 写本地单票合并授权（默认 120 分钟）；`review <PR号> <pass|changes-requested> <正文文件>` 发绑定当前 head 的 COMMENT 评审（正文第二行写 `winds-review` 标记并核对服务端 `commit_id`）；`merge <PR号>` 先查本地授权，再拿全局排他锁（原子创建、PID 存活探测、每 15 秒刷新心跳），在锁内重读 head（闸门 7）过全部闸门后执行 `gh pr merge --squash --match-head-commit`，确认 MERGED 后消费授权并把结果追加到 `audit.jsonl`。锁、授权与审计文件都在 `%LOCALAPPDATA%\Winds\parallel-gate\`。
- `lib/pr-merge-gate.mjs`：自动合并守门的纯判定引擎（标记解析、闸门 1–7（skip 一律不放行）、合并命令参数、锁占用与 PID 存活判定、本地授权判定）；无 I/O，消费者为 `scripts/pr-merge-gate.mjs`。

## 约束

- 全部脚本为零依赖 `.mjs`，只用 Node 内置模块；不引入 pnpm / node_modules（新增依赖属 T1）。
- 改脚本后至少跑 `node --check <脚本>`；改 `verify.mjs` 映射时用 `node scripts/verify.mjs --plan <样例文件…>` 核对。
- 改 `lib/` 下的引擎或映射后运行 `node scripts/selftest.mjs`；新增 lint 规则时同步 `docs/development/docs-style.md` 的「检查方式」并补自检用例。
- 新增 secret 规则时补一正一反自检用例；自检夹具用运行时拼接构造假令牌，源码里不得出现可被规则命中的字面量。误报用行内 `secret-scan:allow` 豁免，豁免随 diff 可见。新增身份值、PNG 元数据或路径/元数据扫描维度同样补正反用例，私人邮箱与号码只通过运行时配置提供，不写进脚本与测试。
- 新增以 `scenario_case_` 开头的 Rust 测试或实现场景测试时，同步更新 `docs/development/performance/scenarios.md` 的登记表与状态；登记表核对检出「登记但测试不存在」与「测试存在但未登记」两类漂移。
- 改钩子逻辑后运行 `node scripts/selftest.mjs`，并在真实分支上演练对应的拦截（不合规的提交信息、暂存区的假令牌、含非文档改动的直推）；演练用的假令牌运行时生成，收口即删。钩子按暂存区与提交区间取内容，不改成读工作区。
- 新增被检查的目录（如新的脚本目录）时同步更新 `verify.mjs` 的映射与说明。
- 写交互式脚本或静默执行破坏性操作都不行；参数错误时退出非 0 并打印用法。
- `stage-part.mjs` 只改 Git index，不改工作区。
- 外链检查只挂 nightly，不接 `verify` 映射，避免本地与 PR 检查依赖网络；`selftest.mjs` 只用纯引擎夹具覆盖收集、去重、状态分类与排除逻辑，不发真实网络请求。新增排除项时登记主机与理由。
