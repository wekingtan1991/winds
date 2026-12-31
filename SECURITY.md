# 安全策略

本页说明 Winds 的安全漏洞报告渠道与缺陷日志的脱敏自查要求。项目尚无正式版本与安装包，安全约束随实现推进更新。

## 报告漏洞

不要通过公开 issue 报告安全漏洞，也不要在 issue、讨论或 PR 中披露利用细节。请通过 GitHub 的 Private Vulnerability Reporting 私下报告：

<https://github.com/wekingtan1991/winds/security/advisories/new> <!-- secret-scan:allow 公开仓库地址 -->

报告请写明受影响的组件、复现步骤与影响范围。Winds 尚未发布正式版本，仓库源码即全部交付内容；确认后的修复由维护者处理。外部代码 PR 暂不接受，由维护者关闭，见 [CONTRIBUTING.md](CONTRIBUTING.md)。

## 日志与隐私

缺陷报告需要附日志时，上传前先自行复核脱敏：日志不得包含进程命令行、凭据、URL 参数、账户名、文件内容或文件路径。日志位置、脱敏规则与隐私约束见[安全](docs/development/security.md)。
