# 技术栈

本页说明 Winds 的语言、界面框架、构建与工程脚本选择，以及依赖版本约束。

## 选型

| 层 | 选型 | 当前状态 |
| --- | --- | --- |
| 核心与视图逻辑 | Rust，edition 与最低版本见 `Cargo.toml`，MSVC 工具链 | 骨架已建 |
| 原生宿主与界面 | GPUI Kit（crates.io 快照版） | 已按 ADR-0001 接入；单窗格三区骨架已落地 |
| 工程胶水 | Node.js 零依赖 `.mjs`，版本见 `.node-version` | 已用于 `scripts/` 与 `tools/` |
| Windows 专属脚本 | 系统自带的 Windows PowerShell | 已用于占位工具脚本 |
| 版本与发布构建 | Cargo workspace | 骨架已建，发布链尚未实现 |

## 依赖约束

- 0.x 依赖必须精确锁版（`=x.y.z`），禁止 `^` / `~`；每季度做一次升级审查并保留退出条件。
- `gpui` 0.3.x 等 0.x 依赖按 ADR-0001 的锁版与退出条件治理；`gpui-kit` 1.x 已转入常规依赖管理，仍精确锁版并列入季度审查。接入前仍需用户拍板并锁定版本。
- 起步不 vendor；只有被上游缺陷阻断时才建立 `vendor/` 并逐条登记补丁与移除条件。
- 工程胶水不引入 pnpm 或 `node_modules`，脚本只用 Node 内置模块。
- 新增依赖属于需要用户逐项拍板的事项。
- 季度审查记录：上次审查——尚未审查（GPUI 依赖 2026-12-23 接入，首次审查窗口为 2027-03）；审查完成后原位更新本条并附结论指针。
- 已接入依赖清单（季度审查盘点对象）：工具 `cargo-nextest`（版本锁在 `ci.yml`）；CI 使用的 GitHub Actions（固定到完整 commit SHA，规则见 `.github/AGENTS.md`）；dev-dependency `tempfile`（`winds-core`，FS 测试临时目录）与 `futures-lite`（`winds-app`，异步测试驱动，见 ADR-0007）；`thiserror`（`winds-core` 与 `winds-app` 的领域错误枚举，见[编码规范](../coding-standards.md)的「错误处理」）；`windows`（`src-gpui` 的 Windows 平台调用绑定，0.x 精确锁版，无 Windows 目标的编译依赖）、`gpui`、`gpui-kit` 与 `serde_json`（均在 `src-gpui`）。版本以各 `Cargo.toml` 的精确锁版与各 workflow 的 SHA 注释为准，本页不复制版本号。

## 参考

- 版本与依赖约束的来源见 [ADR-0001](../adr/0001-tech-stack.md)。
- 编码层面的工具规则见[编码规范](../coding-standards.md)。
