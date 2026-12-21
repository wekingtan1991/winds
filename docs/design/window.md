# 窗口与主题

本页说明 Winds 的窗口外观与主题约束。当前界面尚未实现，以下为已经拍板的内容。

## 主题

- 默认主题为「暖石墨」（`warm-graphite`，深色）；主题模型与新增主题条件见 [ADR-0008](../adr/0008-theme-model.md)。
- 设计 tokens 的唯一真相源是 `resources/theme.json`；画布与四级 surface 的色值及发丝边框约束见 [ADR-0003](../adr/0003-visual-tokens.md)。
- 生产代码禁止 `rgb(`，唯一例外是 `src-gpui/src/frontend/theme.rs`。
- 主题加载与 Palette 缓存集中在 `frontend/theme.rs`；其他模块只使用语义化的 Palette 字段。

## 窗口

- 采用 GPUI Kit 原生窗口；窗口尺寸、标题栏样式与系统主题集成细节尚未拍板。
- 窗口行为遵循根 `AGENTS.md` 的“不要打扰正在使用的桌面”：不抢焦点，测试实例使用隔离标识。

## 待定项

窗口最小尺寸、布局分区、标题栏与焦点样式待对应界面规格票确定；确定前不在文档中写入具体数值。
