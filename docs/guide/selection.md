# 选择

本页说明 Winds 的选择模型范围。选择逻辑属于纯视图逻辑，计划放在 `winds-view-logic`。

## 计划范围

依据[功能基线](../specs/feature-baseline.md)，支持：

- 单选。
- Shift 连选。
- Ctrl 隔选。
- Ctrl+A 全选。
- 框选。
- 反选。

## 约束

- 选区只保存 `winds_core::contract::EntryId` 逻辑标识，不保存路径字符串，见[编码规范](../coding-standards.md#架构红线)。
- Ctrl+A 采用「全选标记 + 排除集合」语义：全选时只记标记，翻页后用户取消选择的条目进排除集合，新条目自动选中，不收集全量 id，也不新增全量返回 API。
- Shift 连选与框选以可见窗口内的锚点换算行区间；锚点不在当前可见窗口时退化为以目标条目为锚点单选。
- 键盘导航只产出目标行与滚动跟随意图，不直接驱动滚动或界面状态。
- 跨刷新选择保持依赖 `EntryId` 稳定性，与目录分页枚举票的「稳定优先 + 退化重签」口径一致；选区模型不另设重签策略。
- 键盘与选择逻辑不得直接操作文件系统。

## 当前状态

`crates/winds-view-logic/src/selection.rs` 已实现 `SelectionModel` 与逻辑标识契约测试，`crates/winds-view-logic/src/navigation.rs` 与 `crates/winds-view-logic/src/marquee.rs` 分别提供键盘导航换算与框选矩形行区间换算；键盘与框选场景测试名按[验证场景登记表](../development/performance/scenarios.md)落地。

产品窗口已接入行点击、Ctrl 隔选、Shift 从锚点连选、Ctrl+A 全选标记、方向键/Shift+方向键/Home/End/PageUp/PageDown 导航与回车进入选中目录。选区高亮使用主题调色板 token，视图层只把当前可见窗口内的选中行换算为显示索引，切换目录或重排时清空选区；地址栏编辑态下列表不抢占按键。框选与反选交互仍随对应票补齐。
