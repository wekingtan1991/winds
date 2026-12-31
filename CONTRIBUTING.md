# 贡献指南

本页说明 Winds 的外部反馈渠道、构建环境与本地检查方式。项目暂不接受外部代码贡献，缺陷报告与功能建议通过 GitHub Issues 提交。

## 反馈渠道

- **缺陷与建议**：通过 GitHub Issues 提交，由维护者手动 triage；提交前先检索是否已有相同问题。
- **安全漏洞**：不要公开提 issue，按 [SECURITY.md](SECURITY.md) 的渠道私下报告。
- **外部代码 PR**：暂不接受，由维护者关闭并在原处说明；接受外部代码贡献时另行更新本指南。

## 构建环境

Winds 在 Windows 上构建，需要 Rust MSVC 工具链、Visual Studio 的 C++ 生成工具与 Node.js，版本要求见[开发环境](docs/development/environment.md)。克隆仓库后执行一次 `git config core.hooksPath .githooks` 启用 Git 钩子。

在仓库根目录运行：

```powershell
cargo build -p winds
cargo test --workspace
```

## 本地检查

按改动文件运行对应的最小检查集，命令与映射规则见[开发指南](docs/development/README.md)：

```powershell
node scripts/verify.mjs <改动文件…>
```

代码风格与提交信息格式见[编码规范](docs/coding-standards.md)。外部反馈无需附带代码改动；如需在本地复现问题，可参考上述构建与检查命令。
