# 异步端口模型

本 ADR 规定 Winds 端口 trait 的异步模型：签名机制、执行器归属与各层阻塞语义；用例层测试的驱动方式一并约定。

## 决策

- **端口全异步**：`winds-app` 的端口 trait（`ShellPort`、`DialogPort`、`UpdatePort`、`SettingsStore`）方法签名一律 `async`，采用 Rust 原生 async fn in trait（AFIT）；不引入 `async-trait` crate，不手动返回 `Pin<Box<dyn Future>>`。
- **泛型注入**：用例以泛型参数接受端口实现，宿主注入具体类型；端口 trait 不要求对象安全（dyn 兼容），需要共享时由宿主以 `Arc<P>` 泛型处理。
- **执行器归宿主**：`winds-app` 与 `winds-core` 不依赖任何异步运行时；`src-gpui` 宿主负责驱动 Future（GPUI 自带 executor 可直接使用）。不引入 tokio 等独立运行时；确有需要时修订本 ADR 并经用户拍板。
- **分层阻塞语义**：`winds-core` 的公开 API 保持同步实现；端口 async 方法内不得直接执行长阻塞调用，阻塞工作由宿主调度到后台执行，避免阻塞 executor 线程。
- **测试驱动**：`winds-app` 以 `futures-lite`（dev-dependency，精确锁版）的 `block_on` 驱动端口方法；测试替身与用例测试同文件就近定义，需要复用时再抽共享 stubs 模块（见 `crates/winds-app/AGENTS.md`）。
- **依赖登记**：`futures-lite` 纳入季度审查的依赖清单（见[技术栈](../architecture/tech-stack.md)的「依赖约束」）。

## 理由

- 大目录枚举、复制与回收站操作不应阻塞界面；端口层异步为宿主调度提供统一边界，纯逻辑层与用例层因此保持无运行时依赖。
- AFIT 与泛型注入是零额外依赖的实现路径；`async-trait` 会引入 proc-macro 依赖并为每次调用增加一次堆分配。
- 执行器归属宿主，executor 选型可以随 GPUI spike 的结论定，不绑死任何运行时。

## 后果

- 端口 trait 不是对象安全的：依赖 `dyn` 的设计（如全局端口注册表）不可用，宿主注入时持有具体类型。
- `winds-app` 的测试需要 `block_on`，由 dev-dependency `futures-lite` 承担。
- 若未来引入独立运行时（如 tokio），属架构变化，须修订本 ADR。
