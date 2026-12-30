# Winds Probe

窗口探针：通过 JSON steps 驱动隔离实例，当前支持 `frame-timing`（合成列表帧计时探针）、`experience`（真实列表帧计时与冷启动 / 切换 / 补页墙钟探针）、`product-window`（真实产品窗口生命周期）、`behavior`（输入模拟、截图与像素对照）与 `arch-scale`（架构层两档规模测量）步骤。窗口默认不抢焦点，trace、截图、状态快照与 summary 写入输出目录；隔离实例正常退出时由应用本体清理测试标识目录，驱动在 `finally` 中兜底清理。截图只含 Winds 自己的窗口画面，不截取桌面。

用法：

```text
node tools/winds-probe/ui-smoke.mjs --steps <步骤文件> [--criterion <判据>] [--exe <路径>] [--profile dev|quick|release] [--update-baseline] [--dry-run] [--json]
```

`--criterion` 必须显式传入才能给出总判定，接受 `frameWork`、`drawDuration`、`dirtyToPresent` 与 `pageFill`（`pageFill` 只判 `experience` 步骤，对 `frame-timing` 步骤以退出码 3 拒绝）；`presentInterval` 仅作观测，传入会报错并以退出码 3 结束。不传 `--criterion` 时只打印各口径的 p95 与判定，不给总判定（退出码 2）。`--profile` 选择 cargo 构建 profile（默认 `dev`），`--exe` 直接指定探针程序，`--update-baseline` 把行为步骤截图记为当前缩放档位的基线文件，`--dry-run` 只打印步骤，`--json` 输出机器可读摘要。

步骤文件（JSON）：

```json
{
  "version": 1,
  "steps": [
    {
      "type": "frame-timing",
      "id": "frame-timing",
      "fixture": "typical-500",
      "runs": 3,
      "warmupMs": 1000,
      "calibrationMs": 2500,
      "scenarioMs": 10000,
      "width": 1200,
      "height": 800
    },
    {
      "type": "experience",
      "id": "experience",
      "fixture": "typical-500",
      "runs": 3,
      "calibrationMs": 2500,
      "scenarioMs": 10000
    },
    {
      "type": "product-window",
      "id": "product-window",
      "holdMs": 2000
    },
    {
      "type": "behavior",
      "id": "skeleton-behavior",
      "actions": [
        { "action": "move", "x": 160, "y": 24 },
        { "action": "click", "x": 160, "y": 24 },
        { "action": "key", "key": "ctrl+a" },
        { "action": "type", "text": "probe" },
        { "action": "wait", "ms": 100 }
      ],
      "runs": 2,
      "baseline": "tools/winds-probe/baselines/skeleton-window.png",
      "expect": {
        "window": { "active": false, "visible": true },
        "page": { "status": "项目总数：0" }
      }
    },
    {
      "type": "arch-scale",
      "id": "arch-scale"
    }
  ]
}
```

- `type`：支持 `frame-timing`、`experience`、`product-window`、`behavior` 与 `arch-scale`。
- `id`：小写字母、数字与连字符。`fixture` 为 `%LOCALAPPDATA%\Winds\perf-fixtures` 下的 profile 名，先用 `tools/perf/new-fixture.ps1` 生成；在 `frame-timing` 与 `experience` 中默认 `typical-500`，在 `behavior` 中可选且默认不填（不填时留在隔离实例初始目录；填写后驱动在 `actions` 之前先经 Ctrl+L 输入该夹具的 `data` 路径并 `wait-loaded` 进入目录，夹具目录缺失时判 `INCOMPLETE` 退出码 2）。
- `runs`（仅 `frame-timing` 与 `experience`）：连续运行次数，默认 3，最多 10。
- `warmupMs`、`calibrationMs`、`scenarioMs`、`width`、`height`：合成探针时间线与窗口尺寸，默认 1000 / 2500 / 10000 / 1200 / 800。
- `calibrationMs`、`scenarioMs`（仅 `experience`）：真实列表探针的静止标定与滚动时长，默认 2500 / 10000，下限 500 / 1000；探针固定滚动振幅 7000 px 并在场景后驱动 3 次地址栏目录切换，无对应步骤字段。
- `active`：布尔值，默认 `false`。为 `true` 时透传 `--probe-active`，使窗口成为活动窗口（`focus:true`）；按 ADR-0006，活动窗口会话属 `MEASURE-FAIL`，只用于停顿来源复测与观测，不作门禁判定，且复测前须确认桌面空闲。
- `holdMs`（仅 `product-window`）：产品窗口打开后保持到正常退出的毫秒数，默认 2000，范围 1–60000。
- `actions`（仅 `behavior`）：可选的模拟输入动作数组，字段与 `--test-actions` 动作文件一致（见[测试控制](../../docs/development/gpui/test-controls.md)），1–1000 条；省略时只截图与读状态。
- `expect`（仅 `behavior`）：可选的状态断言对象，按对象子集匹配 `--test-state` 快照（`window.scaleFactor`、`window.active`、`window.visible`、`window.viewportWidth`、`window.viewportHeight`、`page.breadcrumbs`、`page.address`、`page.addressError`、`page.editing`、`page.columns`、`page.status`、`page.sort.field`、`page.sort.direction`、`page.sort.aria`、`page.sort.columnStates`、`page.listWindow.start`、`page.listWindow.names`、`page.listWindow.files`、`page.selection.rows`、`page.selection.focusedRow`、`page.selection.selectAll`），数组与标量须完全相等。`page.address` 在真实实例中包含绝对路径，步骤断言不要写入含本机用户名的路径文本。
- `runs`（仅 `behavior`）：启动次数，默认 1，范围 1–10；大于 1 时每次截图都必须与第一次逐像素一致（在 `tolerance` 与 `maxDiffPixels` 内），用于核对同一窗口同一版本两次截图稳定。
- `baseline`（仅 `behavior`）：基线 PNG 路径（仓库相对路径，须以 `.png` 结尾）；实际读取的基线在扩展名前附加当前 `window.scaleFactor` 标记，例如 `skeleton-window@1.25x.png`，不同 DPI 档位各用各的基线。缺当前档位基线判 `INCOMPLETE`，用 `--update-baseline` 录制；失败时在输出目录写 `runN.diff.png`（红点为差异像素）。
- `tolerance`、`maxDiffPixels`（仅 `behavior`）：像素判定容差，默认 `0` / `0`；单通道差超过 `tolerance` 的像素计为差异，差异像素数不超过 `maxDiffPixels` 时通过，图像尺寸不同直接失败。`tolerance` 取 0–255 的整数。
- `outDir`：trace、截图、状态快照与 `summary.json` 的输出目录，相对路径按仓库根解析；省略时为 `.scratch/perf-runs/<UTC 时间戳>-<id>`。

`arch-scale` 步骤没有可调字段：两档夹具（小档 `typical-500`、大档临时 `arch`）、各阶段时长与采样节奏都是 ADR-0006 记录的决定，档位与警戒值以 `scripts/lib/perf-judge.mjs` 为准，改它们须先改 ADR。步骤要求两档夹具已按档位生成（大档用 `tools/perf/new-fixture.ps1 -Profile arch` 临时生成、用完清理，`perf-check.ps1 -Layer arch` 自动完成这两步），夹具条目数与档位不符时以退出码 3 结束。

`frame-timing` 的每个 run 以 `winds-test-<名称>-<随机>` 隔离标识启动 `winds --perf-probe`，默认窗口以 `focus:false` 显示而不抢焦点，不截取桌面；每次写出 `runN.json`，实例超时未退出会被强制结束。`experience` 步骤以同一隔离与窗口策略启动 `winds --perf-experience`，驱动真实 `ProductPage`：静止标定、真实分页列表正弦滚动、随后 3 次地址栏目录切换；每个 run 的 trace 同时含帧计时与墙钟样本（`firstWindow`、`switch`、`pageFill`），报告逐场打印三类墙钟的样本数与 p95。口径与预算见[帧跟踪](../../docs/development/performance/frame-trace.md)。`product-window` 步骤不启动探针，而是驱动真实产品窗口：首个实例打开窗口并正常退出，同标识二次启动应收单实例锁拦截，另一个标识的实例应能打开自己的窗口，正常退出后应用本体已删除各自标识目录；四项结果均通过时判定 `PASS`，任一失败判定 `FAIL`，不参与 `--criterion`。`behavior` 步骤以隔离标识启动产品窗口，传入 `--test-actions`（如有）、`--test-screenshot` 与 `--test-state`，实例在动作完成后经关闭路径退出；输出目录含 `actions.json`、`runN.png`、`runN.state.json`、`summary.json` 与失败的 `runN.diff.png`。截图由 `Window::render_to_image` 只读回 Winds 自身窗口画面，不截取桌面；截图前应用先等待一次已呈现帧（上限 60 ms）。`behavior` 的总判定为 `PASS`、`FAIL` 或 `INCOMPLETE`，不参与 `--criterion`。`arch-scale` 步骤在一个真实产品会话里用地址栏导航先后打开小档与大档夹具目录，每档用 `wait-loaded` 等待首页加载（标记行携带枚举毫秒），驱动在闲置段与每档稳定段各采一组进程私有内存读数取中位；`summary.json` 记录两组读数、两档增量、枚举毫秒与判定，增量差超出记录的警戒值判 `FAIL`（`RED-ARCH`），不参与 `--criterion`。步骤结束后（无论是否成功）驱动仍清理 `%APPDATA%\Winds\instances\<标识>` 与 `%LOCALAPPDATA%\Winds\instances\<标识>` 兜底，并写出 `summary.json`。

`tools/winds-probe/steps/product-skeleton.json` 是当前可运行的示例场景步骤文件：包含 `product-window`、骨架 `behavior`、`address-editing-behavior` 与 `address-bar-behavior` 四步（后两步分别核对 Ctrl+L 输入未回车、回车报错停留编辑态的地址栏输入对比度与右侧错误提示布局），基线为 `tools/winds-probe/baselines/skeleton-window@1.25x.png`、`address-editing@1.25x.png` 与 `address-bar@1.25x.png`（1.25 缩放档位）。其他缩放档位首次运行时缺基线会以退出码 2 结束，先在该档位加 `--update-baseline` 录制本档基线再运行。多 DPI 档位核对即按目标缩放档位重复这一步。

`tools/winds-probe/steps/list-selection.json` 是文件列表选区与键盘导航的 `behavior` 步骤集（7 步，不带像素基线，使用 `fixture: "typical-500"`）：覆盖单击行、Ctrl 隔选、Shift 连选、Ctrl+A 全选标记、方向键与 Shift+方向键、地址栏编辑态按键隔离以及回车进入目录，断言 `page.selection`（`rows`、`focusedRow`、`selectAll`）与 `page.editing`、`page.listWindow.start`。

`tools/winds-probe/steps/column-sort.json` 是列头排序的 `behavior` 步骤集（9 步，不带像素基线）：使用 `fixture: "typical-500"` 先进入该夹具目录，再按默认窗口（1440×900 逻辑像素、列头中心 y=66）点击名称（x=537）、修改日期（x=1145）、类型（x=1280）、大小（x=1388）列头，每步后接 `wait-loaded` 等待重排完成。步骤断言 `page.sort`（`field`、`direction`、`aria`、`columnStates`）与 `page.listWindow`（`start` 与前 8 个文件样本 `files`，部分步骤另含 `names`），覆盖大小三态与清除回落、跨列切换、修改日期与类型的升降序、名称降序及 Alt+Up 切目录保留排序。

退出码：0 PASS，1 FAIL，2 MEASURE-FAIL 或 INCOMPLETE，3 用法或步骤错误。
