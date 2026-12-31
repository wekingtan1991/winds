# Winds 功能基线

本页列出 Winds 的功能全景、22 个场景基线与明确非目标，是范围的真相源。

## 功能全景与取舍

范围参考 Windows 11 当前版本文件管理器的公开功能，并结合高密度文件管理场景裁剪。下表按功能域列出取舍：

| 功能域 | 具体功能 | 取舍 | 备注 |
| --- | --- | --- | --- |
| 导航 | 导航窗格（快速访问、固定、主页）、地址栏（`~`、引号、双反斜杠）、面包屑、前进后退、多标签页 | ✅ | 核心 |
| 视图 | 超大、大、中、小图标、列表、详细信息、平铺、内容、列视图、同屏多栏、紧凑视图 | ✅ | 全部保留 |
| 排列 | 按名称、类型、大小、日期排序，分组，列头自定义 | ✅ | 排序键快照归 `winds-core` |
| 选择 | 单选、Shift 连选、Ctrl 隔选、Ctrl+A、框选、反选 | ✅ | 纯逻辑归 `winds-view-logic` |
| 操作 | 新建、重命名（F2）、复制、剪切、粘贴、删除、彻底删除、撤销、属性（Alt+Enter）、进度与取消通知 | ✅ | 撤销语义见 [ADR-0004](../adr/0004-undo-semantics.md) |
| 搜索过滤 | 搜索框、增量过滤、结构化搜索结果 | ✅ | 过滤在后端完成 |
| 预览 | 预览窗格、详细信息窗格、缩略图、Quick Look | ✅ | 图片、文本与 Markdown；不做音视频 |
| 拖放 | 拖入、拖出、OLE、资源管理器互拖、框选拖 | ✅ | OLE 组件随对应票拍板 |
| 集成 | 右键菜单（可自定义）、上下文工具栏、发送到、打开终端、OneDrive 状态、Git 信息 | ⚠️ | 右键与属性纳入；发送到与上下文工具栏待拍板；OneDrive、Git 后议；不做终端 |
| 系统 | 回收站、库、网络、此电脑、设置持久化、深色模式、托盘 | ✅/❌ | 回收站与根节点纳入；库与网络位置不纳入；不做系统监控、图表；托盘纳入，具体行为随票拍板 |
| 更新 | 应用内检查更新、更新包下载与验签 | ✅ | 单一稳定通道与验签见 [ADR-0005](../adr/0005-packaging-and-update.md)；打包载体另立 ADR |

## 22 个场景基线

tabs / split / keyboard / dragIn / dragOut / marquee / rename / createFolder / contextMenu / filter / scroll / quickLook / properties→openEntry / settings / watch / refresh / notifications / update / columns / grid / conflict / overlayA11y。

每个场景转为 `winds-view-logic` 或宿主的纯 Rust 测试名与必要的探针步骤文件，作为对应票的验收分母；测试名、步骤文件、承接票与状态见[验证场景](../development/performance/scenarios.md)「场景登记表」。`update` 场景尚未实现。音视频预览分支已裁剪，不进入场景基线。

## 明确非目标

- 终端与命令行集成。
- 系统监控、性能曲线与图表。
- 音视频预览。
- 云盘（OneDrive）深度集成与 Git 状态栏。
- 替代 Windows 任务管理器或管理系统服务。
- 全局系统快捷键：只处理应用内的键盘操作，不做系统级劫持。
- 全盘搜索与索引数据库。
- 管理员启动器、内核驱动与任何 Windows 服务。
- 开机启动：不提供应用内的开机启动设置，也不写系统启动项。
- 官网。
- 14 种语言国际化：不追求覆盖 14 种界面语言；文档以中文为唯一真相源，根 `README.md` 中英并列，不建 `docs-en`。
- 许可证与社区治理：以 Apache-2.0 单证开源，见 [ADR-0010](../adr/0010-open-source-license.md)；不维护行为准则、CODEOWNERS、FUNDING 与 CHANGELOG。
