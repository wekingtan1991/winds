# GPUI 开发

本页说明 `src-gpui` 的模块结构、平台边界、GPUI 接入前提与验证方式。GPUI 依赖已按 ADR-0001 接入，定版版本与 spike 结论见 ADR-0001。

## 当前结构

`src-gpui` 的包名是 `winds`，入口为 `src/main.rs`。主题、列表动画、帧计时探针、产品窗口宿主底座、单窗格三区骨架、分页列表、地址栏导航、行选区与键盘导航、自绘上下文菜单基座、内联重命名/新建、文件操作对话框、右下角操作卡组与操作汇总槽/详情面板已落地，其余界面模块随实现票完成。

| 路径 | 当前状态 | 计划职责 |
| --- | --- | --- |
| `src/main.rs` | 产品窗口默认入口，并提供 `--perf-probe` 探针入口 | 宿主启动入口 |
| `src/host.rs` | 已实现产品窗口生命周期、参数解析与单实例拦截退出 | 宿主编排与窗口生命周期 |
| `src/directory_port.rs` | 已实现基于 `winds-core` 分页枚举引擎与地址解析的后台目录端口 | 宿主侧目录枚举端口实现 |
| `src/frontend/theme.rs` | 读取 `resources/theme.json`，含调色板与字体解析、数值范围校验、组件库主题投影与测试 | 主题加载与 Palette 缓存；唯一允许 `rgb(` 的文件 |
| `src/frontend/i18n.rs` | 已实现文案装载、缺失键回退 zh-CN 与占位符格式化 | 多语言文案装载与格式化 |
| `src/frontend/regions.rs` | 已实现单窗格三区区域渲染、地址栏/面包屑与编辑态、可点击排序列头（指示箭头与无障碍标签）及列表状态文案 | 区域视图与缓存 |
| `src/frontend/keys.rs` | 已实现 GPUI 按键到 `KeyChord` / 命令意图转换、修饰键归一与 Shift 导航键解析，复用默认键表 | 宿主按键转换与分发 |
| `src/frontend/tables/` | 已实现基于 `winds-core` 条目行的虚拟化列表、行点击、主题色选区高亮、行内编辑挂载与探针动画 | 文件列表（`uniform_list` 与 delegate） |
| `src/frontend/pages/` | 已实现 `ProductPage` 分页加载、导航历史、选区与排序控制、行内重命名/新建编辑器、菜单分发、操作汇总接线与测试控制 | 页面视图与用例协调 |
| `src/frontend/menus/` | 已实现自绘上下文菜单基座：组件库 `PopupMenu`、按选区生成基础命令、键盘导航与延迟锚定弹层 | 菜单模型与自绘菜单呈现 |
| `src/frontend/dialogs/` | 已实现永久删除强确认、覆盖冲突与零成功告知对话框：组件库 `Dialog` 自绘壳、决定回调回传页面与 headless 测试 | 文件操作对话框视图 |
| `src/frontend/cards/` | 已实现右下角操作卡组：运行中粘贴卡的取消与字节平滑进度条、成功卡 5/10 秒倒计时与悬停/聚焦暂停、超三张折叠条循环与状态栏按钮收放、模态遮罩下不响应指针、减少动画时长归零；部分失败/取消/撤销降级不入卡组，由状态栏汇总槽与提醒卡承载 | 非模态操作反馈覆盖层 |
| `src/frontend/test_control/` | 已实现探针参数、时间线、帧事件记录、trace 序列化、隔离实例模拟输入动作、窗口截图与状态快照 | 测试控制钩子 |
| `src/platform/` | 已实现数据目录布局、隔离目录清理、实例准备（`instance.rs`）与 Windows 单实例锁 | 平台适配与系统集成（叶子模块，不依赖 `frontend` 或 `host`） |

## 平台边界

- 视图层只持可见窗口，不持有全量条目，不做过滤、排序、分页或路径拼接。
- 不依赖 GPUI 的纯逻辑放在 `winds-view-logic` 或 `winds-core`；界面层只消费它们的输出。
- 副作用经 `winds-app` 的端口 trait 进入宿主实现，不把平台 API 暴露给视图层与纯逻辑层。
- 设计 tokens 的唯一真相源是 `resources/theme.json`；除 `frontend/theme.rs` 外不允许出现 `rgb(`。

## 接入前提

- [ADR-0001](../adr/0001-tech-stack.md) 记录技术栈定版版本、接入时的工具链要求与 spike 结论；文档不重复写死版本号。
- 引入外部依赖前需要用户逐项拍板（T1），并按 ADR-0001 精确锁版，禁止 `^` / `~`。
- 起步不 vendor；只有被上游缺陷阻断时才按[第三方代码与补丁](gpui/vendor.md)处理。

## gpui-kit 弹层与主题接入事实

以下事实按锁定的 `gpui` 0.3 与 `gpui-kit` 1.1 源码核对，接入对话框、通知或内置图标前先满足对应前置条件：

| 主题或组件 | 源码核实行为 | 落地要求与现有代码关系 |
| --- | --- | --- |
| 窗口根 `Root` 与弹窗状态 | 组件库的对话框与通知通过根插件挂载窗口状态实体；未挂载时调用 `window.open_dialog` 或 `window.push_notification` 会因找不到状态实体直接 panic | 生产窗口已用 `gpui_kit::open_window` 挂载根插件（见上文落地事实）；headless 测试与探针实例经同一包装打开页面 |
| 默认 `Assets` 与图标 | 默认 `AssetSource` 为空实现；不挂载资产源时，按资源路径解析的内置 SVG 图标不绘制 | 启动链已挂载 `gpui_kit::assets::Assets`（对话框关闭 X 等库图标依赖它）；自有单色图标用 `svg().data(...)` 内嵌字节 |
| 组件库主题投影 | `Theme` 除前景与光标色外，还被弹层、按钮、输入框读取背景、边框、圆角、主按钮、危险色、遮罩色与动效字段 | 扩展 `install_component_theme` 同步投影全部消费字段，并用全局主题断言测试逐字段核对 |
| 模态 `Dialog` 默认值 | 默认开启点遮罩关闭与卡片阴影；默认入场为 250ms 下滑，不读通用动效时长 | 用 `.overlay_closable(false)`、`.shadow_none()` 与 `.entrance(DialogEntrance::Fade)` 覆写；Fade 读取主题普通动效时长与入场曲线 |
| 通知动画与叠放层 | 库通知列表在进出场动画闭包中逐帧重设阴影，且通知层用最高延迟优先级压过对话框 | 去阴影进度卡与撤销卡不用库通知列表承载，改放页面自绘非模态覆盖层；其层级位于对话框遮罩之下 |

生产窗口已用**库窗口打开助手** `gpui_kit::open_window` 挂载根插件：`src/host.rs` 经它包装 `base::Root` 打开产品窗口，保留返回的 `ProductPage` 实体句柄供测试控制读取状态快照，启动链同时挂载 `gpui_kit::assets::Assets` 以绘制库内置图标。该路径的落地事实：

- 助手在异步任务完成后返回 `(AnyWindowHandle, Entity<V>)`，宿主的 `wait_loaded`、状态快照与截图回读都经该句柄与页面实体访问，不触碰外层 `Root`。
- 未挂载根插件时调用 `window.open_dialog` 会因找不到状态实体直接 panic；后续新窗口入口一律走同一助手，不手动包装 `Root`。

`window.open_dialog` 的初始焦点与动效有内建约束：

- 库在弹窗挂载后的下一帧调度初始焦点：只有对话框壳仍持焦时才移到首个 Tab 停靠子项；应用在打开或 builder 内主动聚焦过的控件会保留焦点。需要初始焦点落在取消按钮时，用一次性标记或预置 `FocusHandle` 显式聚焦，不要每次 builder 重建都抢焦点。
- `Dialog` 的 Fade 入场与退出共用 `MotionTokens.duration_normal` 与 `easing_enter`；开启系统减少动画时，库内所有入场方式与退出时长自动归零。因此主题投影应把 `duration_normal` 对齐 `motion.base`（200ms），而不是沿用库默认 180ms；`duration_slow` 对齐 `motion.enter`（240ms）。
- 不使用 `AlertDialog` 的默认居中页脚与内建变体图标承载文件操作冲突或强确认；用 `Dialog` 加自定义 `.footer(...)` 与 `Catalogs` 解析文案，避免库默认按钮语言资源混入英文或默认文案。

弹层绘制顺序按 GPUI 的延迟优先级模型确定，不能靠普通样式数字提升：

- `Root` 把插件层作为应用视图之后的全屏子节点渲染，弹窗、提示与工具提示层位于页面普通子节点之上。
- 弹出菜单与下拉框使用 `deferred` 并配 `layer_priority(POPUP_PRIORITY)`：从页面渲染时它位于页面普通内容之上、所有模态遮罩之下；从某个弹窗内部渲染时，它落在该弹窗层之上、后续更高层弹窗之下。
- 页面末尾自绘的非模态进度卡组是普通页面子节点，天然位于 `Root` 弹窗遮罩之下；设计基线据此规定模态期间卡组不交互且被遮罩覆盖，不引入数值型 `layerOrder` 令牌。
- SVG 上色走 alpha 掩膜：GPUI 把 SVG 光栅化后只取像素 alpha 与 `.text_color(...)` 相乘，单张 SVG 是单色图形，内嵌多色填充也不会按原色显示；内置图标须保证笔画 alpha 不透明，图标缓存按字节哈希，嵌入字节须保持一致。

## 当前界面实现与设计规则的差异

`docs/design/` 记录已确定的界面设计规则；下表列出当前代码与目标设计规则之间尚待实现票收敛的差异，阅读时不把目标值误认为已落地现状。目标规则分别见[窗口与主题](../design/window.md)、[文件视图](../design/views.md)、[文件操作界面](../design/file-operations-ui.md)、[右键菜单设计](../design/context-menu.md)与[错误与跳过汇总](../design/error-summary.md)。

| 界面区域 | 当前代码现状 | 目标设计规则摘要 |
| --- | --- | --- |
| 列表行几何与焦点 | 选中底色已按 `fg` 中性叠色合成并随动画插值；聚焦仍加 `border_l_2()` 使内容横移，行间仍有发丝线与行入场动画，控件外框焦点环未统一绘制 | 中性圆角底块、固定预留槽、1px 焦点内描边、零位移与无行入场淡入 |
| 列宽与表头对齐 | 修改日期等列宽取 `regions.rs` 固定常量（修改日期为 150），行外层与表头内边距基准不一致 | 列宽 176/120/112、大小右对齐与按窗格宽度的显隐阈值 |
| 排序与选区 | 点击列头时清空选区并把滚动偏移重置到顶部 | 按 `EntryId` 保持选区并滚动到首个选中项可见 |
| 内联重命名与新建 | 已用 `InputState` 处理输入法组合期按键与忙碌守卫；失焦尝试提交非空改动，失败恢复原值并暂存草稿，提供非模态「继续编辑」恢复；失败错误在编辑器下方的非交互气泡呈现，过期提交响应按草稿修订号丢弃 | 气泡与输入编辑器的无障碍关联暂以 accessible label 承载（组件库尚无 description 接口），danger 图标暂以色点替代，待图标管线落地后收敛 |
| 右键菜单内容模型 | `ContextMenuPlan` 已按五类目标（单选文件、单选文件夹、多选开上限两侧、背景目录）生成模型，删除按介质分级（固定盘普通菜单只有删除、Shift 变体追加彻底删除、无回收站介质只有彻底删除），不可用条件置灰；无快捷键角标 | 已接入键位角标规则、打开方式与新建文件子菜单随对应端口落地 |
| 批量结果与进度界面 | 已落地状态栏汇总槽、非模态详情面板（分组明细、重试失败项、点击行定位）、分级提醒卡、零成功/整体失败告知框与自绘进度卡组；状态栏同时显示项目计数与行内/地址错误文本。汇总槽与卡组同列叠放、提醒卡与卡组同列共存；明细定位只覆盖已加载窗口内的条目 | 跨页定位端口留待后续，其余规则已按设计收敛 |

菜单弹层的实现方式按现行基座继续沿用，不另换手写裸定位容器：

- 菜单内容基座使用组件库 `PopupMenu` 构建命令与分隔线，通过 `deferred(anchored())` 挂载并调用 `snap_to_window_with_margin` 保留窗口边缘 8px 间距，优先级取 `layer_priority(POPUP_PRIORITY)`。
- 后续按目标类型扩展菜单项时，优先检查 `PopupMenu` 的公开样式与项构造接口能否满足项高、内边距、危险色与焦点态；无法覆写的内联默认值再局部定制菜单壳，不改动全局依赖源码。

## 测试与验证

- 界面行为测试使用 gpui-kit 的 headless 测试（`#[gpui_kit::test]`，Windows 已实证可用），最小用例在 `src-gpui/src/frontend/tests.rs`，列头排序与快照游标衔接用例在 `src-gpui/src/frontend/sort_tests.rs`，选区、键盘导航与分页衔接用例在 `src-gpui/src/frontend/selection_tests.rs`，内联编辑器用例在 `src-gpui/src/frontend/pages/inline_edit_tests.rs`，强确认对话框用例在 `src-gpui/src/frontend/dialogs/confirm_tests.rs`，告知对话框用例在 `src-gpui/src/frontend/dialogs/notice_tests.rs`，操作汇总页面用例在 `src-gpui/src/frontend/pages/summary_tests.rs`；能力边界与限制见测试分层页的测试金字塔一节。headless 平台不读像素，视觉回归走窗口探针的 `behavior` 步骤（真实窗口截图回读、状态断言与像素对照）与[窗口探针](gpui/probe.md)。
- 产品窗口宿主与单窗格三区骨架已接入，数据目录布局、隔离实例入口与帧计时探针步骤文件的说明见 `docs/development/gpui/`。
- 分层与命令见[测试分层](testing.md)，按改动选择验证范围见根 `AGENTS.md`。
