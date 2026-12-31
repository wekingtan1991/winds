# docs/ 文档规则

本文件规定 `docs/` 目录的维护规则，适用于修改或新增 `docs/` 下文档的代理。

- `docs/README.md` 是 `docs/` 的分主题导航索引：新增、删除或重命名文档或分卷时，同步更新其中的链接与一句话说明。
- 文档写法以 `docs/development/docs-style.md` 为准（受众分层、页面结构、行文与格式）；改文档时对照即可，不设前置必读。
- 文档语言：中文是唯一真相源，不建 `docs-en`；根 `README.md` 中英并列，其余文档中文单语。
- 占位页面保留 README 说明待实现后写入，不编造未拍板内容；技术栈定版版本与 spike 实测数字以 [ADR-0001](adr/0001-tech-stack.md) 为准，其他页面只留指针，不重复抄写数值。
- 改动 `docs/` 下的文件不要求先读 `docs/README.md`，也不设改动前必读门槛；索引只是导航。
- 新增或修改路径时核对链接目标存在；不复制别处已有规则的正文（唯一真相源在别处只留指针）。
- 文档标题锚点当作对外接口：被 `docs/` 内其他页面链接的标题，改名或移动时同步全部链接（`docs-lint` 会校验锚点）；今后被 changelog、Release 或安装包内帮助页引用过的标题保留原名，移动内容时在原页面保留同名标题、一两句概括与指向新位置的链接。
- 文档与仓库公开可见（许可证与协作方式见 [ADR-0010](adr/0010-open-source-license.md)）：不写内部账号、凭据、价格或未公开的计划；Linear 票号、分支名等开发过程不进 `docs/` 正文，进度归 Linear。
- 重写或拆分页面时保留原有的全部事实；过期事实先核对再改，不在重写中静默丢弃。
- 改动 `docs/` 下文档后运行 `node scripts/docs-lint.mjs <文件…>`，或经 `node scripts/verify.mjs <文件…>` 自动映射；脚本管不到的检查项见 `docs/development/docs-style.md` 的「检查方式」。
- 目录分工：`start/` 定位与上手，`guide/` 用户指南（含 `settings/`），`development/` 工程说明、文档规范、测试分层与 `gpui/`、`performance/` 子页，`architecture/` 架构、仓库骨架与 `core/` 子页，`design/` 设计原则，`specs/` 产品规格与功能基线，`adr/` 架构与立项决策，`agents/` agent 协作约定。
