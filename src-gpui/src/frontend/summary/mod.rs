//! Operation summary (WND-133): the status-bar slot, the non-modal detail
//! panel, the partial-success reminder card and their pure model.
//!
//! Batch outcomes whose results are not entirely clean surface through one
//! persistent slot in the status bar instead of the corner card group (the
//! card group keeps clean runs only). The slot expands into a non-modal
//! detail panel that groups failed, skipped, conflict-renamed and
//! not-restored rows, offers the retry-failed action on the failed group and
//! locates a clicked row in the background list without moving keyboard
//! focus. Zero-success batches additionally open a concise modal notice;
//! closing it keeps the slot. Design rules come from
//! `docs/design/error-summary.md`: one active slot per window, replaced at
//! the start of the next operation; severity derives from the result with
//! errors beating warnings; no paths or raw errors ever reach the interface.
//!
//! The model builders stay pure: the page maps its operation records into
//! display rows (resolving names through the loaded page window) and the
//! renderers only localize and lay them out.

#[cfg(test)]
mod tests;

use std::time::{Duration, Instant};

use gpui::{
    App, ClickEvent, FocusHandle, IntoElement, MouseButton, ParentElement as _, SharedString,
    Styled as _, div, prelude::*, px,
};
use gpui_kit::TestSupportExt as _;
use gpui_kit::base::FocusTrapElement as _;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use winds_app::usecases::entry_ops::PasteRecord;
use winds_core::contract::EntryId;
use winds_core::diagnostics::MessageKey;
use winds_core::operations::PasteIntent;

use super::i18n::Catalogs;
use super::regions::with_ui_font;
use super::theme::{Fonts, Palette};

/// Corner card width the reminder card reuses so the two overlay elements
/// align visually.
use super::cards::CARD_W;

/// Lifetime of the partial-success reminder card (design: about five
/// seconds), identical to the plain corner card.
pub const REMINDER_TTL: Duration = Duration::from_secs(5);

/// Fade window of the reminder card's exit and the panel's entrance.
pub const SUMMARY_FADE: Duration = Duration::from_millis(120);

/// Width of the detail panel in logical pixels (design baseline).
pub const PANEL_WIDTH: f32 = 360.0;

/// Vertical gap between the status bar and the panel or the reminder card.
pub const BOTTOM_MARGIN: f32 = 12.0;

/// How a summary weighs, decided by the result: failures and not-restored
/// entries render as errors, skips, conflicts and degradation as warnings.
/// Severity never relies on text color alone (design).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SummarySeverity {
    /// Failures or not-restored entries exist.
    Error,
    /// Skips, conflict renames or undo degradation exist without failures.
    Warning,
}

impl SummarySeverity {
    /// Stable probe key of the severity, locale-independent.
    pub fn probe_key(self) -> &'static str {
        match self {
            Self::Error => "error",
            Self::Warning => "warning",
        }
    }
}

/// One detail row: logical identity for locating, display name when the
/// loaded page window knows it, and the redacted reason when one exists.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SummaryRow {
    /// Logical identifier used to locate the row in the background list.
    pub entry_id: Option<EntryId>,
    /// Display name from the loaded page window; `None` renders the
    /// unknown-entry fallback.
    pub name: Option<String>,
    /// Redacted reason; absent for conflict-renamed rows, whose name carries
    /// the outcome.
    pub reason: Option<MessageKey>,
}

/// What a retry of the failed group would re-run (design: retry re-issues
/// the original operation intent over the failed entries only).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RetryIntent {
    /// Re-delete the failed entry names; the irreversibility grade travels
    /// with it so a permanent retry re-opens the strong confirm.
    Delete {
        /// Names of the failed entries.
        names: Vec<String>,
        /// Whether the original run was allowed to delete permanently.
        allow_permanent: bool,
    },
    /// Re-paste the failed source names with the original intent into the
    /// original destination directory.
    Paste {
        /// Names of the failed sources.
        names: Vec<String>,
        /// The original paste intent (move or copy).
        intent: PasteIntent,
    },
}

/// One segment of the status-bar slot text: a locale key plus named
/// placeholder values. The slot renders at most two segments joined with a
/// middle dot (design).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SlotSegment {
    /// Locale key of the segment text.
    pub key: &'static str,
    /// Placeholder values for the segment text.
    pub args: Vec<(&'static str, String)>,
}

impl SlotSegment {
    fn plain(key: &'static str) -> Self {
        Self {
            key,
            args: Vec::new(),
        }
    }

    fn counted(key: &'static str, count: usize) -> Self {
        Self {
            key,
            args: vec![("count", count.to_string())],
        }
    }
}

/// The user-visible model of one finished operation run (WND-133).
///
/// A run with nothing to report never reaches the slot: fully successful and
/// no-op results keep `None` on the page instead of an empty summary.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OperationSummary {
    /// Severity of the slot mark and panel.
    pub severity: SummarySeverity,
    /// Whether any result was refused by the single-step undo budget, which
    /// the slot and the panel top line must name as not undoable.
    pub undo_degraded: bool,
    /// Whether the run was cancelled with entries left unprocessed.
    pub cancelled: bool,
    /// Entries the run completed (transferred, deleted or restored).
    pub completed_count: usize,
    /// Entries an undo run restored, including conflict-renamed restores.
    pub restored_count: usize,
    /// Failed rows: the only group the retry action may re-run.
    pub failed: Vec<SummaryRow>,
    /// Skipped rows: no retry, locate only.
    pub skipped: Vec<SummaryRow>,
    /// Display names an undo restored under the conflict-recovery name.
    pub conflicts: Vec<String>,
    /// Entries an undo rollback could not restore: no retry (no redo).
    pub undo_skipped: Vec<SummaryRow>,
    /// What re-running the failed group would do; absent when no retry is
    /// possible (undo runs, whole-run errors, unresolvable source names).
    pub retry: Option<RetryIntent>,
    /// Whether the finished run must additionally open the concise notice
    /// modal: a zero-success batch or a whole-run error that was not a
    /// cancel. Closing the notice keeps the slot (design).
    pub opens_notice: bool,
    /// The redacted reason of a run that failed wholesale, before any
    /// per-entry row exists; the slot states it directly.
    pub whole_reason: Option<MessageKey>,
}

/// Display-name resolver the page supplies from its loaded page window.
pub type NameResolver<'a> = &'a dyn Fn(&EntryId) -> Option<String>;

impl OperationSummary {
    fn has_groups(&self) -> bool {
        !self.failed.is_empty()
            || !self.skipped.is_empty()
            || !self.conflicts.is_empty()
            || !self.undo_skipped.is_empty()
    }

    /// Entries the run did not finish: failures, skips and — for pastes —
    /// cancelled unprocessed sources.
    pub fn partial_count(&self) -> usize {
        self.failed.len() + self.skipped.len() + if self.cancelled { 1 } else { 0 }
    }

    /// Status-bar slot text: at most two segments, the completion or undo
    /// result first and the not-undoable or conflict note second. A
    /// degradation without any other note stands alone.
    pub fn slot_segments(&self) -> Vec<SlotSegment> {
        if self.undo_degraded && !self.has_groups() && !self.cancelled {
            return vec![SlotSegment::plain("error.undo.degraded")];
        }
        if self.restored_count > 0 || !self.undo_skipped.is_empty() || !self.conflicts.is_empty() {
            let mut segments = Vec::new();
            if !self.undo_skipped.is_empty() {
                segments.push(SlotSegment::counted(
                    "summary.entry_undo_skipped",
                    self.undo_skipped.len(),
                ));
            }
            if !self.conflicts.is_empty() {
                segments.push(SlotSegment::counted(
                    "summary.entry_conflict",
                    self.conflicts.len(),
                ));
            }
            return segments;
        }
        if self.cancelled {
            return vec![
                SlotSegment::plain("error.operations.cancelled"),
                SlotSegment::counted("summary.completed_count", self.completed_count),
            ];
        }
        if self.completed_count == 0
            && let Some(reason) = self
                .failed
                .first()
                .and_then(|row| row.reason)
                .or(self.whole_reason)
        {
            return vec![SlotSegment::plain(reason.as_str())];
        }
        let mut segments = vec![SlotSegment::counted(
            "summary.entry_partial",
            self.partial_count(),
        )];
        if self.undo_degraded {
            segments.push(SlotSegment::plain("error.undo.degraded"));
        }
        segments
    }

    /// Summarizes a batch delete run from its per-target results: `failures`
    /// pairs each failed entry name with its redacted reason, `degraded`
    /// marks a run whose merged transaction the budget refused. A clean run
    /// returns `None` — the corner card group owns it.
    pub fn from_delete_run(
        deleted_count: usize,
        degraded: bool,
        failures: Vec<(String, MessageKey)>,
        allow_permanent: bool,
    ) -> Option<Self> {
        if failures.is_empty() && !degraded {
            return None;
        }
        let severity = if failures.is_empty() {
            SummarySeverity::Warning
        } else {
            SummarySeverity::Error
        };
        let failed = failures
            .iter()
            .map(|(name, reason)| SummaryRow {
                entry_id: None,
                name: Some(name.clone()),
                reason: Some(*reason),
            })
            .collect();
        let has_failures = !failures.is_empty();
        let failed_names: Vec<String> = failures.into_iter().map(|(name, _)| name).collect();
        Some(Self {
            severity,
            undo_degraded: degraded,
            cancelled: false,
            completed_count: deleted_count,
            restored_count: 0,
            failed,
            skipped: Vec::new(),
            conflicts: Vec::new(),
            undo_skipped: Vec::new(),
            retry: has_failures.then_some(RetryIntent::Delete {
                names: failed_names,
                allow_permanent,
            }),
            opens_notice: deleted_count == 0 && has_failures,
            whole_reason: None,
        })
    }

    /// Summarizes a batch paste run. Failed rows resolve their display names
    /// through `name_of` (the page matches the retained clipboard), and the
    /// caller decides the retry intent from the same source names. A clean
    /// run without degradation returns `None`.
    pub fn from_paste_run(
        record: &PasteRecord,
        name_of: NameResolver<'_>,
        retry: Option<RetryIntent>,
    ) -> Option<Self> {
        let cancelled = record.cancelled_unprocessed > 0;
        let degraded = record.undo_degraded;
        if record.failures.is_empty() && record.skipped.is_empty() && !cancelled && !degraded {
            return None;
        }
        let severity = if !record.failures.is_empty() {
            SummarySeverity::Error
        } else {
            SummarySeverity::Warning
        };
        let failed = record
            .failures
            .iter()
            .map(|(entry_id, reason)| SummaryRow {
                entry_id: Some(entry_id.clone()),
                name: name_of(entry_id),
                reason: Some(*reason),
            })
            .collect();
        let skipped = record
            .skipped
            .iter()
            .map(|(entry_id, name)| SummaryRow {
                entry_id: Some(entry_id.clone()),
                name: Some(name.as_str().to_owned()),
                // A paste skip is a collision-policy skip: the destination
                // name was taken and the source stayed untouched.
                reason: Some(MessageKey::OPERATIONS_CONFLICT),
            })
            .collect();
        Some(Self {
            severity,
            undo_degraded: degraded,
            cancelled,
            completed_count: record.transferred.len(),
            restored_count: 0,
            failed,
            skipped,
            conflicts: Vec::new(),
            undo_skipped: Vec::new(),
            retry: retry.filter(|_| !record.failures.is_empty()),
            opens_notice: record.transferred.is_empty() && !record.failures.is_empty(),
            whole_reason: None,
        })
    }

    /// Summarizes an undo rollback: conflict-renamed restores and entries
    /// the rollback skipped. An undo never offers retry (no redo, ADR-0004).
    pub fn from_undo(
        rolled_back: usize,
        conflict_names: Vec<String>,
        skipped: Vec<(EntryId, MessageKey)>,
        name_of: NameResolver<'_>,
    ) -> Option<Self> {
        if skipped.is_empty() && conflict_names.is_empty() {
            return None;
        }
        let severity = if skipped.is_empty() {
            SummarySeverity::Warning
        } else {
            SummarySeverity::Error
        };
        let undo_skipped = skipped
            .into_iter()
            .map(|(entry_id, reason)| SummaryRow {
                entry_id: Some(entry_id),
                name: None,
                reason: Some(reason),
            })
            .map(|mut row| {
                // Names resolve where the page can see them; unresolved rows
                // fall back to the unknown-entry text at render time.
                if let Some(id) = &row.entry_id {
                    row.name = name_of(id);
                }
                row
            })
            .collect();
        Some(Self {
            severity,
            undo_degraded: false,
            cancelled: false,
            completed_count: 0,
            restored_count: rolled_back + conflict_names.len(),
            failed: Vec::new(),
            skipped: Vec::new(),
            conflicts: conflict_names,
            undo_skipped,
            retry: None,
            opens_notice: false,
            whole_reason: None,
        })
    }

    /// The slot of a create or rename that succeeded but whose transaction
    /// the budget refused: the degradation note stands alone.
    pub fn degraded_mutation() -> Self {
        Self {
            severity: SummarySeverity::Warning,
            undo_degraded: true,
            cancelled: false,
            completed_count: 0,
            restored_count: 0,
            failed: Vec::new(),
            skipped: Vec::new(),
            conflicts: Vec::new(),
            undo_skipped: Vec::new(),
            retry: None,
            opens_notice: false,
            whole_reason: None,
        }
    }

    /// The slot of a run that failed before any per-entry outcome exists
    /// (a paste or single delete that errored wholesale). A cancelled run
    /// reports its processed count instead of a failure and opens no notice.
    pub fn whole_run_error(reason: MessageKey, cancelled: bool) -> Self {
        Self {
            severity: if cancelled {
                SummarySeverity::Warning
            } else {
                SummarySeverity::Error
            },
            undo_degraded: false,
            cancelled,
            completed_count: 0,
            restored_count: 0,
            failed: Vec::new(),
            skipped: Vec::new(),
            conflicts: Vec::new(),
            undo_skipped: Vec::new(),
            retry: None,
            opens_notice: !cancelled,
            whole_reason: (!cancelled).then_some(reason),
        }
    }
}

/// Pauses the reminder card countdown while hovered or keyboard-focused,
/// mirroring the corner cards; the pause accumulates the paused spans so the
/// visible lifetime stays at the design's five seconds.
#[derive(Clone, Debug)]
pub struct ReminderState {
    shown_at: Instant,
    paused_total: Duration,
    pause_started: Option<Instant>,
    leaving_since: Option<Instant>,
}

impl ReminderState {
    /// Starts the countdown at `now`.
    pub fn new(now: Instant) -> Self {
        Self {
            shown_at: now,
            paused_total: Duration::ZERO,
            pause_started: None,
            leaving_since: None,
        }
    }

    /// Hovering or focusing pauses the countdown; leaving resumes it.
    pub fn set_active(&mut self, active: bool, now: Instant) {
        if active {
            if self.pause_started.is_none() && self.leaving_since.is_none() {
                self.pause_started = Some(now);
            }
        } else if let Some(started) = self.pause_started.take() {
            self.paused_total += now.saturating_duration_since(started);
        }
    }

    /// Whether the exit fade has started.
    pub fn is_leaving(&self) -> bool {
        self.leaving_since.is_some()
    }

    /// Whether the visible lifetime has elapsed.
    pub fn expired(&self, now: Instant) -> bool {
        self.leaving_since
            .is_some_and(|left| now.duration_since(left) >= SUMMARY_FADE)
    }

    /// Marks the card as leaving (the fade-out starts).
    pub fn dismiss(&mut self, now: Instant) {
        if self.leaving_since.is_none() {
            self.pause_started = None;
            self.leaving_since = Some(now);
        }
    }

    /// Visibility alpha in `0.0..=1.0`: full while counting down, fading
    /// through the exit window; reduced motion snaps to the terminal value.
    pub fn alpha(&self, now: Instant, reduce_motion: bool) -> f32 {
        if reduce_motion {
            return if self.leaving_since.is_some() {
                0.0
            } else {
                1.0
            };
        }
        if let Some(left) = self.leaving_since {
            let elapsed = now.duration_since(left).as_secs_f32() / SUMMARY_FADE.as_secs_f32();
            return (1.0 - elapsed).clamp(0.0, 1.0);
        }
        1.0
    }

    /// Whether the card still needs animation frames: while fading out, or
    /// while the countdown runs toward its deadline.
    pub fn needs_frames(&self, now: Instant, reduce_motion: bool) -> bool {
        if reduce_motion {
            return self.leaving_since.is_none();
        }
        if self.leaving_since.is_some() {
            return !self.expired(now);
        }
        !self.expired_deadline(now)
    }

    /// Whether the countdown passed its deadline (the exit fade starts).
    pub fn expired_deadline(&self, now: Instant) -> bool {
        // While paused the active time freezes at the pause's start.
        let end = self.pause_started.unwrap_or(now);
        let active = end
            .saturating_duration_since(self.shown_at)
            .saturating_sub(self.paused_total);
        active >= REMINDER_TTL
    }
}

/// Handler the summary slot toggle invokes.
pub type SlotToggleHandler = std::rc::Rc<dyn Fn(&gpui::ClickEvent, &mut gpui::Window, &mut App)>;
/// Handler for panel actions that need no payload (close, retry).
pub type SummaryHandler = std::rc::Rc<dyn Fn(&mut gpui::Window, &mut App)>;
/// Handler for a detail-row click: the group index and the row index within
/// it, following the display order the renderer lays out.
pub type SummaryRowHandler = std::rc::Rc<dyn Fn(usize, usize, &mut gpui::Window, &mut App)>;

/// Resolves the slot text from its segments with the catalogs.
pub fn slot_text(catalogs: &Catalogs, summary: &OperationSummary) -> String {
    summary
        .slot_segments()
        .iter()
        .map(|segment| {
            let args: Vec<(&str, &str)> = segment
                .args
                .iter()
                .map(|(key, value)| (*key, value.as_str()))
                .collect();
            catalogs.resolve(segment.key, &args)
        })
        .collect::<Vec<_>>()
        .join(" · ")
}

/// Renders the status-bar summary slot: a focusable button-style area with
/// the severity mark, the joined text and the expand indicator.
#[allow(clippy::too_many_arguments)]
pub fn render_summary_slot(
    palette: &Palette,
    fonts: &Fonts,
    catalogs: &Catalogs,
    summary: &OperationSummary,
    open: bool,
    focus: &FocusHandle,
    on_toggle: SlotToggleHandler,
) -> gpui::AnyElement {
    let (mark_color, mark_label) = match summary.severity {
        SummarySeverity::Error => (palette.danger, "danger"),
        SummarySeverity::Warning => (palette.warn, "warning"),
    };
    let text = slot_text(catalogs, summary);
    let toggle_label = catalogs.resolve(
        if open {
            "summary.toggle_collapse"
        } else {
            "summary.toggle_expand"
        },
        &[],
    );
    let indicator = if open { "▾" } else { "▸" };
    with_ui_font(div(), fonts)
        .id("summary-toggle")
        .test_support()
        .track_focus(focus)
        .on_click(move |event, window, cx| on_toggle(event, window, cx))
        .flex()
        .items_center()
        .gap(px(6.0))
        .px(px(8.0))
        .py(px(3.0))
        .rounded(px(palette.radius_ctl / 2.0))
        .hover(|style| style.bg(palette.surface_2))
        .cursor_pointer()
        .text_size(px(palette.fs_xs))
        .line_height(px(palette.lh_xs))
        .text_color(palette.fg_muted)
        .aria_label(format!("{toggle_label}: {text}"))
        .child(
            div()
                .id("summary-severity")
                .test_support()
                .size(px(6.0))
                .flex_none()
                .rounded_full()
                .bg(mark_color)
                .aria_label(mark_label),
        )
        .child(
            div()
                .id("summary-slot-text")
                .test_support()
                .min_w(px(0.0))
                .max_w(px(420.0))
                .overflow_hidden()
                .whitespace_nowrap()
                .text_ellipsis()
                .child(SharedString::from(text)),
        )
        .child(div().child(indicator))
        .into_any_element()
}

/// Renders the non-modal detail panel: the degradation note, the title row,
/// the count line, the grouped scrollable rows and the locate hint.
#[allow(clippy::too_many_arguments)]
pub fn render_summary_panel(
    palette: &Palette,
    fonts: &Fonts,
    catalogs: &Catalogs,
    summary: &OperationSummary,
    viewport: gpui::Size<gpui::Pixels>,
    panel_focus: &FocusHandle,
    retry_focus: &FocusHandle,
    close_focus: &FocusHandle,
    entrance: f32,
    on_close: SummaryHandler,
    on_retry: SummaryHandler,
    on_row: SummaryRowHandler,
) -> gpui::AnyElement {
    let width = PANEL_WIDTH.min(f32::from(viewport.width) - 24.0).max(200.0);
    let max_height = (f32::from(viewport.height) * 0.6).max(160.0);
    let rise = (1.0 - entrance) * 8.0;
    let title = catalogs.resolve("summary.title", &[]);
    let close_label = catalogs.resolve("dialog.close", &[]);
    let hint = catalogs.resolve("summary.locate_hint", &[]);

    let mut panel = with_ui_font(div(), fonts)
        .focus_trap("summary-panel", panel_focus)
        .test_support()
        .absolute()
        .bottom(px(palette.status_h + BOTTOM_MARGIN))
        .right(px(BOTTOM_MARGIN))
        .on_mouse_down(MouseButton::Left, |_, _, cx: &mut App| {
            cx.stop_propagation()
        })
        .w(px(width))
        .flex()
        .flex_col()
        .bg(palette.surface_3)
        .border_1()
        .border_color(palette.line_strong)
        .rounded(px(palette.radius_pane))
        .text_size(px(palette.fs_sm))
        .line_height(px(palette.lh_sm))
        .text_color(palette.fg);

    // The degradation note precedes every group and never disappears with
    // the panel's scroll (design).
    if summary.undo_degraded {
        panel = panel.child(
            div()
                .id("summary-degraded")
                .test_support()
                .px(px(12.0))
                .pt(px(10.0))
                .font_weight(gpui::FontWeight::BOLD)
                .text_color(palette.warn)
                .child(SharedString::from(
                    catalogs.resolve("error.undo.degraded", &[]),
                )),
        );
    }
    panel = panel.child(
        div()
            .flex()
            .items_center()
            .justify_between()
            .px(px(12.0))
            .pt(px(if summary.undo_degraded { 6.0 } else { 10.0 }))
            .child(
                div()
                    .id("summary-title")
                    .test_support()
                    .flex()
                    .items_center()
                    .gap(px(6.0))
                    .child(
                        div()
                            .size(px(6.0))
                            .rounded_full()
                            .bg(match summary.severity {
                                SummarySeverity::Error => palette.danger,
                                SummarySeverity::Warning => palette.warn,
                            }),
                    )
                    .child(SharedString::from(title)),
            )
            .child(
                Button::new("summary-close")
                    .label(close_label)
                    .compact()
                    .track_focus(close_focus)
                    .on_click({
                        let on_close = on_close.clone();
                        move |_, window, cx| on_close(window, cx)
                    }),
            ),
    );
    // The count line names what the run finished.
    let count_text = if summary.restored_count > 0 {
        catalogs.resolve(
            "summary.undo_restored_count",
            &[("count", &summary.restored_count.to_string())],
        )
    } else {
        catalogs.resolve(
            "summary.completed_count",
            &[("count", &summary.completed_count.to_string())],
        )
    };
    panel = panel.child(
        div()
            .id("summary-count")
            .test_support()
            .px(px(12.0))
            .pt(px(2.0))
            .text_color(palette.fg_muted)
            .child(SharedString::from(count_text)),
    );

    let mut groups = div()
        .id("summary-groups")
        .flex()
        .flex_col()
        .gap(px(10.0))
        .px(px(12.0))
        .py(px(8.0));
    if !summary.failed.is_empty() {
        groups = groups.child(render_group(
            palette,
            fonts,
            catalogs,
            "failed",
            "summary.failed_section",
            summary.failed.len(),
            &summary.failed,
            summary.retry.is_some().then(|| {
                let label = catalogs.resolve(
                    "summary.retry_failed",
                    &[("count", &summary.failed.len().to_string())],
                );
                (label, retry_focus.clone(), on_retry.clone())
            }),
            &on_row,
        ));
    }
    if !summary.skipped.is_empty() {
        groups = groups.child(render_group(
            palette,
            fonts,
            catalogs,
            "skipped",
            "summary.skipped_section",
            summary.skipped.len(),
            &summary.skipped,
            None,
            &on_row,
        ));
    }
    if !summary.conflicts.is_empty() {
        let rows: Vec<SummaryRow> = summary
            .conflicts
            .iter()
            .map(|name| SummaryRow {
                entry_id: None,
                name: Some(name.clone()),
                reason: None,
            })
            .collect();
        groups = groups.child(render_group(
            palette,
            fonts,
            catalogs,
            "conflicts",
            "summary.conflict_section",
            summary.conflicts.len(),
            &rows,
            None,
            &on_row,
        ));
    }
    if !summary.undo_skipped.is_empty() {
        groups = groups.child(render_group(
            palette,
            fonts,
            catalogs,
            "undoSkipped",
            "summary.undo_skipped_section",
            summary.undo_skipped.len(),
            &summary.undo_skipped,
            None,
            &on_row,
        ));
    }
    panel = panel.child(
        div()
            .id("summary-scroll")
            .flex()
            .flex_col()
            .max_h(px(max_height - 96.0))
            .overflow_y_scroll()
            .child(groups),
    );
    panel = panel.child(
        div()
            .id("summary-hint")
            .test_support()
            .px(px(12.0))
            .py(px(8.0))
            .text_color(palette.fg_muted)
            .child(SharedString::from(hint)),
    );
    panel
        .opacity(entrance.clamp(0.0, 1.0))
        .when(rise > 0.0, |panel| panel.top(px(rise)))
        .into_any_element()
}

/// Renders one group: the header with its count, the optional retry action,
/// and the rows in the group's order.
#[allow(clippy::too_many_arguments)]
fn render_group(
    palette: &Palette,
    fonts: &Fonts,
    catalogs: &Catalogs,
    group_key: &'static str,
    title_key: &'static str,
    count: usize,
    rows: &[SummaryRow],
    retry: Option<(String, FocusHandle, SummaryHandler)>,
    on_row: &SummaryRowHandler,
) -> gpui::AnyElement {
    let title = catalogs.resolve(title_key, &[("count", &count.to_string())]);
    let group_idx = group_index(group_key);
    let mut group = div()
        .id(("summary-group", group_idx))
        .flex()
        .flex_col()
        .gap(px(4.0));
    let mut header = div()
        .id(("summary-group-header", group_idx))
        .flex()
        .items_center()
        .justify_between()
        .child(div().child(SharedString::from(title)));
    if let Some((label, focus, on_retry)) = retry {
        header = header.child(
            Button::new("summary-retry")
                .label(label)
                .compact()
                .primary()
                .track_focus(&focus)
                .on_click(move |_, window, cx| on_retry(window, cx)),
        );
    }
    group = group.child(header);
    for (index, row) in rows.iter().enumerate() {
        let name = row
            .name
            .clone()
            .unwrap_or_else(|| catalogs.resolve("summary.unknown_entry", &[]));
        let reason = row
            .reason
            .map(|key| catalogs.resolve(key.as_str(), &[]))
            .unwrap_or_default();
        let accessible = if reason.is_empty() {
            name.clone()
        } else {
            format!("{name}: {reason}")
        };
        let on_click = {
            let on_row = on_row.clone();
            move |_: &ClickEvent, window: &mut gpui::Window, cx: &mut App| {
                on_row(group_index(group_key), index, window, cx)
            }
        };
        group = group.child(
            with_ui_font(div(), fonts)
                .id(("summary-row", index))
                .test_support()
                .flex()
                .gap(px(8.0))
                .px(px(6.0))
                .py(px(3.0))
                .rounded(px(palette.radius_ctl / 2.0))
                .hover(|style| style.bg(palette.surface_2))
                .cursor_pointer()
                .on_click(on_click)
                .aria_label(accessible)
                .child(
                    div()
                        .min_w(px(0.0))
                        .max_w(px(PANEL_WIDTH * 0.55))
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_ellipsis()
                        .child(SharedString::from(name)),
                )
                .child(
                    div()
                        .min_w(px(0.0))
                        .flex_1()
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_ellipsis()
                        .text_color(palette.fg_muted)
                        .child(SharedString::from(reason)),
                ),
        );
    }
    group.into_any_element()
}

/// The numeric group index the row handler receives, following the design's
/// display order: failed, skipped, conflicts, undo-skipped.
fn group_index(group_key: &str) -> usize {
    match group_key {
        "failed" => 0,
        "skipped" => 1,
        "conflicts" => 2,
        _ => 3,
    }
}

/// Handler the reminder card uses for hover and focus pauses.
pub type ReminderActiveHandler = std::rc::Rc<dyn Fn(bool, &mut gpui::Window, &mut App)>;

/// Renders the partial-success reminder card above the status bar: the
/// severity mark, the count summary, the view-details action, and the
/// countdown that hover or keyboard focus pauses. The physical stacking
/// above a live corner-card group is the card group renderer's job; this
/// element only draws the card.
#[allow(clippy::too_many_arguments)]
pub fn render_reminder_card(
    palette: &Palette,
    fonts: &Fonts,
    text: String,
    view_label: String,
    state: &ReminderState,
    now: Instant,
    reduce_motion: bool,
    focus: &FocusHandle,
    on_view: SlotToggleHandler,
    on_active: ReminderActiveHandler,
) -> gpui::AnyElement {
    let alpha = state.alpha(now, reduce_motion);
    with_ui_font(div(), fonts)
        .id("summary-reminder")
        .test_support()
        .flex()
        .items_center()
        .gap(px(8.0))
        .w(px(CARD_W))
        .px(px(12.0))
        .py(px(8.0))
        .bg(palette.surface_2)
        .border_1()
        .border_color(palette.line_strong)
        .rounded(px(palette.radius_pane))
        .text_size(px(palette.fs_sm))
        .line_height(px(palette.lh_sm))
        .text_color(palette.fg)
        .track_focus(focus)
        .on_mouse_down(MouseButton::Left, |_, _, cx: &mut App| {
            cx.stop_propagation()
        })
        .on_hover({
            let on_active = on_active.clone();
            move |hovered: &bool, window, cx| on_active(*hovered, window, cx)
        })
        .opacity(alpha)
        .child(
            div()
                .id("reminder-mark")
                .test_support()
                .size(px(6.0))
                .flex_none()
                .rounded_full()
                .bg(palette.warn)
                .aria_label("warning"),
        )
        .child(
            div()
                .id("reminder-text")
                .test_support()
                .min_w(px(0.0))
                .flex_1()
                .overflow_hidden()
                .whitespace_nowrap()
                .text_ellipsis()
                .child(SharedString::from(text)),
        )
        .child(
            Button::new("reminder-view")
                .label(view_label)
                .compact()
                .primary()
                .track_focus(focus)
                .on_click(move |event, window, cx| on_view(event, window, cx)),
        )
        .into_any_element()
}
