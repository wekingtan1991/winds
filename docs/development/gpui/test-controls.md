# 测试控制

本页说明 Winds 测试控制与测试实例隔离的实现范围。当前实现覆盖产品窗口宿主与帧计时探针实例，包含隔离实例的标识目录清理、进程内模拟键鼠动作、窗口截图与状态快照。

## 当前实现

- 标识：`WINDS_TEST_ID` 取 `winds-test-<名称>`（小写字母、数字与连字符，最长 40 字符），不与真实实例共用单实例锁与设置；数据目录位于 `%APPDATA%\Winds\instances\<标识>` 与 `%LOCALAPPDATA%\Winds\instances\<标识>`。隔离实例取得单实例锁后先清除同标识上次强杀残留的目录再重新创建，被拦截的二次启动不创建目录；正常退出（关闭最后一个窗口，或经 `--probe-exit-ms`、`--test-actions`、`--test-screenshot`、`--test-state` 自动退出）时由应用本体整体删除这两个目录，直接带 `WINDS_TEST_ID` 启动、未经 `ui-smoke` 驱动的实例同样如此。
- 产品窗口：普通启动打开并聚焦产品窗口，关闭最后一个窗口即退出；隔离实例默认隐藏启动、窗口 `focus:false` 不抢焦点，二次启动同标识实例被单实例锁拦截并直接退出，不同标识可并存。`--probe-active` 使隔离实例窗口成为活动窗口（`focus:true`），`--probe-exit-ms` 让隔离实例在窗口打开后按指定毫秒经关闭路径退出，均只用于隔离实例。
- 输入控制：隔离产品实例可用 `--test-actions <文件>` 在窗口打开后顺序执行模拟动作，完成后经关闭路径正常退出；该参数要求 `WINDS_TEST_ID`，且不与 `--probe-exit-ms` 同时使用。动作文件格式为 `{ "version": 1, "actions": [ ... ] }`，每条动作带 `"action"` 字段：
  - `move`：`x`、`y`（窗口内逻辑像素坐标）。
  - `click`：`x`、`y`，可选 `button`（`left`、`right`、`middle`，默认 `left`）、`count`（1–8，默认 1）、`modifiers`（`ctrl`、`alt`、`shift`、`meta`/`win` 或 `fn`，用 `+` 或 `,` 连接）。
  - `down` / `up`：`x`、`y`，可选 `button`、`modifiers`。
  - `drag`：`from` 与 `to` 为 `[x, y]`，可选 `button`、`steps`（1–256，默认 8）、`modifiers`。
  - `scroll`：`x`、`y`、`dx`、`dy`，可选 `unit`（`pixel` 或 `line`，默认 `pixel`）、`modifiers`。
  - `key`：`key` 为组合键字符串（如 `ctrl+a`、`enter`、`f2`）；`type`：`text` 为逐字符输入的文本。
  - `wait`：`ms` 为 1–60000 的等待毫秒数。
  - `wait-loaded`：`maxMs` 为 1–60000 的上限毫秒数；等待当前已加载页面且无在途或失败的分页请求（每 10 ms 轮询一次；覆盖首页加载与列头点击后的重排/重试），满足后向标准错误输出一行 `winds: page loaded entries=<总数> enumerationMs=<枚举毫秒>` 供驱动安排后续测量，超时未满足以退出码 2 结束。
  - `open-conflict`：可选 `undoable`、`batch`（布尔，默认均为 `false`）；在固定样例冲突上打开覆盖冲突对话框，只产生决策、不传输任何文件，供探针步骤在粘贴接线落地前驱动对话框。
  动作通过窗口自身的输入管道在进程内派发，不移动系统指针、不调用系统级输入注入，也不激活窗口，因此不影响前台焦点窗口；动作之间刷新并同步画出一帧，再让出事件循环至多一个平台帧回调（上限 60 ms）。鼠标类动作派发前先把挂起的状态变化画成一帧再命中测试，与键盘派发前窗口自行补画脏帧对称。文件非法或动作无效时实例在打开窗口前以退出码 2 结束，错误摘要不回显路径或文件内容。
- 截图与状态：隔离产品实例可用 `--test-screenshot <PNG 文件>` 与 `--test-state <JSON 文件>`，两者均要求 `WINDS_TEST_ID`，不与 `--probe-exit-ms` 同时使用，可与 `--test-actions` 组合：先按顺序执行动作，再刷新并同步画出一帧，让出事件循环后截图并写状态，最后经关闭路径退出。截图通过 `Window::render_to_image`（`gpui-kit` 的 `test-support` 特性）把窗口自己的渲染目标回读为 RGBA PNG 并写盘，只含 Winds 自身窗口内容，不截屏、不含桌面；父目录不存在时自动创建，截图或状态写入失败以退出码 2 结束且摘要不回显路径。状态快照经临时文件改写保证原子落盘，格式为 `{ "version": 1, "window": { "scaleFactor", "active", "visible", "viewportWidth", "viewportHeight" }, "page": { "breadcrumbs", "address", "addressError", "editing", "columns", "sort", "listWindow", "selection", "menu", "inlineEdit", "confirm", "conflict", "delete", "undo", "opError", "status", "lastLoad" } }`，其中视口为逻辑像素；`page` 是 `ProductPage` 当前显示的面包屑标签、地址栏文本（编辑态为草稿、否则为规范化路径）、本地化校验错误文本或 `null`、地址栏是否处于编辑态、列标题、列头排序状态 `sort`（`field`/`direction` 为当前显式排序字段与方向的稳定小写标识、无显式排序时为 `null`，`aria` 与 `columnStates` 依次对应各列的当前无障碍标签与 `inactive`/`ascending`/`descending` 状态）、当前可见窗口采样 `listWindow`（`start` 为窗口起始行索引，`names` 与 `files` 分别为当前页前 16 个数据行名称与前 8 个文件名称的样本）、当前可见窗口的选区状态 `selection`（`rows` 为已选中数据行的绝对行索引，`focusedRow` 为键盘焦点行索引或 `null`，`selectAll` 为全选标记）、上下文菜单状态 `menu`（`open` 为弹层是否打开，`commands` 为当前菜单命令的稳定小写标识序列，`lastCommand` 为最近一次执行的命令标识或 `null`）、内联编辑器状态 `inlineEdit`（`active` 为编辑器是否激活，`error` 为已解析的本地化错误文案或 `null`，`lastCommit` 为最近一次成功提交的编辑类型 `rename` / `createFolder` / `createFile` 或 `null`）、永久删除强确认状态 `confirm`（`open` 为确认门是否打开，`count` 为确认覆盖的条目数或 `null`，`preview` 为预览条目名称样本，`title` 与 `dangerLabel` 为打开时的本地化标题与危险主按钮文案（关闭时为 `null`），`decision` 为本次打开已记录的决定 `allow` / `deny` 或 `null`，`lastDecision` 为最近一次返回的决定或 `null`；确认后允许会把待删除条目交给删除接线）、覆盖冲突对话框状态 `conflict`（`open` 为对话框是否打开，`name` 为冲突条目名称或 `null`，`undoable` 为替换是否可撤销，`batch` 为冲突是否属于批量粘贴，`targetBadges` 与 `incomingBadges` 为两侧差异徽标序列 `newer` / `larger`，`replaceLabel` 与 `cancelLabel` 为打开时的本地化主按钮与取消按钮文案（关闭时为 `null`），`decision` 为本次打开已记录的决定或 `null`，`lastDecision` 为最近一次返回的决定 `skip` / `keep_both` / `replace` / `cancel`（勾选应用全部时带 `+all` 后缀）或 `null`）、删除状态 `delete`（`last` 为最近一次删除运行的结局 `recycled` / `permanent` / `gate` / `failed` 或 `null`，`pending` 为确认门背后待删除的条目数，`busy` 为删除运行是否在途）、撤销状态 `undo`（`last` 为最近一次撤销的结局 `done` / `partial` / `failed` / `empty` 或 `null`，`depth` 为当前窗口撤销栈深度，`busy` 为回滚是否在途）、操作错误 `opError`（最近一次删除或撤销失败的本地化文案或 `null`）、状态栏文本，以及 `lastLoad`（最近一次成功加载页面的枚举观测 `{ "durationMs", "total" }`，无观测时为 `null`），供性能工具留痕读取。
- 探针：`winds --perf-probe` 打开 1200×800 逻辑像素窗口，`focus:false` 且关闭非活动与省电帧节流；按预热、静止标定、场景三段采集 GPUI 帧事件，写 trace 后自动退出。探针同样使用隔离标识的数据目录与单实例锁。
- 驱动：`tools/winds-probe/ui-smoke.mjs` 生成隔离标识、启动实例、回收 trace 或产品窗口结果；`product-window` 步骤在实例正常退出后核对应用本体已删除标识目录，并在 `finally` 中保留 `cleanIdentity` 兜底，覆盖实例超时被强杀的路径。`behavior` 步骤组合 `--test-actions`（可选）、`--test-screenshot` 与 `--test-state`，把截图与状态写到同一输出目录并判定状态断言、像素基线（按缩放因子分档）与多次截图稳定性。`arch-scale` 步骤在一个真实产品会话里先后打开两档规模夹具目录（`wait-loaded` 等待加载并以标记同步），驱动侧用 PowerShell 按固定节奏采样进程私有内存并取中位，两档内存增量之差交由 `scripts/lib/perf-judge.mjs` 判定（见[性能测量](../performance.md)）。目录枚举的耗时由 `EngineDirectoryPort` 在每次成功加载后记录（`lastLoad` 观测），只作留痕不判门禁。探针实现在 `src-gpui/src/frontend/test_control/`（`input.rs`、`state.rs`、`trace.rs`），产品窗口宿主在 `src-gpui/src/host.rs`。

## 计划范围

- 残留清理：驱动本身被强杀后留下的标识目录兜底清理入口尚未实现。

## 约束

- 测试控制只能驱动隔离实例，不能影响用户正在运行的应用、系统设置或正在使用的桌面。
- 模拟输入只在进程内派发给目标窗口，禁止系统级键鼠注入或改变前台窗口。
- 可能显示界面的操作先单独确认安静再重复，尽量少触发，并清理临时注册项。
- 不抢焦点、不截取整个桌面；相关礼仪见根 `AGENTS.md` 的「不要打扰正在使用的桌面」。
- 测试实例不执行真实危险操作；模拟数据使用虚构值，不写开发者机器的用户名或私有路径。
