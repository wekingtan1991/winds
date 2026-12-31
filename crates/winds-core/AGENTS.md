# crates/winds-core

文件操作、分页枚举与撤销语义。路径拼装与文件系统 IO 集中在本 crate。

## 改了什么要做什么

- 实现分页与文件列表、文件操作、撤销、路径与标识、数据契约中的某个主题之前，先读 `docs/architecture/core.md` 的对应分页；页面仍是占位时，以其中已拍板的边界为准。
- **分页或枚举接口**：保持单页上限 `MAX_PAGE_SIZE`（500），不得新增一次性返回整目录的 API；改这个常数等于改口径，先问用户（当前测试基线就是 500）。
- **过滤、排序、排序键快照**：实现与校验都在这里，视图层不重做。
- **路径处理**：join / normalize / 扩展名 / 盘符 / UNC / 占位文件判定用 `std::path::Path` / `PathBuf`；对外只接收逻辑标识（`EntryId`、`DirTarget` 或相对片段 + 根节点 id）和操作意图，不接收路径字符串。地址栏原始输入仅在用户输入意图边界由 `PathEngine::resolve_address` / `parse_address_text` 解析并校验，输出 `AddressLocation`（`DirTarget` + 展示文本/面包屑段），视图层只消费结果、不自行拼装或校验路径。
- **撤销**：Transaction 是撤销的最小回滚粒度；Undo Scope 会话内、每窗口独立、默认 20 步。引擎位于 `src/undo.rs` 与 `src/undo/`（`transaction`、`scope`、`naming`），回滚结果不回传路径，回收站与不替换移动分别经 `RecycleBin`、`NoReplaceRename` 能力接口注入（ADR-0009）；撤销事务类型与回滚结果的 `Debug` 输出排除路径与 token；文件操作写入事务随对应操作票接入。
- **错误上下文**：文件操作失败保留足够上下文（路径 + 操作名 + 错误源）供本地诊断，但路径不得进入日志、遥测或错误文案。

## 约束

- 不引入 GPUI 或窗口依赖；`cargo test -p winds-core` 必须能脱离窗口直接跑。
- 文件系统相关测试用真实临时目录；禁止用合成 mock 替代真实 IO 行为。
- 路径相关逻辑必须有 Windows 真实路径测试（含 UNC 与中文路径）。
- 当前骨架已有 `contract.rs` 的逻辑标识、`diagnostics` 的诊断上下文与脱敏摘要、`batch` 的跳过并汇总结构、`paths` 的路径引擎、`undo` 的撤销事务引擎，以及 `listing`、`watch`、`operations`、`undo` 各自的 `thiserror` 错误枚举；新增逻辑先写测试再实现（全项目规则见 `docs/coding-standards.md` 的「测试组织」）。
- **目录监视**：`watch` 模块定义同步后端能力接口 `DirectoryWatchBackend` 与编排 `DirectoryWatch`（`DirTarget` 解析、去抖合并、溢出降级重枚举、注销生命周期），刷新走 `ListingEngine::refresh`；Windows 实现由宿主 `src/platform/` 提供并注入，本 crate 不直连 `ReadDirectoryChangesW`（见 ADR-0009，口径见 `docs/architecture/core/watch.md`）。
- Windows 专属文件系统能力（占位判定、介质判定、回收站等）以能力接口定义在本 crate，Windows 实现由宿主 `src/platform/` 提供并注入；不在本 crate 新增 Windows API 直连（既有 `listing/identity.rs` 的 NTFS 身份探测保持现状），见 [ADR-0009](../../docs/adr/0009-windows-fs-capability-ownership.md)。
- 验证：`cargo test -p winds-core`；或 `node scripts/verify.mjs crates/winds-core/src/<改动文件>`。
