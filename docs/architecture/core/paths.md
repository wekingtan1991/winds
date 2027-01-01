# 路径与标识

本页说明 Winds 对路径拼装与视图层标识传递的边界约束。

## 边界

- 视图层只传逻辑标识与操作意图，不传完整路径字符串。逻辑标识实现为 `EntryId` 与 `DirTarget`。
- `join`、`normalize`、扩展名、盘符、UNC 与占位文件判定全部在 `winds-core` 内完成，使用 `std::path::Path` 与 `PathBuf`。
- 视图层不假设路径分隔符；不根据字符串推断相对路径。
- 端口接口接收的是意图，不是路径字符串；后端负责越界（`..`）、非法盘符、UNC 与占位文件的校验。唯一例外是地址栏原始输入：视图层只把用户录入的文本作为解析意图交给导航用例，由 `winds-core` 解析并规范化为逻辑目标与展示文本，视图不拼装或校验路径。

## 路径边界策略

- **内部文件系统调用统一走扩展长度形式**：真实 IO（枚举、撤销回滚与后续文件操作）在调用点把规范化后的绝对路径转换为 `\\?\C:\...` 或 `\\?\UNC\server\share\...`（`PathEngine::extended_io_path`）。转换是幂等的，已带前缀的输入原样保留；驱动器根 `\\?\C:\` 是唯一保留尾分隔符的形态。展示文本、注册根与条目标识始终用普通形式，不携带前缀。
- **超长路径在两种部署环境行为一致**：扩展长度形式不受机器 `LongPathsEnabled` 策略影响，策略开或关都按同一套行为工作（真实 >260 字符临时目录测试固定）。
- **新建与重命名的名称合法性**（`validate_new_entry_name`，按 Windows 原生语义）：保留设备名（CON、PRN、AUX、NUL、COM1-9、LPT1-9，含带扩展名形式如 `CON.txt`，大小写不敏感）不可作文件名；尾点与尾空格按外壳惯例拒绝；`< > : " / \ | ? *` 与控制字符拒绝；单段以 UTF-16 计量不超过 255（`MAX_ENTRY_NAME_UNITS`）；前导点与空格合法。用户可见反馈走 `error.paths.invalid_entry_name` 键。
- **根注册与地址栏匹配大小写不敏感**（Windows 语义）：`register_root` 与地址栏根匹配对完整路径（含 UNC server/share 与目录尾段）做大小写不敏感比较，同一路径异大小写注册为同一根，地址栏输入命中已注册根而不退化为卷根锚点；显示文本与 `EntryId` 不改写用户输入的大小写，锚点保持注册时的拼写。
- **清单 longPathAware 声明随构建后合并落地**：上游 `gpui_platform` 对 `gpui` 的 Windows 依赖写死了 `windows-manifest` 特性，清单资源 ID 1 已被 gpui 内嵌清单占用，链接期 `/MANIFEST:EMBED` 会因资源重复（CVT1100）失败且无特性开关可用。落地方式是链接后合并：`scripts/manifest-longpath.mjs`（Windows Kits `mt.exe`）把 `longPathAware=true` 合入 `RT_MANIFEST` 资源 #1，保留既有 PerMonitorV2 与 SegmentHeap，含重抽取自检；`dev-watch` 在构建成功后自动执行，失败只告警不中断重建。`scripts/build.mjs` 打包链落地时须同票接入同一脚本（见打包落地票）。语义边界（2027-01-01 实测，策略关闭机器上清单注入前后探针均失败）：`longPathAware` 不能绕过机器 `LongPathsEnabled` 策略——策略开启时带声明的进程获得非 `\\?\` 调用的超长路径能力、未声明则仍截断在 260，策略关闭时所有进程都被截断；因此非 `\\?\` 调用点在策略关闭机器上的行为仍取决于机器策略。

## 测试要求

- 路径相关逻辑必须有 Windows 真实路径测试，包含 UNC 路径、中文与 emoji 文件名、保留设备名、尾点尾空格与超过 260 字符的深嵌套路径。
- 文件操作失败保留路径、操作名与错误源用于本地诊断，但路径不得回传视图层或进入日志、遥测与错误文案。

## 当前实现

`crates/winds-core/src/paths.rs` 提供 `PathEngine`。`parse_root` 解析盘符与 UNC 并规范化绝对路径（盘符统一为大写，`c:\x` 与 `C:\x` 注册为同一个根），`join`、`normalize` 与 `normalize_relative` 仅通过 `std::path::Path` 与 `PathBuf` 拼装和折叠路径，`extension`、`drive_letter`、`unc_parts` 提供条目属性。越界 `..`、非法盘符与畸形 UNC 返回带内部诊断上下文的 `PathsError`，跨边界只暴露脱敏 locale 键。`validate_new_entry_name` 是新建与重命名的名称合法性门，`extended_io_path` 是内部 IO 的扩展长度转换门；枚举与撤销回滚的文件系统调用点已接入。

地址栏输入解析同样在 `winds-core`：`parse_address_text` 去除首尾空白并接受成对外层引号，展开 `~`、`~\\` 与 `~/` 到调用方传入的用户目录，折叠 Windows 重复分隔符并保留 UNC 前导双斜杠，规范化盘符与卷根；空输入、相对路径、不配对引号、`~name` 等未支持形式与伪装盘符返回 `PathsError::InvalidAddress`。`PathEngine::describe_location` 把逻辑目标描述为 `AddressLocation`（完整显示文本与 `LocationSegment` 列表，每个段自带祖先 `DirTarget` 与显示文本，供面包屑展示与跳转）；`ListingEngine::describe_location` 先经快照条目索引解析引擎自签的目录标识（`fs:` 与 `degraded:`），再交给路径引擎描述。`PathEngine::resolve_address` 把地址文本解析为可导航位置，已注册根内的路径以最长匹配的已注册根为锚点，否则注册卷根（盘符卷或 UNC 共享根）为锚点。锚点与段均为逻辑标识加展示文本，视图层不自行拼路径。

`RootId` 与 `PlaceholderState` 的定义位于[数据契约](contract.md)，由本模块重导出。后端启动时注册绝对根目录并取得 `RootId`；视图层与端口只传 `EntryId`、`DirTarget`、相对片段与 `PathIntent`。`PathEngine::make_entry_id` 签发的路径派生标识仅用于内部路径往返解析；分页条目的标识由核心按文件系统身份签发，规则见[EntryId 签发与稳定性](contract.md#entryid-签发与稳定性)。引擎从逻辑标识还原内部路径，并按意图校验占位文件：读取与定位允许按需下载，写入、重命名与删除在占位或状态未定时拒绝。平台专属的占位属性探测由 `PlaceholderProbe` 接口接入，Windows 实现由宿主在 `src/platform/` 提供并注入（见 [ADR-0009](../../adr/0009-windows-fs-capability-ownership.md)），随对应实现票落地。
