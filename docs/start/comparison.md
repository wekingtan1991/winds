# 与 Windows Explorer 的对比

本页对照 Winds 的计划范围与 Windows Explorer 的功能取舍，不代表已实现的功能或性能优势。

## 计划覆盖

Winds 计划覆盖文件浏览、文件操作、搜索过滤、Quick Look（图片、文本、Markdown）、多种文件视图、列视图、同屏多栏与拖放。取舍清单见[功能基线](../specs/feature-baseline.md)。

## 与 Explorer 的差异

- Winds 计划使用 Rust + GPUI Kit 原生界面；当前尚未实现，不能给出性能或内存数据。
- 不做终端、系统监控、图表与音视频预览。
- 右键菜单计划全自绘，不消费第三方 Shell 扩展。

## 当前状态

没有可运行的产品可供实测对比；本页不写速度、内存或体验上的绝对结论。
