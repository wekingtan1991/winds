# src-gpui（包名 winds）

原生宿主、窗口、主题与界面入口。GPUI 依赖待 ADR-0001 的 spike 定版后接入，当前为占位宿主。

## 改了什么要做什么

- **宿主入口** `src/main.rs`：现在读取 `resources/theme.json` 并打印 canvas / mode；GPUI 接入、窗口、单实例、快捷键随宿主票落地。
- **主题**：`src/frontend/theme.rs` 是唯一允许出现 `rgb(` 的文件；设计 tokens 真相源是 `resources/theme.json`（见 `resources/AGENTS.md`），其他文件禁止硬编码颜色。
- **界面模块**：`src/frontend/{regions,tables,pages,dialogs,menus,test_control}` 与 `src/platform/windows.rs` 当前均为占位；文件列表用 `uniform_list` + delegate（随界面票实现）。
- 新纯逻辑放到 `winds-view-logic` 或 `winds-core`；不要在前端做过滤、排序、分页或路径拼接。
- 界面核对与「不要打扰正在使用的桌面」规则见根 `AGENTS.md`；探针在 `tools/`（当前占位）。

## 约束

- 界面用户可见文字只进 `locales/`；不在代码里硬编码文案。
- 视图层只持可见窗口；不持有全量列表，不做文件监听；监听只声明 `DirTarget`。
- 不引入 GPUI / gpui-kit 依赖，直到用户拍板并确定精确版本（见 ADR-0001，spike 回填前不定稿）。
- 当前可跑：`cargo check -p winds`、`cargo run -q -p winds`；测试 `cargo test -p winds`。
- 窗口探针、截图与步骤文件当前只有占位（`tools/winds-probe/ui-smoke.mjs`）。
