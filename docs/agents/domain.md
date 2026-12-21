# 领域文档

工程 skill 在探索代码库时如何消费本仓库的领域文档。本文约定读取顺序与用词规则，供 `/grill-with-docs`、`/domain-modeling` 等 skill 遵循。

## 探索前先读这些

探索代码库前按以下顺序读取领域文档：

- 仓库根的 `GLOSSARY.md`：术语的唯一真相源。
- `docs/adr/`：读涉及即将改动区域的 ADR。
- 根目录的 `GLOSSARY-MAP.md`：存在时按其中指针读对应上下文的 `GLOSSARY.md`；本项目为单上下文，不使用该布局。

上述文件不存在时静默跳过，不提示缺失，也不建议预先创建。`/domain-modeling` 在术语或决策真正落定时才惰性创建它们。

## 文件结构

本项目为单上下文布局：

```text
/
├── GLOSSARY.md
├── docs/adr/
│   └── 0001-tech-stack.md
└── crates/
```

多上下文仓库以根目录的 `GLOSSARY-MAP.md` 为标志，指向各上下文的 `GLOSSARY.md` 与 `docs/adr/`。当前项目不采用该布局。

## 使用词汇表的术语

输出中的领域概念（issue 标题、重构建议、假设、测试名）使用 `GLOSSARY.md` 定义的术语，不改用词汇表明确规避的同义词。

需要的概念不在词汇表中时，先判断是否引入项目不使用的语言；若确属空缺，记下并交给 `/domain-modeling` 处理。

## 标注 ADR 冲突

输出与现有 ADR 矛盾时显式指出，不静默覆盖，并说明重开的理由。
