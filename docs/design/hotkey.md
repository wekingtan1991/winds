# 快捷键

本页说明 Winds 应用内键位的数据结构、冲突规则与默认键表，是视图层键位的唯一真相源。

## 键位数据结构与冲突规则

键位逻辑位于 `crates/winds-view-logic/src/keybinding.rs`，无 GPUI 依赖。`Modifiers` 记录 Ctrl、Alt、Shift、Meta 四个逻辑修饰位，`LogicalKey` 记录与平台无关的逻辑主键，`KeyChord` 组合两者表示一个键组合。宿主在事件边界把原生按键转换为 `KeyChord`，界面各处不硬编码按键。

`KeyChord::new`、`KeyTable::from_bindings` 与 `KeyTable::resolve` 统一把 ASCII 小写字母归一为大写，数字与其它字符保持原样；宿主传入小写字母不会与默认键表静默失配，大小写变体重复声明也按冲突拒绝。

`CommandIntent` 只描述命令意图，不含路径字符串、条目标识或界面句柄。`KeyTable` 以 `Vec` 保持声明顺序，构造时校验全部绑定，且只提供只读查询，不提供运行期注册入口。

键表内冲突按以下规则判定：

- 左右同名修饰键归一为同一逻辑位，修饰键顺序无关，Ctrl+Shift+A 与 Shift+Ctrl+A 视为同一键组合。
- 规范化后同一键组合出现两次即判冲突，无论两次绑定的意图是否相同；`KeyTable::from_bindings` 返回包含冲突键组合与双方意图的错误，禁止后声明静默覆盖。
- 仅支持单键组合，不支持多键序列。
- 鼠标的 Shift 连选、Ctrl 隔选与框选拖拽属于修饰键参与的指针行为，由选区模型处理，不进入键表，也不参与冲突检测；键盘 Shift+方向键的选区扩展见「未绑定与指针行为」一节。

## 默认键表

默认键表由 `default_key_table()` 提供，覆盖功能基线已记录的全部键位，并补齐导航与常用键。按键格式遵循文档规范，键名之间用 `+` 连接且不加空格。

### 已记录键位

下表三条来自功能基线与既有设计文档，纳入默认键表。

| 按键 | 命令意图 | 操作 |
| --- | --- | --- |
| F2 | `Rename` | 重命名 |
| Alt+Enter | `OpenProperties` | 打开属性 |
| Ctrl+A | `SelectAll` | 全选 |

### 补齐键位

下表补齐单窗格骨架所需的导航与常用键，与 Windows 11 文件管理器的习惯一致。

| 按键 | 命令意图 | 操作 |
| --- | --- | --- |
| Up | `MoveUp` | 上移一行 |
| Down | `MoveDown` | 下移一行 |
| Home | `MoveToFirst` | 移至首行 |
| End | `MoveToLast` | 移至末行 |
| PageUp | `PageUp` | 上移一页 |
| PageDown | `PageDown` | 下移一页 |
| Alt+Left | `NavigateBack` | 后退 |
| Alt+Right | `NavigateForward` | 前进 |
| Alt+Up | `NavigateToParent` | 返回父目录 |
| Ctrl+L | `FocusAddressBar` | 聚焦地址栏 |
| Ctrl+F | `FocusSearch` | 聚焦搜索框 |
| Enter | `OpenSelected` | 打开选中条目 |
| Escape | `CancelOrClearSelection` | 取消或清除选择 |
| F5 | `Refresh` | 刷新 |
| Delete | `DeleteSelected` | 删除选中条目 |
| Shift+Delete | `PermanentDeleteSelected` | 彻底删除选中条目 |
| Ctrl+Z | `UndoLast` | 撤销上一步操作 |

### 未绑定与指针行为

反选在功能基线中列为选择能力，但暂无默认按键；`CommandIntent::InvertSelection` 已保留，按键留待后续界面票确定。复制、剪切与粘贴按键暂不绑定，避免未实现命令出现假键位。

Shift 连选、Ctrl 隔选与框选拖拽由选区模型消费修饰键与指针事件，不占用键组合，也不参与冲突检测。键盘 Shift+方向键的选区扩展由选区模型按锚点与方向处理，不占用键位机制，也不参与冲突检测，该组合暂无默认键位。

## 待定范围

快捷键自定义与用户覆盖层尚未拍板；若日后支持用户覆盖默认键表，通过独立覆盖层实现，不放宽键表内的冲突拒绝规则。Escape 与弹层关闭的归属随弹层票确定。原生按键到 `KeyChord` 的转换与页面级分发已由 `src-gpui/src/frontend/keys.rs` 按默认键表接入 Ctrl+L（`FocusAddressBar`）、Alt+Left/Right/Up（后退、前进、父目录）、Ctrl+A（`SelectAll`）、方向键/Home/End/PageUp/PageDown（列表导航）、Enter（`OpenSelected`）、Escape（编辑态取消、列表态清除选择）、Delete 与 Shift+Delete（删除与彻底删除）、Ctrl+Z（撤销）与 Shift+方向键选区扩展；Shift 方向键不占用键位机制，由宿主按无 Shift 键组合解析导航意图后交选区模型处理。其余命令键随对应界面票接入。IME 组合期间的命令键屏蔽与直通边界随宿主按键转换票拍板。Numpad 上的 Home、End、PageUp、PageDown 与死键变体尚未入表，是否扩展 `LogicalKey` 或由宿主归一到现有导航键仍需拍板。

不提供全局系统快捷键与系统级劫持；Winds 只处理应用内的键盘操作。
