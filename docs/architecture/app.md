# 用例与端口

本页说明 `crates/winds-app` 的用例编排职责，以及端口 trait 对副作用的隔离方式。

## 当前端口

`crates/winds-app/src/ports/` 现有四个占位端口 trait，各自携带独立错误枚举：

| 端口 | 用途 | 专属错误枚举 |
| --- | --- | --- |
| `ShellPort` | 外壳交互 | `ShellError` |
| `DialogPort` | 原生对话框 | `DialogError` |
| `UpdatePort` | 应用更新 | `UpdateError` |
| `SettingsStore` | 设置持久化 | `SettingsError` |

## 边界

- 用例编排放在 `winds-app`，不直接调用系统或平台 API；副作用经端口 trait 由宿主实现。
- 文件操作与路径逻辑在 `winds-core`，纯视图逻辑在 `winds-view-logic`，不在本 crate 重复实现。
- 每个端口自带错误枚举（`thiserror`），不跨端口复用，变体随对应用例票补齐；端口错误不携带路径，`UserFacingError` 只输出 `locales/` 键对应的脱敏摘要（脱敏红线见[编码规范](../coding-standards.md)）。
- 各 crate 顶层模块之间不新增依赖环，由 `node scripts/module-cycles.mjs` 检查。

## 当前实现

端口目前是空 trait 占位，四个端口的独立错误枚举与脱敏摘要映射已定义；异步模型已拍板（[ADR-0007](../adr/0007-async-port-model.md)）：方法签名一律 async（AFIT）、用例泛型注入、执行器归宿主、`winds-core` 保持同步实现。方法的具体签名与错误变体随对应用例票确定；新增端口属于架构变化，需要同步核对[编码规范](../coding-standards.md)的“架构红线”与对应 ADR。
