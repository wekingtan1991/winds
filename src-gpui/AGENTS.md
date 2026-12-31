# src-gpui（包名 winds）

原生宿主、窗口、主题与界面入口。GPUI 接入与模块落地现状见 `docs/development/gpui.md`。

## 改了什么要做什么

- 实现界面、宿主或平台模块之前，先读 `docs/architecture/frontend.md`、`docs/architecture/host.md`、`docs/architecture/platform.md` 与 `docs/design/` 的对应页面；页面仍是占位时，以其中已拍板的边界为准。
- **宿主入口** `src/main.rs`：默认打开产品窗口，`--perf-probe` 走合成帧计时探针，`--perf-experience` 走真实列表体验层探针；窗口生命周期与参数解析在 `src/host.rs`，实例进入、单实例锁与数据目录布局在 `src/platform/`（叶子模块，不依赖 `frontend` 或 `host`）；`frontend` 不反向依赖 `host`，模块内引用用 `super`/`self` 相对路径。页面级键位转换在 `src/frontend/keys.rs`，复用 `winds-view-logic` 默认键表，已接 Ctrl+L、Alt+Left/Right/Up 与 Escape（机制见 `docs/design/hotkey.md`），其余键位随对应界面票接入。
- **主题**：`src/frontend/theme.rs` 是唯一允许出现 `rgb(` 的文件；设计 tokens 真相源是 `resources/theme.json`（见 `resources/AGENTS.md`），其他文件禁止硬编码颜色。
- **平台能力实现**：`src/platform/` 实现 `winds-core` 定义的文件系统能力接口（占位判定、介质判定、回收站、目录监视等）并在启动时注入；Windows API 实现集中在此（目录监视后端为 `src/platform/watch.rs`），不放进 `winds-core`（见 [ADR-0009](../../docs/adr/0009-windows-fs-capability-ownership.md)）。
- 界面模块：各模块落地现状见 `docs/development/gpui.md`；文件列表用 `uniform_list` + delegate。地址栏输入解析与面包屑目标由 `winds-core` 提供，前进/后退历史栈在 `winds-view-logic::history`，前端不自行拼路径或维护历史规则。列头点击排序只把列映射为 `SortField` 交给 `winds-view-logic::sort::SortController` 换算意图与游标，排序请求经 `PageRequest.sort` 发给 core。
- 新纯逻辑放到 `winds-view-logic` 或 `winds-core`；不要在前端做过滤、排序、分页或路径拼接。
- 界面核对与「不要打扰正在使用的桌面」规则见根 `AGENTS.md`；帧计时探针工具见 `tools/` 与 `docs/development/gpui/`。

## 约束

- 界面用户可见文字只进 `locales/`；不在代码里硬编码文案。装载、回退与占位符格式化在 `src/frontend/i18n.rs`；键格式与校验命令见 `docs/development/i18n.md`。
- 视图层只持可见窗口；不持有全量列表，不做文件监听；监听只声明 `DirTarget`。
- 接入 GPUI / gpui-kit 前需用户拍板；定版版本与接入时的工具链要求以 ADR-0001 为准。
- 当前可跑：`cargo check -p winds`、`cargo run -q -p winds`；测试 `cargo test -p winds`。headless 交互测试在 `src-gpui/src/frontend/tests.rs`（dev-dependency 开启 `gpui-kit/test-support`），能力边界与限制见 `docs/development/testing.md`。
- 探针步骤当前实现了 `frame-timing`（合成帧计时）、`experience`（真实列表帧计时与冷启动 / 切换 / 补页墙钟）、`product-window`（真实产品窗口生命周期）与 `behavior`（输入模拟、窗口截图与状态快照）；`--test-screenshot` 依赖 `gpui-kit` 的 `test-support` 特性提供的 `Window::render_to_image`。
