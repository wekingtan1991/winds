# 界面逻辑

本页说明 `crates/winds-view-logic` 的职责边界：存放不依赖 GPUI 与操作系统的纯视图逻辑。

## 职责

- 选区、键盘交互、列定义、布局数学等纯计算。
- 可见窗口计算（当前实现的 `VisibleRange` 及其裁剪逻辑）。
- 不持有全量条目列表，不直接做文件系统 IO，不拼装路径。

## 边界

- 显式依赖 `winds-core`，直接复用 `winds_core::contract::EntryId` 作为选区与导航的逻辑标识，不自建最小 trait 或泛型映射层；依赖方向为 `winds-view-logic` → `winds-core`，无环。
- 不依赖 GPUI、窗口或平台 API；`cargo test -p winds-view-logic` 可脱离窗口直接运行。
- 过滤、排序与分页的权威实现在 `winds-core`；本 crate 只消费按页数据并计算视图侧纯逻辑，不持有全量条目列表，不拼装路径。
- 键盘导航换算只产出目标行与滚动跟随意图，不直接驱动滚动、焦点或文件系统操作；视图层只持可见窗口。
- 列头排序的三态状态机（`sort.rs` 的 `SortController`）只持有显式 `SortIntent` 并规划下一页请求的游标与排序意图，不比较条目，也不保存条目列表。
- 不写全局可变状态，测试不依赖执行顺序。

## 当前实现

`crates/winds-view-logic/src/selection.rs` 提供 `VisibleRange::clamp` 与 `SelectionModel`（单选、Shift 连选、Ctrl 隔选、全选标记与排除集合、反选，只保存逻辑标识）；`crates/winds-view-logic/src/navigation.rs` 提供键盘导航目标与滚动跟随意图换算；`crates/winds-view-logic/src/marquee.rs` 提供框选矩形到可见行区间的换算；`crates/winds-view-logic/src/window.rs` 提供像素滚动偏移到可见行的防御性换算（`visible_rows`），以及只持单页的 `PageWindow` 与未加载区间翻页请求规划（`request_for_visible`）；`crates/winds-view-logic/src/history.rs` 提供通用导航历史栈 `NavigationHistory<T>`（重复当前不重复入栈、跳转新位置截断前进分支、越界进退保持不动）；`crates/winds-view-logic/src/keybinding.rs` 提供键组合规范化、命令意图、冲突检测与默认键表，规则见[快捷键](../design/hotkey.md)；`crates/winds-view-logic/src/sort.rs` 提供列头排序的三态状态机 `SortController`、列指示状态与排序变更后的分页请求规划（`SortPageTarget`）及探针状态用的稳定键名。
