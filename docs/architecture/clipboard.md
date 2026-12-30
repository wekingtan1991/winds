# 剪贴板格式

本页记录 Winds 剪贴板交换的载荷格式与归属边界，已随基础文件操作票拍板；Windows API 实现随后续宿主注入票落地。

## 载荷

Winds 与资源管理器及其它外壳来源交换时使用下列两个剪贴板格式，与 Windows 外壳约定一致：

- `CF_HDROP`：外壳项路径列表（`DROPFILES` 结构），承载条目本身。
- `Preferred DropEffect`：32 位 DWORD 标志，声明粘贴意图；`DROPEFFECT_COPY`（1）为复制，`DROPEFFECT_MOVE`（2）为剪切移动。

- Winds 作为来源时同时写两个格式：复制粘贴写 `DROPEFFECT_COPY`，剪切粘贴写 `DROPEFFECT_MOVE`。
- Winds 作为目标时先读 `Preferred DropEffect` 决定粘贴意图，格式缺失或值不可识别时按复制处理（保守默认，不因外部数据猜测移动语义）。

## 归属与边界

- 剪贴板的读写承载在 `winds-app` 的 `ShellPort`，Windows 剪贴板 marshaling 由宿主平台层实现；`winds-core` 不触碰剪贴板 API，保持跨目标编译。
- 路径字符串只在宿主剪贴板适配层与核心解析边界之间出现：来源侧宿主持逻辑标识向核心换取绝对路径后写入载荷；目标侧外部路径经核心地址解析与根注册成为逻辑目标后才进入操作引擎。视图层只持逻辑标识与粘贴意图，用例编排不经手路径。
- 粘贴意图进入核心后落到 `FileOperationsEngine::transfer` 的 `PasteIntent`（复制或移动）；剪切标记本身是视图层会话状态（逻辑标识集合），核心不持久化剪切状态。

## 与其它能力的衔接

- 文件操作语义见[文件操作](core/operations.md)：同卷移动走改名语义，跨卷移动降级为复制加删除，冲突一律拒绝不覆盖。
- OLE 拖入拖出（外部资源管理器互拖）复用同一载荷格式，落地票按本页边界实现。
