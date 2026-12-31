# 安全

本页汇总 Winds 的隐私、日志、权限与依赖安全约束。具体规则以[编码规范](../coding-standards.md)与根 `AGENTS.md` 为准。

## 日志与隐私

- 日志会附在公开缺陷报告里：不得写入进程命令行、凭据、URL 参数、账户名、文件内容或未经筛选的异常原文。
- 文件路径不得进入日志、遥测或错误文案；后端错误对象内部可保留路径、操作名与错误源供本地诊断，返回给界面的错误只给摘要。
- 日志路径定为 `%LOCALAPPDATA%\Winds\logs\`（见[数据与设置存储](../guide/settings/data.md)）；日志门面选型已定为 `tracing`，订阅器由宿主 `src-gpui/src/logging.rs` 安装，输出按天轮转的 `winds.log.YYYY-MM-DD` 文件：普通档记录 `info` 及以上，诊断档（启动参数 `--diagnostics`）记录 `debug` 及以上，供缺陷报告附日志。无遥测、无网络上报。
- 脱敏是格式化层的统一出口：每条日志的时间戳、级别、目标与全部字段值都先经 `logging::redact` 过滤（识别 `\\?\`、UNC、盘符路径与 `%VAR%` 根片段，贪婪吞并相邻文本、宁可多杀不放过），调用点不做各自把关；日志里只写脱敏 `MessageKey` 摘要，不写错误对象原文。
- 机器核验评估结论：`secret-scan.mjs` 面向提交进仓库的内容，不扫运行时产物；运行时日志由脱敏层保证，`logging.rs` 的单元测试覆盖路径形态、贪婪吞并与「格式化事件不含路径」的端到端断言，`cargo test -p winds logging` 为对应机器核验入口。
- 提交进仓库的内容（文档、AGENTS、注释、模拟数据）不描述开发者自己的机器与使用习惯：不写用户名、用户目录、已安装软件、后台进程、真实序列号 / MAC / IP。模拟数据使用虚构值。
- 机器检查：`node scripts/secret-scan.mjs` 查常见凭据与上条隐私红线，覆盖文件内容、文件名与路径、提交说明与提交元数据；`--history` 遍历所有引用可达提交（含远端与 PR 引用），按 blob 哈希去重扫描全历史内容，仅本地按需运行；额外身份字面量通过 `WINDS_SECRET_SCAN_IDENTITIES` 或未跟踪的 `.scratch/secret-scan-identities.txt`（可用 `WINDS_SECRET_SCAN_IDENTITIES_FILE` 改路径，被 Git 跟踪则拒绝加载）提供。PNG 文件含 `tEXt` / `iTXt` / `zTXt` / `eXIf` 元数据块时按 `png-metadata` 拒绝提交。`verify` 每次调用、CI 的 docs-lint job 与 git 钩子（提交前扫暂存区内容与路径，推送前扫区间新增行与涉及路径，见[开发指南](README.md#git-钩子)）自动运行。身份值运行时取自本机与本地配置，不写进仓库；输出只含位置、规则与字符长度，不回显命中原文。

## 权限与边界

- Winds 为普通权限应用，不含管理员启动器、内核驱动或任何 Windows 服务。
- 文件访问受操作系统用户权限与 ACL 约束；权限不足的提示与重试行为待对应票确定。
- 系统副作用经 `winds-app` 的端口 trait 与 `winds-core` 的能力接口隔离，平台调用集中在 `src/platform/`，不暴露给视图层与纯逻辑层（见 [ADR-0009](../adr/0009-windows-fs-capability-ownership.md)）。

## 依赖与供应链

- 0.x 依赖必须精确锁版（`=x.y.z`），禁止 `^` / `~`；季度审查并保留退出条件（ADR-0001）。
- 不引入 pnpm / `node_modules`；工程脚本只用 Node 内置模块。
- 新增依赖需要用户逐项拍板；不复制不可信的外部代码，需要 vendor 时按[第三方代码与补丁](gpui/vendor.md)处理。
- `cargo audit` 接入评估结论：暂不接入 CI，依赖安全继续由季度审查人工处理，原因是它需要额外安装并定期锁定 `cargo-audit` 版本、访问外部 advisory 数据库，与当前零外部工具链的 PR 检查口径不一致。若后续接入，优先只在 nightly 跑一个非阻塞 job，工具版本精确锁版，扫描失败开跟踪票而不就地放宽依赖约束。

## 公开仓库与安全设置

- 仓库以 Apache-2.0 公开，GitHub 侧开启 Secret Scanning、push protection 与 Dependabot alerts，口径见 [ADR-0010](../adr/0010-open-source-license.md)。
- 不启用 CodeQL，也不启用 Dependabot 自动修复 PR；依赖升级仍在季度审查中手工处理，见[技术栈](../architecture/tech-stack.md)的「依赖约束」。
- 提交作者邮箱不强制 noreply：非 noreply 邮箱只提示不拦截，本地 `commit-msg` 钩子经 `commit-lint` 打印警告，CI 的 `commit-lint` job 输出 `::warning::` 告警且退出码保持 0。
- 安全漏洞不通过公开 issue 报告，按仓库根目录 `SECURITY.md` 的渠道私下报告。

## 界面与文案安全

- 界面用户可见文字进 `locales/`，不在代码里硬编码文案；错误信息按文案渲染，不直接显示后端原始异常。
- 链接与文件路径展示只使用后端校验后的文本；`.lnk` / `.url` 解析与目标校验必须在 Rust 后端完成。
- 打开外部 URL 或文件前弹出明确确认（含目标预览）；范围与例外见[编码规范](../coding-standards.md)的「视觉与安全红线」。

## 待定

- 威胁模型与首个公开发布构建的代码签名方案尚未确定；更新包验签与私钥约束见 [ADR-0005](../adr/0005-packaging-and-update.md) 与[签名](signing.md)。
- 敏感操作审计与操作确认的完整清单待功能实现后补充。
