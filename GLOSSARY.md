# Winds 术语表

> 术语真相源。代码、文档与测试名统一使用下列措辞，避免同义漂移。
> 未拍板的条目标注「待定」，不编造定义。

| 术语 | 含义 |
|---|---|
| Operation | 一次用户可感知的文件操作单元（如重命名、删除） |
| Transaction | Operation 的执行单元；一个 Operation 对应一个 Transaction，两者都可包含多个条目；撤销以 Transaction 为边界 |
| Undo Scope | 撤销栈的作用域，会话内、每窗口独立，默认深度 20 |
| 占位文件 | 待定：具体语义随文件操作票拍板后填入 |
| EntryId | 视图层与 `winds-core` 之间传递的逻辑条目标识，不含路径字符串 |
| DirTarget | 视图层声明的监听目标，路径解析只在 `winds-core` 完成 |
| VisibleRange | 视图层持有的可见行窗口，半开区间 `[start, end)` |
| wedge | 当前押注的核心假设；「改 wedge」指改动它，需用户逐项拍板 |
| 撞灯 | 出现反面证据（改 wedge 不堆功能 / alpha 依赖失控 / 需改 ADR 或预算）时的停止条件，留痕进 `docs/known-issues.md` |
| 夹具 | 测试与性能测量用的固定文件集合，默认不超过 500 项 |
| 排序键快照 | 排序时为每个条目记录的排序依据，由 `winds-core` 生成与保存 |
| 语义令牌 | 按用途命名的令牌（canvas、surface-1、accent 等）；视图层只消费语义名，不写死色值 |
| 主题（theme） | `theme.json` 主题集合中的一组语义令牌值；顶层 `default` 指针指向生效主题，新增主题须先立 ADR |