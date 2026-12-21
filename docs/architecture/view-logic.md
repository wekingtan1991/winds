# 界面逻辑

本页说明 `crates/winds-view-logic` 的职责边界：存放不依赖 GPUI 与操作系统的纯视图逻辑。

## 职责

- 选区、键盘交互、列定义、布局数学等纯计算。
- 可见窗口计算（当前实现的 `VisibleRange` 及其裁剪逻辑）。
- 不持有全量条目列表，不直接做文件系统 IO，不拼装路径。

## 边界

- 不依赖 GPUI、窗口或平台 API；`cargo test -p winds-view-logic` 可脱离窗口直接运行。
- 过滤、排序与分页的权威实现在 `winds-core`；本 crate 只消费按页数据并计算视图侧纯逻辑。
- 不写全局可变状态，测试不依赖执行顺序。

## 当前实现

`crates/winds-view-logic/src/selection.rs` 目前提供 `VisibleRange::clamp` 与一个占位测试，其余模块随实现票补充。
