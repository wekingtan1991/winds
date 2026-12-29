# 构建

本页说明 Winds 的 Cargo workspace、构建 profile、构建命令与构建产物的现状。打包与发布构建尚未实现。

## 工具链与目标

- Rust 版本约束见 `Cargo.toml` 的 `workspace.package.rust-version`；`edition` 同样以 `Cargo.toml` 为准。
- 仓库使用 MSVC 工具链，只需 `x86_64-pc-windows-msvc` target。使用 macOS target 做分层检查前，运行 `rustup target add aarch64-apple-darwin`。
- 分层检查命令为 `cargo clippy --target aarch64-apple-darwin -p winds-core -p winds-view-logic -p winds-app -- -D warnings`，由 CI 在 Linux runner 上运行；检查范围由目标 triple 决定，与主机系统无关。
- 目标平台仅 Windows；Winds 不提供其他系统的构建产物。

## 工作区

根目录 `Cargo.toml` 定义了四个 workspace 成员：

| 成员 | 包名 | 职责 |
| --- | --- | --- |
| `crates/winds-core` | `winds-core` | 文件操作、分页、过滤排序、路径与撤销 |
| `crates/winds-view-logic` | `winds-view-logic` | 不依赖 GPUI 的纯视图逻辑 |
| `crates/winds-app` | `winds-app` | 用例编排与端口 trait |
| `src-gpui` | `winds` | 原生宿主与界面，产品窗口宿主与单窗格三区骨架已落地 |

## Profile

Profile 配置以 `Cargo.toml` 为准，文档不重复具体数值：

- `dev`：日常开发与本地测量使用。
- `quick`：继承 `dev` 的轻量构建配置。
- `test`：测试使用的配置。

修改 profile 属于构建链变化，需同步核对根 `AGENTS.md` 的验证要求；调整优化级别可能影响性能测量口径，测量结果须注明构建 profile。

## 常用构建命令

- `cargo check --workspace`：编译检查。
- `cargo build -p winds`：构建产品窗口宿主。
- `cargo run -q -p winds`：运行产品窗口宿主并打开产品窗口。
- `cargo test --workspace`：运行全部测试。
- `cargo fmt --all -- --check`：格式检查。
- `cargo clippy --workspace --all-targets -- -D warnings`：Lint。

## 构建脚本与发布产物

当前没有 `scripts/build.mjs`、打包脚本或安装包生成逻辑；`start.bat` 只调用开发监视循环，不承担发布构建。已定的发布计划如下（细节见[测试分层](testing.md)与[发布](release.md)）：

- L2 PR CI 的检查内容以[测试分层](testing.md)为准（fmt、clippy、nextest 与 commit-lint）；release 构建不在 PR 执行。
- L3 nightly 运行 release 构建与 fps 采数观测（不判红）；探针全套与 `cargo audit` 待接入。
- L4 release 计划做干净的双架构构建、NSIS 安装包校验与静默安装、卸载、升级冒烟。

以上未接入部分在对应工具与工作流接入前均为计划，不作为当前可用命令。

## 资源与图标

当前 `resources/` 只有 `theme.json`（设计 tokens 真相源）。图标、截图、打包资源与相关生成脚本尚未建立；后续引入时遵循 `docs/development/docs-style.md` 的格式与命名规则，并更新本页。

## 构建产物与缓存

- Cargo 输出到 `target/`（被 `.gitignore` 忽略），`Cargo.lock` 随仓库提交。
- 不要手动修改 `Cargo.lock` 来解决版本问题；新增依赖属于需要用户拍板的事项，0.x 依赖须精确锁版（ADR-0001）。
- 当前没有独立的构建缓存清理脚本；常规清理使用 Cargo 自身的清理操作，清理前确认没有正在运行的构建与探针。

## 独立工作树

默认在主工作树目录按票切分支开发并共享 `target/` 缓存，只有主工作树被占用、工作区不干净或手动多窗口并行写不同票时才建独立工作树。独立工作树由 `node scripts/worktree.mjs` 建立与移除（`add <票号> <短名>`、`remove <票号>`，用法见 `scripts/AGENTS.md`）。注意 Cargo 按文件时间判断重编：不要用保留原时间的复制方式还原源文件。
