# 测试分层

本页定义 Winds 从本地内环到发布链的五层检查、命令与提交前清单；测试按改动面成比例执行，反馈环在前，重活在 nightly 与 release。

## 五层总表

各层的时机、检查内容与失败处理如下：

| 层 | 时机 | 检查内容 | 目标 | 失败处理 |
| --- | --- | --- | --- | --- |
| L0 内环 | 写码中随手 | `cargo check -p winds-core -p winds-view-logic`；`cargo test -p <改动crate>` | 秒级 | 自修 |
| L1 提交前 | `git commit` 前 | 按改动面跑最小充分检查（范围见根 `AGENTS.md` 的「验证范围与频率」）；UI 票加跑探针冒烟 | 10 秒–2 分钟 | 先修实现并重跑全绿；连续 3 轮不绿停下上报 |
| L2 PR CI | 开 PR | fmt、clippy（双 target）、`cargo nextest run --workspace` 与 commitlint | 热缓存 < 5 分钟 | 红则阻塞合并；CI 全绿不等于授权合并 |
| L3 nightly | 每日 | release 构建与全量测试；外链检查（只报警）；fps 采数观测（typical-500，不判红）；探针全套与 `cargo audit` 待接入 | 不阻塞任何人 | 红了开跟踪票，不就地放宽 |
| L4 release | tag | 干净双架构构建、NSIS 安装包校验、静默安装、卸载与升级冒烟（工作流当前为占位） | 只在发版存在 | 阻塞发版 |

- L1 按改动面选择检查集，不做每次全量；UI 票额外运行 `node tools/winds-probe/ui-smoke.mjs --steps <受影响步骤>`，当前支持的步骤类型为 `frame-timing`、`experience`、`product-window`、`behavior` 与 `arch-scale`。
- L2 在 Windows 上运行 fmt、clippy 与测试；Linux 上只对 `winds-core`、`winds-view-logic`、`winds-app` 运行 macOS target 的 clippy。工作流使用 rust-cache 缓存，并用 concurrency 取消同组旧任务。
- nextest 版本在 ci.yml 精确锁版（0.x 精确锁版纪律的季度审查范围）；本地 L1 提交前仍用 `cargo test`，无需安装 nextest。CI 用 `cargo nextest run --workspace`，本地提交前用 `cargo test --workspace`，两者运行同一测试集，仅运行器与输出不同。commit-lint 同时校验 PR 内提交信息与 PR 标题，merge 提交跳过。
- FS 测试临时目录统一用 `tempfile` dev-dependency（`winds-core`）；Drop 自动清理，断言失败路径同样清理。
- docs-only 直推 main 的提交不经过 commit-lint job（该 job 仅 PR 触发），由 `commit-msg` 钩子把关；未启用钩子时靠提交前清单第 6 步自查。
- L3 的 fps 判据按 [ADR-0006](../adr/0006-performance-methodology.md)：500 项夹具、动画全开，真实列表探针的帧工作耗时 p95 连续 3 次达标，补页尾墙钟 p95 ≤ 200 ms；判定与硬门禁只在本地固定环境执行（`tools/perf/perf-check.ps1`）；nightly 只跑合成探针宽松采数，不判红、不开跟踪票（跨 runner 数据不可比，只记录）。
- docs-only 改动可直接推 main（不经 PR CI）；其余改动按一票一 PR 经四项 required checks（`windows-check`、`macos-target-clippy`、`commit-lint`、`docs-lint`）全部通过，任一检查 skip 守门均不放行；口径见 [Commit 规范](../coding-standards.md#commit-规范)。`pre-push` 钩子拒绝含非文档改动的直推（启用方式见[开发指南](README.md#git-钩子)）。

## 提交前清单

完整清单如下；广泛变更、发布前或用户要求全检时逐条执行，其余改动按根 `AGENTS.md` 的「验证范围与频率」选择最小充分检查。

```bash
# 1. 格式
cargo fmt --all -- --check
# 2. Lints（含 -D warnings，warning 即失败）
cargo clippy --workspace --all-targets -- -D warnings
# 3. 全量测试（view-logic 纯逻辑测试占大头，不起真窗口）
cargo test --workspace
# 4. UI/视觉票追加：probe 冒烟
node tools/winds-probe/ui-smoke.mjs --steps <票面对应的步骤文件>
# 5. 按改动面映射（--plan 可只看会跑什么，不执行）
node scripts/verify.mjs <改动文件>
# 6. 提交信息（commit-msg 钩子自动校验；未启用钩子时提交后自查，不合规则 amend）
git log -1 --format=%B | node scripts/commit-lint.mjs --stdin
```

## 本地与 GitHub 分工

本地与各环境的目标检查分工如下；nightly 与 release 当前只接入表中部分检查，未接入项以上方五层总表的「待接入」标注为准：

| 检查项 | 本地提交前 | PR CI | nightly | release |
| --- | --- | --- | --- | --- |
| fmt 与 clippy | 是 | 是（required） | 无 | 是 |
| 全量测试 | 是 | 是（nextest，required） | 是 | 是 |
| release 构建 | 无 | 不在 PR 运行 | 是 | 是 |
| fps 判据（硬门禁在本地；nightly 只采数不判红） | UI 与本地票 | 不在 PR 运行 | 采数留痕（不判红、不开跟踪票、不阻塞） | 是 |
| probe 全套视觉 | 受影响步骤 | 无 | 是 | 是 |
| UI 改后截图 | PR 正文附（模板强制） | 无 | 无 | 无 |
| cargo audit | 无 | 待接入（WND-52） | 是 | 是 |
| secret-scan | 是（verify 每次调用；pre-commit 钩子扫暂存区） | 是（docs-lint job） | 无 | 无 |
| 外链检查 | 无 | 无 | 是（只报警） | 无 |
| 安装、卸载、升级冒烟 | 无 | 无 | 无 | 是 |
| commitlint | 是（commit-msg 钩子） | 是（required） | 无 | 无 |
| workflow-lint | 是（verify 每次调用） | 是（docs-lint job） | 无 | 无 |

## 测试金字塔的四个抓手

四类测试按由内到外的顺序如下：

- **逻辑**：`cargo test` 覆盖 `winds-core` 与 `winds-view-logic`，验证分页、排序、选区、撤销与过滤，纯逻辑测试不起真窗口。
- **UI 行为**：gpui-kit `#[gpui_kit::test]` headless，支持真实点击、输入、滚动与拖拽，使用 ElementId 定位与无障碍树断言。Windows 已实证可用：`cargo test -p winds` 运行 `src-gpui/src/frontend/tests.rs`，覆盖点击聚焦、中文输入、按钮回调与 ElementId 查询；测试由 dev-dependency 开启 `gpui-kit/test-support`。限制：快照读取原生无障碍属性与布局，不读取像素或匿名绘制文本；文本输入不模拟 OS IME，剪贴板与外部打开只验证测试平台适配器；headless 平台不读像素，像素验证走真窗口探针的窗口截图。
- **视觉与帧率**：`winds-probe` 使用隔离测试实例与 JSON steps；当前支持 `frame-timing` 步骤（帧计时探针）、`product-window` 步骤（真实产品窗口生命周期）与 `behavior` 步骤（模拟输入、状态断言、仅含 Winds 窗口的截图、按缩放档位分档的基线像素对照与多次运行稳定性），见[窗口探针](gpui/probe.md)。
- **发布冒烟**：静默安装、卸载、升级，以及二进制在真机上的渲染校验。

## 纪律

- 测试红时先修实现，不是先改测试；修完重跑全绿才推。
- 连续 3 轮不绿时停下上报，并附失败输出。
- 数值判据不允许改阈值凑绿：性能预算、回归容差、帧率预算或夹具规模的调整必须新 ADR 并经用户拍板（见 [ADR-0006](../adr/0006-performance-methodology.md)）。
- 最小测试设施先建好，业务测试随功能票补齐；不引入浏览器 CDP 或端到端测试链。
- 测试夹具规模不超过 500 项；结构性断言、真机基准等豁免与规模调整规则见 ADR-0006。
