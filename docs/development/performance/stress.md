# 规模与压力

本页说明 Winds 对测试夹具规模、结构断言与压力测试的约束。

## 夹具规模

夹具规模上限、豁免与调整规则以 [ADR-0006](../../adr/0006-performance-methodology.md#夹具规模与豁免) 为准。

## 压力场景

压力与大规模夹具不作为验收线；`new-fixture.ps1` 的 `-Count` 上限为 500，不在当前工具内生成更大规模的夹具。

## 当前状态

`tools/perf/new-fixture.ps1` 只定义 `typical-500` 一个 profile，按固定种子确定性生成稀疏文件并校验磁盘占用；`tools/perf/perf-check.ps1` 运行本地帧计时性能检查。暂无独立的压力测试工具或场景。
