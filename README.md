# Winds

Winds 是面向 Windows 的文件管理器，使用 Rust 与 GPUI Kit 原生界面，目标是在高频文件浏览与操作中保持流畅、美观。

[![CI](https://github.com/wekingtan1991/winds/actions/workflows/ci.yml/badge.svg)](https://github.com/wekingtan1991/winds/actions/workflows/ci.yml) <!-- secret-scan:allow 公开仓库徽章地址 -->
[![License](https://img.shields.io/badge/license-Apache--2.0-blue.svg)](LICENSE)

## 项目状态

项目处于早期开发阶段：仓库骨架、核心层契约与产品窗口宿主底座已落地，其余界面模块随实现推进补齐，当前没有可用的安装包。功能范围见[功能基线](docs/specs/feature-baseline.md)，阶段规划见[路线图](docs/roadmap.md)。

## 构建

构建目标为 Windows，需要 Rust MSVC 工具链、Visual Studio 的 C++ 生成工具与 Node.js，版本要求见[开发环境](docs/development/environment.md)。在仓库根目录运行：

```powershell
cargo build -p winds
cargo run -q -p winds
cargo test --workspace
```

常用命令与检查方式见[开发指南](docs/development/README.md)，构建配置见[构建](docs/development/build.md)。克隆后执行 `git config core.hooksPath .githooks` 启用仓库的 Git 钩子。

## 协作与许可证

Winds 以 [Apache License 2.0](LICENSE) 开源，许可证全文见根目录 `LICENSE`。缺陷报告与功能建议通过 GitHub Issues 提交，由维护者手动 triage；外部代码 PR 暂不接受，由维护者关闭。参与前请阅读[贡献指南](CONTRIBUTING.md)与[安全策略](SECURITY.md)，`AGENTS.md` 与 `docs/agents/` 记录了 AI 代理协作与维护者内部流程。

## 文档

文档总目录见[文档索引](docs/README.md)。

## English

Winds is a Windows file manager built with Rust and a native GPUI Kit interface, aiming at fast, polished browsing and file operations.

### Project status

The project is in early development: the workspace skeleton, core contracts and the product window host are in place, the remaining UI modules are being implemented, and no installer is available yet. Scope is defined in the feature baseline and phases in the roadmap.

### Build

Builds target Windows and require the Rust MSVC toolchain, Visual Studio C++ Build Tools and Node.js; see the development environment page for versions. Run from the repository root:

```powershell
cargo build -p winds
cargo run -q -p winds
cargo test --workspace
```

See the development guide for common commands and checks, and the build page for build configuration. Enable the repository Git hooks once per clone with `git config core.hooksPath .githooks`.

### Contributing and license

Winds is released under the [Apache License 2.0](LICENSE), with the full license text in the repository root `LICENSE`. Bug reports and feature requests are submitted through GitHub Issues and triaged manually by maintainers; external code pull requests are not accepted at this time and will be closed by maintainers. See [CONTRIBUTING.md](CONTRIBUTING.md) for contribution guidance and [SECURITY.md](SECURITY.md) for private vulnerability reporting. `AGENTS.md` and `docs/agents/` describe AI agent collaboration and maintainer workflows.

## Documentation

The documentation index is at `docs/README.md` (Chinese is the source of truth for documentation).
