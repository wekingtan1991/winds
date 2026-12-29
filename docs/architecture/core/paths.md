# 路径与标识

本页说明 Winds 对路径拼装与视图层标识传递的边界约束。

## 边界

- 视图层只传逻辑标识与操作意图，不传完整路径字符串。逻辑标识实现为 `EntryId` 与 `DirTarget`。
- `join`、`normalize`、扩展名、盘符、UNC 与占位文件判定全部在 `winds-core` 内完成，使用 `std::path::Path` 与 `PathBuf`。
- 视图层不假设路径分隔符；不根据字符串推断相对路径。
- 端口接口接收的是意图，不是路径字符串；后端负责越界（`..`）、非法盘符、UNC 与占位文件的校验。

## 测试要求

- 路径相关逻辑必须有 Windows 真实路径测试，包含 UNC 路径与中文路径。
- 文件操作失败保留路径、操作名与错误源用于本地诊断，但路径不得回传视图层或进入日志、遥测与错误文案。

## 当前实现

`crates/winds-core/src/paths.rs` 提供 `PathEngine`。`parse_root` 解析盘符与 UNC 并规范化绝对路径，`join`、`normalize` 与 `normalize_relative` 仅通过 `std::path::Path` 与 `PathBuf` 拼装和折叠路径，`extension`、`drive_letter`、`unc_parts` 提供条目属性。越界 `..`、非法盘符与畸形 UNC 返回带内部诊断上下文的 `PathsError`，跨边界只暴露脱敏 locale 键。

`RootId` 与 `PlaceholderState` 的定义位于[数据契约](contract.md)，由本模块重导出。后端启动时注册绝对根目录并取得 `RootId`；视图层与端口只传 `EntryId`、`DirTarget`、相对片段与 `PathIntent`。`PathEngine::make_entry_id` 签发的路径派生标识仅用于内部路径往返解析；分页条目的标识由核心按文件系统身份签发，规则见[EntryId 签发与稳定性](contract.md#entryid-签发与稳定性)。引擎从逻辑标识还原内部路径，并按意图校验占位文件：读取与定位允许按需下载，写入、重命名与删除在占位或状态未定时拒绝。平台专属的占位属性探测由 `PlaceholderProbe` 接口接入，其 Windows 实现随 Windows 专属文件系统能力落地。
