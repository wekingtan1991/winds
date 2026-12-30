# Winds 编码规范

本页是 Winds 源码规则与 code-review“Standards 轴”的唯一依据，适用于 `crates/` 与 `src-gpui/` 的 Rust 源码、`scripts/` 与 `tools/` 的 Node `.mjs` 脚本和 Windows PowerShell 脚本。

事实基础为 [ADR-0001](adr/0001-tech-stack.md) 与[仓库骨架](architecture/repository-skeleton.md)；风格依据 Rust 官方 Style Guide。已落地部分按本规范执行，未实现部分随对应票补齐。

## 总则

- **清晰优先于简短**：命名与结构的明确性比少写代码重要。
- **机器能判的交给机器**：格式与惯用法由 rustfmt 与 clippy 裁决，人工不重复劳动（见“lint 覆盖范围”）。
- **与 ADR 冲突时以 ADR 为准**：本文不重新拍板已关闭的决策；发现冲突先提票，再改本文。
- **不写第二真相源**：规则只在本文件和 `docs/adr/` 中各有一处；进度归 Linear，决策归 ADR。

## 通用约定

- 源码文件 UTF-8 无 BOM、LF 换行（提交内容为 LF），文件末尾保留一个换行；禁止行尾空白。
- 禁止把调试打印（`println!`、`dbg!`）留在主路径。
- 每个提交是单一逻辑变更，提交信息遵循 Conventional Commits（见“Commit 规范”）。
- 临时产物进 `.scratch/`，不进仓库根目录；一次性产物收口即删（见 `AGENTS.md` 的“临时文件纪律”）。
- 0.x 依赖精确锁版（`=x.y.z`），禁 `^` / `~`；季度审查与退出条件见 [ADR-0001](adr/0001-tech-stack.md)。

## Rust 规范

以下规则适用于 `crates/` 与 `src-gpui/` 的 Rust 代码。

### 命名

命名规则如下：

| 条目 | 约定 | 示例 |
| --- | --- | --- |
| 类型与枚举变体 | `UpperCamelCase` | `FileEntry`, `UndoScope` |
| 结构体字段、函数、方法、局部变量、宏 | `snake_case` | `entry_id`, `read_dir_entries()` |
| 常量与不可变 static | `SCREAMING_SNAKE_CASE` | `MAX_PAGE_SIZE` |
| 模块文件名 | `snake_case` | `file_ops.rs` |

- 保留字冲突用原始标识符 `r#type` 或尾随下划线 `type_`，禁止拼错绕过（如 `krate`）。
- 避免 `#[path]` 注解，按模块自然布局组织。

### 格式化

- 4 空格缩进，单行上限 100 字符；优先块缩进而非视觉对齐。
- 多行逗号分隔列表末尾加 trailing comma；项与语句之间留 0 或 1 个空行。
- 单一 `#[derive(...)]` 属性，不拆成多行重复 derive。
- 不手写字面量对齐来美化，以 `cargo fmt` 结果为准。

### 错误处理

- 用 `Result<T, E>` 与 `?` 显式传播；库代码禁 `unwrap()` 与 `expect()`，例外仅限测试代码、启动期不可恢复失败与已证明的不变量（需就近注释说明）。`clippy::unwrap_used` 是 restriction lint，`-D warnings` 默认不覆盖，这条属人工评审项。
- 可预期的用户输入与文件系统错误不得用 `panic!`；端口接口对调用方返回结构化错误，不暴露绝对路径细节。
- `match` 的 `Err` 分支必须处理或显式转换，禁止静默吞错。
- 错误类型：领域内部用 `thiserror` 定义枚举。
- 文件操作失败须保留足够上下文（路径、操作名与错误源）供本地诊断，但路径不得回传视图层、不得进入日志上报。

### 注释密度

- 优先行注释 `//`，`//` 后一个空格，注释是完整句子（首字母大写、句末句号）。
- 公共 API（`pub` 函数、类型、模块，含结构体字段）必须有 `///` doc comment：说明目的、参数含义、返回与错误语义；模块与 crate 级用 `//!`。缺失由 `missing_docs` lint 报警（见「lint 覆盖范围」）。
- 注释解释原因与权衡，不复述代码在做什么。
- 纯注释行不超过 80 字符（或该缩进下 100 字符上限，取较小者）。
- 标签统一为 `TODO:`、`FIXME:`、`NOTE:`，不带作者名和日期。

### 测试组织

- `crates/` 下新增逻辑先写测试再实现：测试即规格，架构红线的接口形状断言须先于实现存在；`src-gpui` 的测试随对应票定。
- 单元测试用 `#[cfg(test)]` 就近写在同文件 `mod tests`；跨模块与端到端用 `tests/` 目录。
- 测试名描述行为：`deleting_to_recycle_bin_is_undoable_when_target_exists`。
- 文件系统相关测试用真实临时目录，禁止用合成 mock 替代真实 IO 行为。
- `winds-view-logic` 的纯逻辑测试不起真窗口，可直接 `cargo test -p winds-view-logic`。
- 测试不依赖执行顺序、不共享可变全局状态。

### 模块组织

- 错误枚举由各模块自带（如 `listing`、`operations`、`undo`、`paths` 各定义自己的错误），不设统一的 `error.rs` 聚合。
- 不做 prelude、不在 `lib.rs` 重导出；调用方写显式路径，如 `use winds_core::contract::EntryId`。
- 最小可见性起步：crate 内部实现用 `pub(crate)`，确属对外 API 才 `pub`；`pub` 项必须有 `///` doc comment（见「注释密度」）。

## Node 脚本规范

- 零依赖：只用 Node 内置模块（`node:fs`、`node:path`、`node:util` 等），不引入 pnpm 或 `node_modules`。
- 路径拼接用 `node:path`；跨平台路径行为不靠字符串假设。
- 发布类与破坏性脚本须在隔离工作树或临时目录验证后再对真实目标运行。
- `scripts/verify.mjs` 的改动面映射表由脚本自测守住，改映射须同步改测试。

## PowerShell 脚本规范

以下规则适用于 `scripts/` 与 `tools/` 的 `.ps1` 脚本。PowerShell 用于 Node 内置模块不适合的 Windows 专属任务：系统侧清理、夹具生成、NSIS、注册表等（工具链分工见 [ADR-0001](adr/0001-tech-stack.md)）。

- 脚本只用 ASCII 字符：PS 5.1 对无 BOM 的 `.ps1` 按 ANSI 读取，非 ASCII 字符会乱码；由 `node scripts/ps1-ascii.mjs` 机器检查，中文说明写进对应文档。
- 参数错误时以非 0 状态退出并打印用法，不静默继续。
- 会删除或覆盖的清理脚本先支持 `-DryRun`，对真实目标运行前先演练。

## 架构红线

- **禁一次性返回整目录**：`winds-core` 分页枚举，视图层只持可见窗口；不允许引入一次性全量返回的 API。架构红线不因测试夹具规模收窄而取消，由接口形状断言守；断言随实现票建立，此前由人工评审兜底。
- **过滤、排序、分页与排序键快照都在 `winds-core`**：视图层不重做，不把过滤或文件监听搬回视图层；监听只声明 `DirTarget`。
- **路径只在 Rust 拼**：
  - 视图层只传逻辑标识（条目 id、相对片段与根节点 id）与操作意图，不传路径字符串。
  - `join`、`normalize`、扩展名、盘符、UNC 与占位文件判定全部在 `winds-core`，用 `std::path::Path` / `PathBuf`，禁止字符串拼接路径。
  - 视图层不假设分隔符（`/` 与 `\`），不做“看起来是相对路径”的推断。
  - 端口接口接收的是意图，不是路径字符串；后端负责越界（`..`）、非法盘符、UNC 与占位文件的校验。
  - 路径相关逻辑必须有 Windows 真实路径测试（含 UNC 与中文路径）。
  - 界面显示的路径文本只用于地址栏与属性展示，不作为内部标识。
  - 导航状态属于视图层，用逻辑标识表示；路径合法性校验在后端。
  - 拖放落点由后端校验路径与权限。
  - 选区只保存逻辑标识，不保存路径字符串。
- **纯逻辑下沉**：选区、键盘、列定义、布局数学放 `winds-view-logic`（无 GPUI 依赖）；用例编排与端口 trait 在 `winds-app`，端口全集以 `docs/architecture/app.md` 的端口表为准。
- **平台能力归属**：Windows 专属文件系统能力的接口与宿主实现边界见 [ADR-0009](adr/0009-windows-fs-capability-ownership.md)。
- **无依赖环**：各 crate 顶层模块之间不新增依赖环；出现环时解开其中一个方向的引用，不把环写进基线。
- **撤销语义**：`Transaction` 是撤销的最小回滚粒度；一个 `Operation` 可含多个条目；`Undo Scope` 会话内、每窗口独立、默认 20 步（见 [ADR-0004](adr/0004-undo-semantics.md)）。
- **不建索引数据库**：不做全盘搜索；右键菜单全自绘，不消费第三方 Shell 扩展（见 [ADR-0002](adr/0002-shell-integration.md)）。

## 性能与阈值纪律

- **判定口径**：按场景与 p95 判定，不用全局均值；连续 3 次达标才算数。
- **禁调阈值凑绿**：性能预算、回归容差、帧率预算或夹具规模的调整须新 ADR 并经用户拍板，PR 写清理由；改脚本常数就过关视为违规。
- **红灯先归类再行动**：架构红（规模无关性被破坏）、回归红（同机同夹具相对滚动基线回退）、体验红（帧率、启动或切换超线）、`MEASURE-FAIL`（测量本身无效）。只有 `MEASURE-FAIL` 允许重测；架构红与回归红重跑只会得到相同或更差的结果。
- **红必开票**：架构红与回归红每次触发都开跟踪票并确定优先级，走“发现→建票→独立会话修→关票”闭环，禁止就地放宽。
- **基线失效不等于绿**：口径、夹具、运行时、操作系统、驱动、机型或构建 profile 变更导致基线失效时须重设并留痕，重设期间既不是红也不是绿。
- **绝对内存值只作观测**：总量与分项照常采集、留痕，但不判门禁；对外只给参考区间与口径说明，不给硬承诺数字。
- 细节见 [ADR-0006](adr/0006-performance-methodology.md)。

## 视觉与安全红线

- **设计 tokens 真相源**：色值与主题约束以 `resources/theme.json` 和 [ADR-0003](adr/0003-visual-tokens.md) 为准；生产代码禁 `rgb(`，唯一例外是 `theme.rs`。
- **用户可见文字进 `locales/`**：先写简体中文源文案，再在其它语言的同一位置补译文；代码里不写界面文案。日志、panic 与注释不翻译。
- **日志与错误脱敏**：日志不写进程命令行、凭据、URL 参数、账户名、文件内容或未经筛选的异常原文；文件路径与内容不得进入遥测、日志上报或错误文案，后端错误对象内部可记录路径供本地诊断。
- **外链确认**：打开外部 URL 或文件前弹出明确确认（含目标预览）；双击、Enter 与右键“打开”是用户对单个条目的显式意图，直接交给系统默认动作，不二次确认；`.url` 外链仍需确认。

## lint 覆盖范围

人工评审只看机器管不了的：语义正确性、架构与红线一致性、边界条件、命名意图、注释密度、安全红线、依赖选择（`unwrap` 等 restriction lint）以及测试是否覆盖真实行为。自动检查与人工免责范围如下：

| 工具 | 覆盖项（人工免审） | 门禁 |
| --- | --- | --- |
| `cargo fmt` | Rust 缩进、列宽、换行、trailing comma 与属性格式 | `cargo fmt --all -- --check` |
| `cargo clippy` | Rust 惯用法、常见逻辑错误与性能陷阱 | `cargo clippy --workspace --all-targets -- -D warnings` |
| `missing_docs`（rustc lint） | `pub` 项缺 `///` doc comment，含结构体字段 | workspace lints，随 clippy 的 `-D warnings` 一起生效 |
| `node scripts/ps1-ascii.mjs` | PowerShell 脚本纯 ASCII | verify 已把 `.ps1` 改动映射到该脚本 |
| `node scripts/workflow-lint.mjs` | workflow 文件里一行两个映射的写法、action 未固定到完整 commit SHA | verify 已把 `.github/workflows/` 下 `.yml` 的改动映射到该脚本；它不是完整的 YAML 校验，那部分仍以 GitHub 为准 |

- **警告即错误**：clippy 用 `-D warnings`，警告债不滚雪球。
- 明确不在机器覆盖内的条款才进入人工评审，不存在既非机器判、又不人工判的悬空规则。
- 若人工规范与 lint 配置冲突，以 lint 实际配置为准，并同步修订本文。改 lint 配置须在 PR 中说明并更新本文对应条目。

## Commit 规范

- Conventional Commits：`type(scope): 简短描述`。
- 常用 type：`feat`、`fix`、`docs`、`refactor`、`test`、`chore`、`perf`；scope 建议 `core`、`view-logic`、`app`、`gpui`、`fs`、`undo`、`ci`、`docs`。
- trunk-based + 短命分支（不超过 1 天）+ 一票一 PR：一张票对应一个分支、一个 PR、一次 squash 合入，不拆 PR 栈；不设固定行数上限，内聚完整优先，体量过大或含多个独立职责时只在开工前经用户确认拆成独立子票，并用 Linear `blocks` 连接先后依赖。
- 分支命名：普通分支 `<票号>-<短名>`（如 `WND-12-rename-undo`），小写连字符；无票的 docs-only 改动用 `docs-<短名>`；spike 分支例外，用 `spike/<短名>`（见 [ADR-0001](adr/0001-tech-stack.md)）。
- 默认分支为 `main`；代码改动经 PR 合入，docs-only 改动可直推。docs-only 指 `docs/**`、根 `README.md`、`GLOSSARY.md` 与任意层级的 `AGENTS.md`。
- 合并方式只有 squash（仓库设置只开放这一种）：一张票压成一个提交，标题取 PR 标题、正文取 PR 描述（标题过 commit-lint 校验），PR 内过程提交不进 `main`。
- 本地钩子把检查提前到提交与推送之前，启用方式与职责见[开发指南](development/README.md#git-钩子)。钩子拦下时改内容，不绕过；`--no-verify` 只用于该节列出的场景，并在提交说明里写明原因。
- CI 全绿本身不等于授权合并；合并须用户授权：用户在票会话发出开工口令（「下一票」或「做 WND-xx」）或明确要求合并即构成本票授权。授权后由 `node scripts/pr-merge-gate.mjs` 核验本地授权文件与守门闸门通过后执行 squash；`merge` 只能走守门入口，不手工绕过。

### PR 规格与垂直切片

- PR 标题：`<type>(<scope>): <摘要>（<票号>）`，例如 `feat(host): 实现数据目录布局与单实例锁（WND-23）`；标题不带 `Part k/n`。docs-only 与 spike 分支规则不变。
- PR 描述：说明改动原因、影响、验证结果与关联票号，并包含唯一一条 `winds-meta` 标记（JSON 仅含 `ticket` 字符串与 `dependsOn` PR 编号数组两个字段）；`dependsOn` 一般为 `[]`，只在确有已存在的前置 PR 未合入时填写。描述不写「规模构成」「超限理由」或切分计划。
- 垂直切片：每个 PR 合入 `main` 是可独立使用的完整闭环，自带生产或 CLI 入口调用方、测试与对应中文文档。库 crate（`winds-core`、`winds-view-logic` 等）的自洽模块可先于 UI 合入；但脚本模块不得只合入纯引擎而没有同 PR 的 CLI 生产入口（不允许只被单测或 `selftest` 调用就作为整票收尾）。
- 不按技术层水平拆层：同一张票不因「先写引擎、再写入口、最后补文档」拆成前后 PR 链，开工后也不因行数或评审意见把当前 PR 拆成上下层。

## 代码评审

评审以 `docs/coding-standards.md` 与各目录 `AGENTS.md` 为 Standards 轴依据，经守门入口发布并绑定当前 head。评审与 CI 修复分工如下。

- **验收标准编号化与测试映射**：票正文的验收要点写成编号可核条目（`AC-1`、`AC-2`……）；PR 描述逐条写「条目 → 对应测试名」，无法用测试断言的条目写明人工核对方式。评审对照该映射核对验收达成，映射不实按阻断退回。
- **实现会话管到全绿**：跟进 PR checks、修编译与 lint 报错、回复评审意见和推修复都在原实现会话完成，不另开修错会话；开 PR 前先在本地运行 `node scripts/verify.mjs <本次改动文件…>` 全绿。CI 红、测试失败或评审退回连续自修 3 轮仍不通过时停下上报。
- **低风险改动免独立评审会话**：纯文档、注释、`locales/` 文案与不改变逻辑的静态配置改动，由实现会话自检 diff 后，调用守门入口 `review` 子命令在 PR 留一条注明「实现会话自检」的 `pass` 结论（保证闸门 3 的 head 绑定凭据完整），不另开独立评审会话。
- **代码改动做一次独立评审**：涉及代码逻辑、跨模块接口、文件写入或删除、并发或守门规则的改动，交给独立上下文的评审会话审一次（不带实现会话历史，不翻 Linear 评论）。发起方一次性提供评审包裹：相对 `origin/main` 的 diff、票正文验收标准、直接相关的规范条目。评审会话不得自由探索无关文件，不得重跑全量构建或测试（直接采信 CI 结果），只审代码逻辑与测试覆盖质量。执行环境不提供另起独立会话能力时，可由实现会话切评审视角只审 diff 与验收完成一次评审，并在结论首行注明评审来源，不伪造独立会话。
- **评审结论格式**：用 `node scripts/pr-merge-gate.mjs review <PR号> <pass|changes-requested> <正文文件>` 发布（单账号下用 COMMENT 型 review；入口在正文第二行写入 `winds-review` 标记并核对服务端 `commit_id` 等于当前 head）。正文不超过 20 行：首行写结论简述，下面逐条写 `文件:行号 — 一句话问题 — 一句话改法`；非阻断建议最多 3 条各一句话，也可不写。
- **一次列全、复审看增量、非阻断不拦合并**：第一轮把所有阻断问题列清，不挤牙膏分轮追加。修复后优先交原评审会话只审新 head 相对上轮的增量 diff 与上轮未结项；只有阻断项（CI 或测试红、逻辑缺陷、违反架构红线或本规范明确条文）可退回。非阻断优化建议不阻塞当前合并、不塞进本票返工；确需跟踪时经用户确认在 Backlog 另开新票关联，不自动批量开建议票。
- **凭据与结论不可篡改**：每条阻断问题必须给出仓库规范文件与行号原文，或可复现的触发路径与报错；禁止超出票正文验收临时发明新需求当阻断项；机器 lint 已覆盖的格式项不手工数格子退回。已发出的 PR review 结论不事后编辑；head 变化须重新评审并发新 review 绑定新 head，同 head 以最新一条绑定评审结论为准。单账号下守门核验的是 head 绑定与标记，独立性由独立评审会话与只读评审包裹的流程保证。

## 本文的维护

- 规范随 lint 配置与 ADR 演进；任何改动走 PR 并在描述中说明来源。
- 发现本文与代码或 ADR 不一致时先提票再改，不在评审中口头放宽。
- 各级 `AGENTS.md` 的目录约束与本页、`docs/adr/` 同属 code-review「Standards 轴」的依据；同一规则全库只出现一次，不在页间复制。
