# crates/winds-view-logic

选区、键盘、列定义与布局数学的纯逻辑层。

## 改了什么要做什么

- 实现选区、键盘、列定义或布局数学之前，先读 `docs/architecture/view-logic.md`、`docs/guide/selection.md`、`docs/guide/views.md` 与 `docs/design/hotkey.md`；页面仍是占位时，以其中已拍板的边界为准。
- **纯逻辑计算**（选区 / 键盘 / 列定义 / 布局数学 / 可见窗口换算）放这里，无 GPUI 依赖；`cargo test -p winds-view-logic` 直测，不起窗口。
- `VisibleRange` 等类型只表示视图持有的可见窗口；视图层只持可见窗口，不持有全量列表。
- 过滤与排序的权威数据操作在 `winds-core`；本 crate 只放无副作用的状态换算与请求描述，不重做全量过滤或排序。
- 目前有 `selection.rs` 可见窗口与选区模型、`navigation.rs` 键盘导航与滚动跟随意图、`marquee.rs` 框选矩形行区间换算、`window.rs` 可见行换算与分页窗口规划、`history.rs` 通用导航历史栈（前进/后退分支规则）、`keybinding.rs` 键位注册、大小写归一与冲突检测纯逻辑，以及 `sort.rs` 列头排序三态状态机与请求游标规划；显式依赖 `winds-core` 复用 `EntryId`、`EntryRow`、`PageResponse` 与 `SortIntent`。

## 约束

- 不依赖 GPUI、窗口或文件系统 IO。
- 不写全局可变状态；测试不依赖执行顺序。
- 新增模块用 `#[cfg(test)]` 就近写测试；测试名描述可观察行为（如现有 `clamp_keeps_the_visible_window_inside_total`）。
- 22 场景的验收测试名以 `scenario_case_` 开头，统一登记在 `docs/development/performance/scenarios.md`；实现时按登记名落测试并同步状态，`node scripts/scenario-registry.mjs` 核对双向漂移。
- 验证：`cargo test -p winds-view-logic`。
