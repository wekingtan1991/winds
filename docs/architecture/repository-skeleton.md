# Winds 仓库骨架

本页给出 Winds 的目标目录形态与分层纪律，尚未创建的部分随对应票补齐。

```
winds/
├── .github/workflows/        # L2 PR CI / L3 nightly / L4 release
├── AGENTS.md                 # 根红线 + 验证矩阵 + T/P 级别 + 环境坑
├── GLOSSARY.md               # Operation/Transaction/Undo Scope/占位文件
├── Cargo.toml                # workspace；dev opt-level=2 / quick / test 三 profile
├── start.bat                 # dev 自动重建循环
├── package.json              # 零依赖，仅 scripts（.mjs 胶水入口）
├── .node-version             # Node 版本来源
├── crates/
│   ├── winds-core/           # 文件操作、分页枚举、撤销与数据契约
│   ├── winds-view-logic/           # 选区/键盘/列定义/布局数学（无 GPUI，cargo test 直测）
│   ├── winds-app/            # 用例编排 + 端口 trait（ShellPort/DialogPort/UpdatePort/SettingsStore）
│   └── winds-update/         # 尚未创建：更新校验
├── src-gpui/                 # 包名 winds：宿主/窗口/主题/快捷键/单实例/视图
│   ├── frontend/
│   │   ├── theme.rs          # theme.json 加载+映射+Palette 缓存（唯一允许 rgb( 的文件）
│   │   ├── regions.rs        # Region 缓存视图
│   │   ├── tables/           # 文件列表（uniform_list + delegate）
│   │   ├── pages/  dialogs/  menus/  test_control/
│   └── platform/             # data.rs / instance.rs / windows.rs（叶子模块）
├── tools/
│   ├── winds-probe/          # 窗口探针：JSON steps 驱动（当前支持帧计时步骤）
│   ├── perf/                 # new-fixture.ps1 / perf-check.ps1 / frame-timing.mjs
│   └── dev/                  # clean-temp.ps1 等
├── scripts/                  # .mjs 胶水：verify（按文件映射）/stage-part/dev-hold
├── resources/theme.json      # 设计 tokens 唯一真相源
├── locales/
│   ├── zh-CN/                # 源语言
│   └── en-US/
├── docs/
│   ├── README.md             # 文档导航索引
│   ├── adr/                  # ADR 与索引
│   ├── specs/                # 产品规格与功能基线
│   ├── architecture/         # 架构、仓库骨架与 core 子页
│   ├── design/               # 设计原则与窗口/视图/快捷键
│   ├── development/          # 构建、环境、性能、测试分层与文档规范
│   ├── guide/                # 用户指南与设置子页
│   ├── start/                # 入门
│   ├── agents/issue-tracker.md  # Linear MCP 版
│   ├── known-issues.md       # 诚实留痕
│   └── roadmap.md            # 抽象角色版路线图
├── .scratch/                 # 一次性产物（收口即删）
└── README.md                 # 中英并列
```

## 三个设计要点

- **`winds-view-logic` 是纯 Rust crate**：无 GPUI 依赖，普通 `cargo test` 直测。选区、键盘、列定义与布局数学都放在这里，是测试自动化的最大杠杆。
- **`theme.rs` 是唯一允许 `rgb(` 的文件**：其他文件不得硬编码颜色，色值以 `resources/theme.json` 为唯一真相源。
- **`vendor/` 暂时不存在**：只有被上游缺陷阻断时才建立 `vendor/` 并维护补丁台账，见 [ADR-0001](../adr/0001-tech-stack.md)。

## 分层纪律

- 编译目标强制：CI 用 `cargo clippy --target aarch64-apple-darwin -p winds-core -p winds-view-logic -p winds-app`，避免 Windows API 实现进入这些 crate；Windows 专属文件系统能力的接口在 `winds-core`、实现由宿主在 `src/platform/` 提供（见 [ADR-0009](../adr/0009-windows-fs-capability-ownership.md)）；本机需先 `rustup target add aarch64-apple-darwin`。
- 脚本守依赖环：`scripts/module-cycles.mjs` 拒绝顶层模块依赖环。
- 端口 trait 隔离副作用：`winds-app` 定义 `ShellPort`、`DialogPort`、`UpdatePort` 与 `SettingsStore`，特权操作不直接调用系统 API。
