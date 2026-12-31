# resources/ 资源规则

- `theme.json` 是设计 tokens 的唯一真相源；结构为命名主题集合（顶层 `default` 指针 + `themes` 映射），当前默认主题为深色「石墨深色」（`graphite`）。主题模型见 ADR-0008，画布、四级 surface 与双轨语义色约束见 ADR-0003；不在别处复制色值。
- 令牌全用语义名；读取方只读 `default` 指向的主题，按语义字段消费，不感知主题名。选区 / 焦点 / 遮罩叠色以 `tint` 百分比记录，颜色合成在视图代码完成。
- 新增主题（含浅色）须先立 ADR 并逐主题通过对比度校验；不要在 `themes` 下私自加条目。
- 生产代码禁止 `rgb(`：唯一例外是 `src-gpui/src/frontend/theme.rs`（读取并映射 `theme.json`）。
- 改动 tokens 是设计决策，按拍板规则先征得用户同意；不要自行补色值或切换主题模式。
- 不要在别处再建一份 tokens 副本。
