# crates/winds-app

用例编排与端口 trait。

## 改了什么要做什么

- 新增用例或端口之前，先读 `docs/architecture/app.md`；页面仍是占位时，以其中已拍板的边界为准。
- **用例编排**在本 crate；副作用经端口 trait 隔离。现有四个占位端口：`ShellPort`、`DialogPort`、`UpdatePort`、`SettingsStore`（`src/ports/`），各端口自带独立错误枚举。
- 端口实现由宿主层提供；本 crate 不直接调用系统或平台 API。
- 文件操作与路径逻辑在 `winds-core`，纯视图计算在 `winds-view-logic`；不要在本 crate 重复实现。
- 新增用例必须可测：用实现了端口 trait 的测试替身，不启动真实窗口；替身与用例测试同文件就近定义（`#[cfg(test)]` 内），第二个用例需要复用时再抽共享 stubs 模块。

## 约束

- 各 crate 顶层模块之间不新增依赖环；改完跑 `node scripts/module-cycles.mjs`。
- 不引入 GPUI 依赖；`cargo test -p winds-app` 可直跑。
- 当前端口是占位 trait；异步模型已拍板（[ADR-0007](../../docs/adr/0007-async-port-model.md)）：签名一律 async（AFIT）、用例泛型注入、执行器归宿主，测试用 `futures-lite`（dev-dependency）的 `block_on`。方法签名随用例票补；变动端口属于架构变化，先核对 `docs/coding-standards.md` 的「架构红线」与对应 ADR。
- 验证：`cargo test -p winds-app`。
