# crates/winds-app

用例编排与端口 trait。

## 改了什么要做什么

- 新增用例或端口之前，先读 `docs/architecture/app.md`；以其中已拍板的边界为准。
- **用例编排**在本 crate（`src/usecases/`）；副作用经端口 trait 隔离。端口在 `src/ports/`：`DirectoryPort` 已提供异步 `list_page` 与同步 `resolve_address`（地址栏文本解析，错误经 `DirectoryError::Paths` 映射脱敏 `MessageKey`）；`ShellPort`、`DialogPort`、`UpdatePort`、`SettingsStore` 仍是占位 trait，各端口自带独立错误枚举。
- 端口实现由宿主层提供；本 crate 不直接调用系统或平台 API。
- 底层文件系统能力（占位判定、介质判定、回收站）不新增为端口：接口与语义在 `winds-core`，Windows 实现由宿主注入（见 [ADR-0009](../../docs/adr/0009-windows-fs-capability-ownership.md)）；端口只承载用例层编排的副作用。
- 文件操作与路径逻辑在 `winds-core`，纯视图计算在 `winds-view-logic`；不要在本 crate 重复实现。
- 新增用例必须可测：用实现了端口 trait 的测试替身，不启动真实窗口；替身与用例测试同文件就近定义（`#[cfg(test)]` 内），第二个用例需要复用时再抽共享 stubs 模块。

## 约束

- 各 crate 顶层模块之间不新增依赖环；改完跑 `node scripts/module-cycles.mjs`。
- 不引入 GPUI 依赖；`cargo test -p winds-app` 可直跑。
- 异步模型见 [ADR-0007](../../docs/adr/0007-async-port-model.md)：端口签名一律 async（AFIT），用例泛型注入，执行器归宿主；`winds-app` 与 `winds-core` 不依赖异步运行时。测试用 `futures-lite`（dev-dependency）的 `block_on`。
- 导航切换取消语义：`DirectoryNavigation::navigate` 取消旧 `CancelToken`；`load_page` 对陈旧目标或取消后的迟到结果返回 `PageLoad::Cancelled`，不产出页面。`resolve_address` 只解析地址文本为 `AddressLocation`，失败不改当前导航目录。
- 宿主边界：用例 Future 在宿主主线程 executor 驱动；端口实现把阻塞调用调度到后台 executor，只跨 `Send + 'static` 数据。AFIT 不保证 `Send`，不在端口 trait 上加 `Send` 约束。
- 验证：`cargo test -p winds-app`。