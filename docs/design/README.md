# 设计原则

本页列出 Winds 的界面设计基线。产品尚未实现，以下为已拍板的内容；屏幕规格与动效细节随设计票补充。

## 外观与主题

- 默认主题为「暖石墨」（`warm-graphite`，深色）；主题模型与新增主题条件见 [ADR-0008](../adr/0008-theme-model.md)。
- 设计 tokens 的唯一真相源是 `resources/theme.json`：命名主题集合，令牌全用语义名。画布与四级 surface 的色值及发丝边框约束见 [ADR-0003](../adr/0003-visual-tokens.md)。
- 界面字体采用可再分发的开源字体（Noto Sans SC、JetBrains Mono，OFL 许可）；字体文件是否随安装包内嵌待打包 ADR。
- 改动 tokens 属于设计决策，先征得用户同意再改 `theme.json`。
- 生产代码禁止 `rgb(`，唯一例外是 `src-gpui/src/frontend/theme.rs`；其他文件不得硬编码颜色。

## 界面与交互

- 以文件浏览、文件操作、搜索过滤、Quick Look、列视图与同屏多栏为重点；不做终端、系统监控、图表与音视频预览。
- 视图层只持可见窗口；筛选、排序与分页由 `winds-core` 完成后按页返回。
- 界面文案来自 `locales/`，中文为源语言。

## 待定内容

窗口尺寸与屏幕级布局的数值尚未拍板；设计票明确前不补写未定值。字体文件内嵌与字重选择待打包 ADR。
