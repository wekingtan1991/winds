# 规模与压力

本页说明 Winds 对测试夹具规模、结构断言与压力测试的约束。

## 夹具规模

夹具规模上限、豁免与调整规则以 [ADR-0006](../../adr/0006-performance-methodology.md#夹具规模与豁免) 为准。

## 压力场景

压力与大规模夹具不作为验收线；常规夹具 `-Count` 上限为 500，不在当前工具内生成更大规模的常驻夹具。

架构层的大档夹具是唯一例外：`new-fixture.ps1 -Profile arch` 临时生成超规模稀疏夹具供 `perf-check.ps1 -Layer arch` 测量两档内存增量，属于 ADR-0006 的真机基准豁免——只在这一层生成与使用，测完立即 `-Remove` 清理，不常驻、不进 CI。档位条数以 `scripts/lib/perf-judge.mjs` 的记录为准。

## 当前状态

`tools/perf/new-fixture.ps1` 定义 `typical-500`（默认夹具）与 `arch`（临时超规模基准档）两个 profile，按固定种子确定性生成稀疏文件并校验磁盘占用；`tools/perf/perf-check.ps1` 的 `-Layer` 串起夹具、构建、探针与各层判定。暂无独立的压力测试工具或场景。
