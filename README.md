# Winds

Windows 文件管理器：Rust + GPUI Kit 原生界面。仓库骨架已搭好，功能尚未实现。

## 文档

文档总目录见 [`docs/README.md`](docs/README.md)；给 AI agent 的规则见 [`AGENTS.md`](AGENTS.md)。

## 当前构建状态

`cargo test --workspace` 与 `cargo check --workspace` 可运行；GPUI 依赖已按 ADR-0001 接入，主题、表格动画、帧计时探针、产品窗口宿主底座与单窗格三区骨架已落地，其余界面模块随实现票完成。

## English

Winds is a Windows file manager built with Rust and a native GPUI Kit interface. `cargo test --workspace` and `cargo check --workspace` run green; GPUI is integrated per ADR-0001 with themes, table animations, the frame-timing probe, the product window host and the single-pane three-region skeleton in place, while the remaining UI modules land with upcoming tickets. See `docs/README.md` for the documentation index and `AGENTS.md` for agent rules (Chinese is the source of truth for documentation).
