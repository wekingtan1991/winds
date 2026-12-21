# 用例与端口

本页说明 `crates/winds-app` 的用例编排职责，以及端口 trait 对副作用的隔离方式。

## 当前端口

`crates/winds-app/src/lib.rs` 现有四个占位端口 trait：

| 端口 | 用途 |
| --- | --- |
| `ShellPort` | 外壳交互 |
| `DialogPort` | 原生对话框 |
| `UpdatePort` | 应用更新 |
| `SettingsStore` | 设置持久化 |

## 边界

- 用例编排放在 `winds-app`，不直接调用系统或平台 API；副作用经端口 trait 由宿主实现。
- 文件操作与路径逻辑在 `winds-core`，纯视图逻辑在 `winds-view-logic`，不在本 crate 重复实现。
- 每个端口自带错误枚举（`thiserror`），不跨端口复用，变体随对应用例票确定；错误消息不含路径（脱敏红线见[编码规范](../coding-standards.md)）。
- 各 crate 顶层模块之间不新增依赖环，由 `node scripts/module-cycles.mjs` 检查。

## 当前实现

端口目前是空 trait 占位；异步模型已拍板（[ADR-0007](../adr/0007-async-port-model.md)）：方法签名一律 async（AFIT）、用例泛型注入、执行器归宿主、`winds-core` 保持同步实现。方法的具体签名与错误变体随对应用例票确定；新增端口属于架构变化，需要同步核对[编码规范](../coding-standards.md)的“架构红线”与对应 ADR。
