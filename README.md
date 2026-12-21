# Winds

Windows 文件管理器：Rust + GPUI Kit 原生界面。仓库骨架已搭好，功能尚未实现。

## 文档

文档总目录见 [`docs/README.md`](docs/README.md)；给 AI agent 的规则见 [`AGENTS.md`](AGENTS.md)。

## 当前构建状态

`cargo test --workspace` 与 `cargo check --workspace` 可运行；宿主 `src-gpui` 仅为占位，GPUI 依赖待 spike 定版（ADR-0001）。

## English

Winds is a Windows file manager built with Rust and a native GPUI Kit interface. The repository is in its infrastructure phase: the skeleton builds and tests, but no user-facing features exist yet. See `AGENTS.md` for agent rules and `docs/adr/README.md` for the architecture and project decisions (Chinese is the source of truth for documentation).
