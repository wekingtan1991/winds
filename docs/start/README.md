# 什么是 Winds

本页说明 Winds 的产品定位与范围。Winds 是使用 Rust 与 GPUI Kit 原生界面的 Windows 文件管理器，目标是让常用文件浏览与操作保持流畅、美观。

## 定位

Winds 计划提供文件浏览、文件操作、搜索过滤、Quick Look（图片、文本、Markdown）、列视图与同屏多栏；不包含终端、系统监控、图表与音视频预览。完整的取舍见[功能基线](../specs/feature-baseline.md)。

## 当前状态

仓库骨架、占位模块与验证脚本已建立，`cargo test --workspace` 可以通过，但还没有可用的应用界面或安装包。本页随首个可运行版本补充安装与上手内容。

## 继续阅读

- [架构](../architecture/README.md)：目录职责、边界与数据流。
- [开发指南](../development/README.md)：本地构建与验证方式。
