# 验证场景

本页说明用于界面与性能验证的场景来源与处置。当前已支持帧计时步骤文件，功能场景步骤尚未实现。

## 场景基线

[功能基线](../../specs/feature-baseline.md) §2 列出 22 个交互场景基线：

- 布局与导航：tabs、split、columns、grid。
- 键盘与指针：keyboard、dragIn、dragOut、marquee。
- 文件操作与菜单：rename、createFolder、contextMenu、properties→openEntry、conflict。
- 状态与刷新：filter、scroll、quickLook、settings、watch、refresh、notifications、update、overlayA11y。

## 处置

- 这些场景计划翻成 `winds-view-logic` 的纯逻辑测试名与必要的探针步骤文件，作为对应票的验收分母。
- 音视频预览分支已裁剪，不进入场景验收。
- 更新（`update`）场景尚未实现。
- 场景文件命名、步骤格式与检查字段见[帧跟踪](frame-trace.md)；当前已落地的步骤类型只有 `frame-timing`。

## 当前状态

`tools/winds-probe/ui-smoke.mjs` 已支持 `frame-timing` 步骤（见[帧跟踪](frame-trace.md)）；功能场景的步骤类型与运行器尚未实现，实现前不虚构步骤文件与字段名。
