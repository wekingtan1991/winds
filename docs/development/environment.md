# 开发环境

本页说明 Winds 开发环境的工具版本来源、环境变量约定与 Windows 环境中的已知问题。

## 工具链与版本

工具版本以仓库源文件为准，本页不重复具体数字：

| 工具 | 版本来源 |
| --- | --- |
| Rust / Cargo | `rust-toolchain.toml`（实际工具链）与 `Cargo.toml` 的 `workspace.package.rust-version`（最低版本） |
| Node.js | 根目录 `.node-version` |
| Windows PowerShell | 使用系统自带的 Windows PowerShell，不依赖 pwsh |
| Visual Studio C++ 生成工具 | 安装 MSVC 工具链时随附 |

工具链只需 `x86_64-pc-windows-msvc` target；做 macOS target 检查前运行 `rustup target add aarch64-apple-darwin`。工程胶水使用零依赖 `.mjs`，不引入 pnpm 或 `node_modules`。

## 环境变量

应用与脚本读取的 `WINDS_*` 环境变量登记如下，后续新增时同样按名称、取值、读取方、作用与读取时机列出：

- **`WINDS_TEST_ID`**：隔离测试实例的身份，不与真实实例共用单实例锁与设置，细节见[测试控制](gpui/test-controls.md)。
  - **取值**：`winds-test-<名称>`；不设置时为真实实例
  - **读取方**：应用 `winds`
  - **读取时机**：启动时读取一次
- **`WINDS_PARALLEL_TARGET_ROOT`**：每票工作树的 target 根目录，`CARGO_TARGET_DIR` 为 `<根>\<票号>`；`add` 打印该值，`remove` 据此清理。
  - **取值**：绝对目录路径；缺省时取 `%LOCALAPPDATA%\Winds\parallel-gate\` 下的本地配置，再退到 `targets\`
  - **读取方**：`node scripts/worktree.mjs`
  - **读取时机**：每次运行 `add` 或 `remove` 时读取

## Windows 环境中的问题

- Windows PowerShell 传给原生程序的参数里的双引号会被剥掉；JS 代码写进文件再传路径。
- 无 BOM 的 `.ps1` 按 ANSI 读取会乱码；仓库内 `.ps1` 一律纯 ASCII，由 `node scripts/ps1-ascii.mjs` 检查，中文说明写进文档。
- Git Bash 中 `/c/…` 路径传给 node 会被解析为 `D:\c\…`；传给 node 的路径写成 `C:/…`。
- 不要运行 `python -`，它会等待标准输入。
- 从 Bash 调用 PowerShell 可能被安全策略拦截，需使用专用工具。
- Cargo 按文件时间判断是否需要重编；保留原时间的复制会让旧产物看起来仍是最新，还原时更新时间或重新写入。
- 编辑大文件用编辑工具并先定位行号；跨文件的机械替换才用脚本，并让锚点恰好匹配一次。

## 依赖与安装

- 不要求安装 pnpm 或创建 `node_modules`；`package.json` 只提供零依赖脚本入口。
- 新增依赖需要用户逐项拍板；0.x 依赖按 ADR-0001 精确锁版（`=x.y.z`），禁止 `^` / `~`。
- GPUI 与 gpui-kit 的定版版本与接入时的工具链要求见 [ADR-0001](../adr/0001-tech-stack.md)；宿主源码已正式依赖该栈。

## 验证环境

执行 `cargo check --workspace`、`cargo test --workspace`、`cargo fmt --all -- --check`、`cargo clippy --workspace --all-targets -- -D warnings` 可复核当前环境；其中 `x86_64-pc-windows-msvc` 是当前唯一安装的 target。改动后的按文件检查使用 `node scripts/verify.mjs <文件…>`，细节见[开发指南](README.md)。
