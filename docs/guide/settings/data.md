# 数据与设置存储

本页说明 Winds 的数据目录布局、设置与本地数据范围。

## 目录布局

- `%APPDATA%\Winds\settings.json`：设置文件；`SettingsStore` 是设置读写端口。
- `%LOCALAPPDATA%\Winds\logs\`：日志目录。
- `%LOCALAPPDATA%\Winds\staging\`：撤销覆盖暂存区，仅会话内有效，启动时清空（见 [ADR-0004](../../adr/0004-undo-semantics.md)）。
- `%LOCALAPPDATA%\Winds\perf-fixtures\`：性能夹具根，测试与探针共用。
- `%APPDATA%\Winds\instances\<测试标识>\` 与 `%LOCALAPPDATA%\Winds\instances\<测试标识>\`：带 `WINDS_TEST_ID` 的隔离实例数据根，内部沿用 `settings.json`、`logs\`、`staging\` 的相对布局；隔离实例正常退出时由应用本体整体删除这两个实例目录，启动取得锁后也会先清空同标识残留内容。

## 已知

- 撤销状态是会话内、每窗口独立的状态，默认深度 20 步，不作为长期数据存储。
- 不建立索引数据库。

## 待定

- 设置文件与界面偏好的 JSON 结构、默认值写回策略、迁移规则均未确定。
- 日志门面、级别与轮转规则待日志实现确定。

## 当前状态

数据目录布局与宿主启动时创建目录已实现；设置持久化与日志实现尚未落地。