# 性能测量

本页说明 Winds 的性能判据、测量条件、红灯纪律与工具用法。

## 判据

- 性能按场景与 p95 判定，不用全局均值；连续 3 次达标才算通过。
- 默认测试夹具为 500 项、动画全开；帧计时判据取帧工作耗时（`frameWork`）p95 ≤ 本机标定刷新周期 + 1 ms，须连续 3 次达标（见 [ADR-0001](../adr/0001-tech-stack.md) 的 spike 验收与 [ADR-0006](../adr/0006-performance-methodology.md) 的测量方法）。体验层判据在真实列表探针上采集，合成列表探针保留给回归层基线与 nightly 采数。
- 补页尾判据（`pageFill`）取分页请求发出到补页行渲染帧提交的墙钟 p95 ≤ 200 ms，连续 3 场达标；口径与取值记录见[帧跟踪](performance/frame-trace.md)与 ADR-0006。
- 冷启动与热切换分别记录 p95 与样本数；预算尚未拍板，先记录数字。
- 呈现间隔只作观测，不作判据。
- 回归层按滚动基线判定：同机同夹具同口径的会话（至少 5 次取中位，极差超噪声带补采）与本地基线中位比较，给出回退 / 未回退 / 基线失效三态结论；未回退的会话自动把基线滚动到当前会话，基线失效须重设并留痕，重设期间不判绿也不判红。
- 架构层按两档规模增量判定：同一产品会话先后打开小档与大档目录，两档内存增量之差超出记录的警戒值即规模无关性被破坏（架构红）。大档夹具临时生成、用完清理；探针不持有全量条目，只持紧凑元数据并为可见窗口构造行数据。
- 回归容差、架构层档位与内存增量警戒值的取值是 ADR-0006 记录的决定，常量单点定义在 `scripts/lib/perf-judge.mjs`；调整须先修订 ADR 并经用户拍板。
- 架构红线（分页枚举、视图层只持可见窗口）不因测试夹具规模收窄而取消。
- 不得修改阈值凑绿：性能预算、回归容差、帧率预算或夹具规模的调整须新 ADR 并经用户拍板（见 ADR-0006 的红灯纪律）。

## 测量条件

- 记录机器、构建 profile、刷新率、电源与后台负载等条件；跨 runner、跨夹具或跨口径的数据不可直接比较。
- 探针窗口以 `focus:false` 显示，不抢焦点；窗口不可见或获得焦点时该次测量无效。
- 同机同夹具比较时使用相同构建 profile 与口径；环境、驱动、夹具或口径变化后基线失效，需要重设。
- 回归层基线按「夹具 - 构建 profile - 判据」分文件存放在 `%LOCALAPPDATA%\Winds\perf-baselines`，记录机器、系统与判定引擎标识，只在本地留存、不进仓库；记录内的历史段保留生成、更新与重设留痕。
- 夹具只放 `%LOCALAPPDATA%\Winds\perf-fixtures`，不在盘符根手建；清理避开正在运行的构建与测量。
- 测量结果注明条件与来源；没有记录条件的数据不作为改阈值的依据。
- 仅修改静态布局、字体、数值格式或文案时默认只核对相关画面，出现性能回归迹象再测量。

## 按改动选择测量

- 修改帧调度、绘制路径、缓存或采样频率等持续开销逻辑时，需要实测并对照改动前后结果。
- 修改 `winds-core` 的快照存储、条目标识或路径登记等每条目内存结构时，跑一次架构层检查对照两档增量。
- 性能阈值或夹具变化时，先更新对应 ADR/决策记录，再修改工具；禁止通过修改脚本常数让门禁变绿。
- 本地快速验证与 nightly/release 的分层见[测试分层](testing.md)。

## 红灯分类与纪律

| 类别 | 含义 | 处置 |
| --- | --- | --- |
| 架构红 | 规模无关性被破坏（全量返回、全量进视图层等） | 视为阻塞问题，定位并修复；禁止调预算凑绿 |
| 回归红 | 同机同夹具相对基线回退 | 排除基线失效后定位、修复并开票；不靠重跑冲绿 |
| 体验红 | 帧率、补页尾、启动或切换等体验指标超线 | 必须修复；阻塞发版 |
| `MEASURE-FAIL` | 测量本身无效（环境、锁屏、基线不可比等） | 允许重测；排除环境后重跑，持续失败先修测量工具 |

- 红必开票：架构红与回归红每次触发都开跟踪票并确定优先级，走“发现→建票→独立会话修→关票”闭环，不就地放宽。
- 基线失效不等于绿：基线失效期间按 `MEASURE-FAIL` 处理，不把重设基线当作通过。

## 工具现状

帧计时探针与两层判定由以下脚本组成：

- `tools/perf/new-fixture.ps1`：确定性生成 typical-500 稀疏文件夹具到 `%LOCALAPPDATA%\Winds\perf-fixtures\typical-500`，只写元数据并校验磁盘占用未增加；`-Profile arch` 生成临时超规模基准夹具（豁免规模上限，测完用 `-Remove` 清理）；`-Profile boundary-*` 生成四档边界家族夹具（保留设备名、深嵌套长路径、Unicode 边界名与真实文本内容，固定计划、供走查与探针消费，不用于判据测量）。
- `tools/perf/perf-check.ps1`：串起夹具、构建与探针运行；`-Layer experience|regression|arch` 选层。experience 层跑真实列表探针，`-Criterion` 取 `frameWork`、`drawDuration`、`dirtyToPresent`、`pageFill` 之一；regression 层跑合成探针并至少 5 次，`-Criterion` 只取前三个判据，给出三态回归结论；`presentInterval` 仅作观测且会被拒绝（退出码 2）；arch 层不接受 `-Criterion`，自动生成与清理临时大档夹具。
- `tools/winds-probe/ui-smoke.mjs`：按步骤文件驱动隔离测试实例；当前支持 `frame-timing`、`experience`、`product-window`、`behavior` 与 `arch-scale` 步骤，结束时清理该测试标识在 `%APPDATA%\Winds\instances\` 与 `%LOCALAPPDATA%\Winds\instances\` 下的目录。
- `tools/perf/frame-timing.mjs`：对已有 trace 打印四种口径的 p95 与判定结果；总判定需要 `--criterion`。
- `tools/perf/regression.mjs`：回归层滚动基线的 generate / check / reset / judge 子命令；check 对未回退会话自动滚动基线，reset 在留痕后重设。

## 问题上报

性能问题按测量证据上报，不凭体感描述：

- 报告附 `perf-check.ps1` 与探针产出的 trace 与 summary 文件（`.scratch/perf-runs/`），并写明所用夹具档位与 `-Criterion` 判据口径；trace 字段只含帧计时与场景标识，不含用户路径，可直接外带。
- 涉及运行行为的报告附 `%LOCALAPPDATA%\Winds\logs\` 对应日期的 `winds.log.*` 日志，路径脱敏由日志格式化层统一处理（见[安全](security.md)的「日志与隐私」）。
- 判红结论按「判定与红绿」一节处置，不在报告里重跑冲绿。

步骤文件格式、trace 字段与命令选项见[帧跟踪](performance/frame-trace.md)；行为步骤、窗口截图与像素对照见[窗口探针](gpui/probe.md)。

## 参考页面

- [帧跟踪](performance/frame-trace.md)：探针步骤、trace 字段与帧计时、墙钟口径
- [验证场景](performance/scenarios.md)：功能基线中的 22 个场景
- [规模与压力](performance/stress.md)：夹具规模与结构断言豁免
- [测量环境与对照](performance/vm.md)：环境失效与跨环境比较规则
