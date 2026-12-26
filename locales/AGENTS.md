# locales/ 文案规则

- `zh-CN/` 是源语言；`en-US/` 与以后其他语言按同一键位补齐译文，不单独发明文案。
- 用户可见文字（界面、托盘、返回给界面的错误）不写进代码，写进本目录；代码里不硬编码中文等待翻译。
- 中文界面文案与文档用书面语：不用第二人称、不用口语；同一概念措辞保持一致，术语以根 `GLOSSARY.md` 为准，完整规则见 `docs/development/i18n.md` 的「文案规则」。
- 日志、panic、错误源码与代码注释不翻译；代码注释用英文。
- 键格式、文件格式与占位符语法以 `docs/development/i18n.md` 为准；首批文案在 `<locale>/ui.json`，改动后运行 `node scripts/locale-check.mjs`。
