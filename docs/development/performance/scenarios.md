# 验证场景

本页说明用于界面与性能验证的场景来源与处置。当前没有可执行的场景步骤文件。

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
- 场景文件命名、步骤格式与检查字段待窗口探针接入票确定；当前没有步骤文件。

## 当前状态

`tools/winds-probe/ui-smoke.mjs` 仅支持 `--help`；没有可执行的场景运行器。实现前不虚构步骤文件与字段名。
