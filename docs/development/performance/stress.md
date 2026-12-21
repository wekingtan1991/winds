# 规模与压力

本页说明 Winds 对测试夹具规模、结构断言与压力测试的约束。

## 夹具规模

夹具规模上限、豁免与调整规则以 [ADR-0006](../../adr/0006-performance-methodology.md#夹具规模与豁免) 为准。

## 压力场景

压力与大规模夹具不作为验收线；具体工具与场景待性能接入选定，不在文档中预写。

## 当前状态

`tools/perf/new-fixture.ps1` 与 `tools/perf/perf-check.ps1` 为占位脚本；没有可运行的夹具生成或压力工具。
