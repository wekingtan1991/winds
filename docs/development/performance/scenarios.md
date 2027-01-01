# 验证场景

本页说明功能基线 22 个场景的登记表、命名约定与漂移核对，供实现票与阶段收口走查使用。

## 场景基线

[功能基线](../../specs/feature-baseline.md)「22 个场景基线」列出 22 个场景，是该清单的真相源；本页登记表与其逐行对齐。

## 场景登记表

每行登记一个场景的纯 Rust 测试名、探针步骤文件、承接票与实现状态。测试名统一采用 `scenario_case_<场景标识>_<可观察行为>` 命名，由承接票按登记名实现，并将状态改为“已实现”。对应场景的探针步骤文件未落地前列记为“无”。

| 场景 | 纯 Rust 测试名 | 探针步骤文件 | 承接票 | 状态 |
| --- | --- | --- | --- | --- |
| tabs | `scenario_case_tabs_new_switch_close_preserves_history` | 无 | `WND-61` | 未实现 |
| split | `scenario_case_split_focus_switch_isolates_selection` | 无 | `WND-62` | 未实现 |
| keyboard | `scenario_case_keyboard_shift_range_extends_from_anchor` | 无 | `WND-41` | 已实现 |
| dragIn | `scenario_case_drag_in_drop_target_validates_payload` | 无 | `WND-69` | 未实现 |
| dragOut | `scenario_case_drag_out_publishes_hdrop_payload` | 无 | `WND-69` | 未实现 |
| marquee | `scenario_case_marquee_selects_rows_intersecting_rect` | 无 | `WND-41, WND-70` | 已实现 |
| rename | `scenario_case_rename_commits_and_undo_restores` | `tools/winds-probe/steps/entry-edit.json` | `WND-57` | 已实现 |
| createFolder | `scenario_case_create_folder_registers_undo_transaction` | `tools/winds-probe/steps/entry-edit.json` | `WND-57` | 已实现 |
| contextMenu | `scenario_case_context_menu_navigates_by_keyboard` | `tools/winds-probe/steps/context-menu.json` | `WND-44` | 已实现 |
| filter | `scenario_case_filter_uses_snapshot_before_pagination` | 无 | `WND-66` | 未实现 |
| scroll | `scenario_case_scroll_requests_next_page_on_unloaded_range` | 无 | `WND-43` | 已实现 |
| quickLook | `scenario_case_quick_look_previews_text_and_markdown` | 无 | `WND-67` | 未实现 |
| properties→openEntry | `scenario_case_properties_open_entry_resolves_alt_enter` | 无 | `WND-71` | 未实现 |
| settings | `scenario_case_settings_change_persists_and_applies` | 无 | `WND-72` | 未实现 |
| watch | `scenario_case_watch_merges_events_and_unregisters_on_leave` | 无 | `WND-38` | 已实现 |
| refresh | `scenario_case_refresh_updates_snapshot_preserving_entry_ids` | 无 | `WND-31, WND-38` | 已实现 |
| notifications | `scenario_case_notifications_report_progress_and_cancel` | 无 | `WND-59` | 已实现 |
| update | `scenario_case_update_rejects_tampered_package` | 无 | `WND-78` | 尚未实现 |
| columns | `scenario_case_columns_navigate_between_panes` | 无 | `WND-63` | 未实现 |
| grid | `scenario_case_grid_keeps_visible_window_bounded` | 无 | `WND-65` | 未实现 |
| conflict | `scenario_case_conflict_rename_produces_predictable_name` | `tools/winds-probe/steps/conflict-dialog.json` | `WND-59` | 已实现 |
| overlayA11y | `scenario_case_overlay_a11y_is_keyboard_reachable` | 无 | `WND-76` | 未实现 |

登记表只持指针与命名约定，进度与验收结论归 Linear。音视频预览分支已按功能基线裁剪，不进入登记表。

## 处置

场景测试按以下约定落地：

- 测试用 `#[test]` 或 `#[gpui_kit::test]` 标注，名称以 `scenario_case_` 开头，放在 `winds-core`、`winds-view-logic` 或宿主 crate；归属按各 crate 职责边界决定。
- 探针步骤文件在对应场景的界面与步骤文件落地时登记为仓库内相对 `.json` 路径；当前不虚构未落地场景的步骤文件与字段名，骨架窗口的示例步骤文件为 `tools/winds-probe/steps/product-skeleton.json`（不对应表中 22 个场景）。
- 更新（`update`）场景尚未实现，测试名作为验收分母预登记。
- 步骤格式与检查字段见[帧跟踪](frame-trace.md)与[窗口探针](../gpui/probe.md)；当前已落地的步骤类型为 `frame-timing`、`product-window` 与 `behavior`。

## 漂移核对

`node scripts/docs-lint.mjs` 与 `node scripts/scenario-registry.mjs` 核对登记表结构完整性与两类漂移，CI 的 `docs-lint` job 自动执行：

- 结构完整性：22 行与基线逐行一致，测试名唯一且符合命名约定，承接票、状态与步骤文件路径合法。
- 登记了但测试不存在：状态为“已实现”的行缺少对应测试，或测试已存在而状态仍为“未实现”。
- 存在了但未登记：`crates/` 与 `src-gpui/` 中出现以 `scenario_case_` 开头、未列入登记表的 Rust 测试。

## 当前状态

22 个场景的测试名已全部登记为验收分母，其中 `keyboard`、`marquee`、`refresh`、`scroll`、`rename`、`createFolder`、`watch`、`notifications`、`conflict` 与 `contextMenu` 的纯 Rust 测试已实现，其余状态仍为未实现，`update` 标注尚未实现；当前探针支持 `frame-timing`、`product-window` 与 `behavior` 步骤，各场景的探针步骤文件随对应界面落地后登记，`contextMenu` 的步骤文件已登记为 `tools/winds-probe/steps/context-menu.json`，`rename` 与 `createFolder` 的步骤文件已登记为 `tools/winds-probe/steps/entry-edit.json`，`conflict` 的步骤文件已登记为覆盖冲突对话框的 `tools/winds-probe/steps/conflict-dialog.json`。
