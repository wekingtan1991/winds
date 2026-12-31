> **注意**：外部代码 PR 暂不接受，由维护者关闭。缺陷报告与功能建议通过 GitHub Issues 提交，由维护者手动 triage；安全漏洞按 `SECURITY.md` 私下报告。

<!-- 一票一 PR。标题用 Conventional Commits，格式为 <type>(<scope>): <摘要>（<票号>），不带 Part k/n（commit-lint 会校验 type 与 BREAKING CHANGE 页脚）；规则见 docs/coding-standards.md。 -->

## 改动说明

<!-- 首行写用户能看懂的变化；正文补原因、影响与必要的实现细节。 -->

## 关联票与元数据

<!-- Linear 票号与标题，例如：WND-12 支持重命名撤销。把下面 winds-meta 的 ticket 改为本票号，dependsOn 填合并前必须先合入的 PR 编号数组（一般为 []）。全文只保留这一条 winds-meta 标记。 -->
<!-- winds-meta: {"ticket":"WND-XX","dependsOn":[]} -->

## 验证

<!-- 按「验证范围与频率」选择最小充分检查，粘贴关键命令与结果（细节放本 PR，不写进 Linear 评论）；CI 红或评审退回在实现会话自修，连续 3 轮不绿停下上报。 -->

- [ ] 开 PR 前已运行 `node scripts/verify.mjs <改动文件…>` 且通过
- [ ] 相关检查输出已人工核对（格式语义、排版、事实一致）

## Standards 轴自查

依据 `docs/coding-standards.md` 逐项确认：

- [ ] 未违反架构红线：分页枚举在 `winds-core`、路径只在 Rust 拼、视图层只持可见窗口
- [ ] 无硬编码色值与界面文案：`rgb(` 仅限 `theme.rs`，用户可见文字进 `locales/`
- [ ] 日志与错误未含路径、凭据、URL 参数或未过滤异常原文
- [ ] 行为变化（快捷键、设置项、默认值、模块职责）已同步中文文档
- [ ] 垂直切片闭环：含真实生产/CLI 调用方与测试，不是只被单测或 selftest 调用的引擎层

## UI 票截图

<!-- UI / 视觉票强制：附改动前与改动后的画面对照（探针只截 Winds 自身窗口）；非 UI 票删除本节。 -->
