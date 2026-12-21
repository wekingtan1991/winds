# 撤销语义

本页说明 Winds 撤销模型已经拍板的语义、回滚粒度与作用域。

## 粒度与作用域

- **Transaction** 是撤销的最小回滚粒度：一次撤销回到该 Transaction 开始前的状态。
- 一个 Operation 可以包含多个条目；Transaction 边界的具体场景见 [ADR-0004](../../adr/0004-undo-semantics.md)。
- **Undo Scope** 为会话内、每窗口独立，默认深度为 20 步。

## 约束

- 撤销状态由 `winds-core` 管理；视图层只发出撤销意图（不做 redo，见 [ADR-0004](../../adr/0004-undo-semantics.md)），不复制操作日志。
- 涉及真实的文件系统副作用时必须可回滚或明确提示不可回滚，具体交互待界面票拍板。
- 术语统一使用 `Operation`、`Transaction`、`Undo Scope`，定义见根目录 `GLOSSARY.md`。

## 当前实现

`winds-core` 目前只有类型占位与最小测试，撤销栈与事务实现尚未开始。
