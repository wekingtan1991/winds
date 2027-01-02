//! Bottom-right operation card group (WND-143): the non-modal overlay that
//! carries a running transfer card and short-lived success cards.
//!
//! The state model in this module is pure: it takes `Instant` values from
//! its callers, so tests advance the clock instead of waiting on real
//! timers. The product page feeds it progress snapshots, hover and focus
//! events, and drives one animation frame loop only while cards are on
//! screen ([`CardGroup::needs_frames`]). Terminal outcomes — partial
//! failure, a cancelled run and undo degradation — never become cards;
//! they belong to the status-bar summary channel (WND-133). During a modal
//! dialog the cards stay inside the page tree, so the library's dialog
//! scrim draws above them and swallows their pointer input without any
//! extra stacking token. [`render_card_group`] also accepts an `extra_top`
//! element: the partial-success reminder card stacks in the same column
//! above the live cards so the two overlays never overlap physically.
//!
//! Design rules come from `docs/design/file-operations-ui.md`: 360px cards
//! with an 8px gap, 12px margins to the right edge and the status bar, a
//! 4px progress bar filled by real bytes with at most a 120ms linear
//! smoothing between samples, "preparing…" until a total is known, a
//! cancel button that degrades to a disabled "cancelling…" state, success
//! cards that fade out after 5s (plain) or 10s (with an undo action) with
//! hover or focus pausing the countdown, at most three expanded cards with
//! a fold bar cycling the visible batch, and zeroed durations under
//! reduced motion.

use std::time::{Duration, Instant};

use gpui::{
    App, FocusHandle, IntoElement as _, ParentElement as _, Styled as _, Window, div, prelude::*,
    px,
};
use gpui_kit::TestSupportExt as _;
use winds_core::operations::TransferProgress;

use super::i18n::Catalogs;
use super::theme::{Fonts, Palette, with_alpha_factor};

/// How many cards stay expanded; the rest hide behind the fold bar.
pub const CARD_MAX_VISIBLE: usize = 3;
/// Time a plain success card stays before it fades out.
pub const CARD_PLAIN_TTL: Duration = Duration::from_secs(5);
/// Time a success card with an undo action stays before it fades out.
pub const CARD_UNDOABLE_TTL: Duration = Duration::from_secs(10);
/// Upper bound for the linear smoothing between two progress samples.
pub const PROGRESS_SMOOTH_WINDOW: Duration = Duration::from_millis(120);
/// Fade-out duration of an expiring success card; matches the theme's
/// fast motion duration.
pub const CARD_FADE: Duration = Duration::from_millis(120);
/// Card width in logical pixels (design baseline).
pub const CARD_W: f32 = 360.0;
/// Margin between the card group and the window's right edge and the
/// status bar top, in logical pixels (design baseline).
pub const CARD_MARGIN: f32 = 12.0;
/// Vertical gap between stacked cards in logical pixels (design baseline).
pub const CARD_GAP: f32 = 8.0;
/// Height of the card progress bar in logical pixels (design baseline).
pub const CARD_BAR_H: f32 = 4.0;

/// Which operation a card reports. Titles per kind and phase resolve from
/// the locale catalogs with the entry count.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CardKind {
    /// A batch copy paste run.
    PasteCopy,
    /// A batch move paste run.
    PasteMove,
    /// A finished delete run (no running card exists for deletes; the
    /// port carries no cancel token or progress for them).
    Delete,
}

/// What one card currently shows.
#[derive(Debug)]
pub enum CardPhase {
    /// The transfer is running and reports progress snapshots.
    Running {
        /// Smoother between the raw progress samples.
        progress: ProgressSmoother,
        /// Whether the user pressed cancel; the label flips to the
        /// disabled cancelling state and further presses are ignored.
        cancel_requested: bool,
    },
    /// The operation finished; the card fades out when its countdown
    /// runs out unless hover or keyboard focus pauses it.
    Succeeded {
        /// Whether the finished operation left an undoable transaction;
        /// undoable cards live longer and carry the undo action.
        undoable: bool,
        /// When the fade-out starts unless the countdown is paused.
        expires_at: Instant,
        /// When the countdown paused (hover or focus); the pause length
        /// shifts `expires_at` when it ends.
        paused_since: Option<Instant>,
        /// Whether the pointer currently hovers the card.
        hovering: bool,
        /// When the fade-out began; absent until the countdown expires.
        exiting_since: Option<Instant>,
    },
}

/// One card in the group.
#[derive(Debug)]
pub struct OperationCard {
    /// Stable id used by element ids, handlers and the probe state.
    pub id: u64,
    /// Which operation the card reports.
    pub kind: CardKind,
    /// How many entries the operation covers (title count).
    pub entries_total: u64,
    /// Name of the entry currently being processed; the ports supply no
    /// per-entry names today, so this stays `None` until one exists.
    pub current_item: Option<String>,
    /// What the card currently shows.
    pub phase: CardPhase,
}

/// Linear smoother between progress samples: the displayed value moves
/// from its value at the newest sample towards that sample's target over
/// at most [`PROGRESS_SMOOTH_WINDOW`], so the bar fills by real bytes
/// without integer-percentage jumps.
#[derive(Debug)]
pub struct ProgressSmoother {
    bytes_total: u64,
    entries_total: u64,
    anchor_bytes: f64,
    target_bytes: u64,
    anchor_entries: f64,
    target_entries: u64,
    sample_at: Option<Instant>,
}

impl ProgressSmoother {
    /// Creates a smoother that shows the preparing state until the first
    /// sample arrives.
    pub fn new() -> Self {
        Self {
            bytes_total: 0,
            entries_total: 0,
            anchor_bytes: 0.0,
            target_bytes: 0,
            anchor_entries: 0.0,
            target_entries: 0,
            sample_at: None,
        }
    }

    /// Records a progress snapshot as the new smoothing target.
    pub fn sample(&mut self, progress: &TransferProgress, now: Instant) {
        if self.sample_at.is_none() {
            // The first sample anchors the ramp at zero so the bar starts
            // from the left edge instead of jumping.
            self.anchor_bytes = 0.0;
            self.anchor_entries = 0.0;
        } else {
            self.anchor_bytes = self.displayed_bytes(now, false);
            self.anchor_entries = self.displayed_entries(now, false);
        }
        self.bytes_total = progress.bytes_total;
        self.entries_total = progress.entries_total;
        self.target_bytes = progress.bytes_done;
        self.target_entries = progress.entries_done;
        self.sample_at = Some(now);
    }

    /// Displayed byte count at `now`, clamped to the target; reduced
    /// motion snaps to the target immediately.
    pub fn displayed_bytes(&self, now: Instant, reduce_motion: bool) -> f64 {
        self.lerp(
            self.anchor_bytes,
            self.target_bytes as f64,
            now,
            reduce_motion,
        )
    }

    /// Displayed entry count at `now`, clamped to the target.
    pub fn displayed_entries(&self, now: Instant, reduce_motion: bool) -> f64 {
        self.lerp(
            self.anchor_entries,
            self.target_entries as f64,
            now,
            reduce_motion,
        )
    }

    /// Fill ratio for the progress bar at `now`: by bytes when the run
    /// knows a byte total, otherwise by entries, otherwise `None` (the
    /// preparing state shows no fill at all).
    pub fn fill_ratio(&self, now: Instant, reduce_motion: bool) -> Option<f32> {
        self.sample_at?;
        if self.bytes_total > 0 {
            Some(self.clamped_ratio(
                self.displayed_bytes(now, reduce_motion),
                self.bytes_total as f64,
            ))
        } else if self.entries_total > 0 {
            Some(self.clamped_ratio(
                self.displayed_entries(now, reduce_motion),
                self.entries_total as f64,
            ))
        } else {
            None
        }
    }

    /// Whether no sample has arrived yet or the totals are unknown, so
    /// the card shows the preparing state instead of a bar.
    pub fn is_preparing(&self) -> bool {
        self.sample_at.is_none() || (self.bytes_total == 0 && self.entries_total == 0)
    }

    fn lerp(&self, anchor: f64, target: f64, now: Instant, reduce_motion: bool) -> f64 {
        if reduce_motion {
            return target;
        }
        let Some(started) = self.sample_at else {
            return anchor;
        };
        let elapsed = now.saturating_duration_since(started);
        let ratio = if elapsed >= PROGRESS_SMOOTH_WINDOW {
            1.0
        } else {
            elapsed.as_secs_f64() / PROGRESS_SMOOTH_WINDOW.as_secs_f64()
        };
        anchor + (target - anchor) * ratio
    }

    fn clamped_ratio(&self, done: f64, total: f64) -> f32 {
        if total <= 0.0 {
            return 0.0;
        }
        (done / total).clamp(0.0, 1.0) as f32
    }
}

impl Default for ProgressSmoother {
    fn default() -> Self {
        Self::new()
    }
}

/// Probe snapshot of the running card for the host's state channel;
/// locale-independent values the probe steps assert.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RunningProbe {
    /// Whether the run's totals are unknown so the card shows preparing.
    pub preparing: bool,
    /// Whether the cancel press already happened.
    pub cancel_requested: bool,
    /// Total bytes the run will copy.
    pub bytes_total: u64,
    /// Bytes the smoother currently displays, rounded down.
    pub bytes_done: u64,
    /// Total entries the run will produce.
    pub entries_total: u64,
    /// Entries the smoother currently displays, rounded down.
    pub entries_done: u64,
}

/// The bottom-right card group: running and success cards, the fold state
/// and the visible batch window.
#[derive(Debug, Default)]
pub struct CardGroup {
    cards: Vec<OperationCard>,
    next_id: u64,
    collapsed: bool,
    /// How many times the fold bar cycled the visible batch; the default
    /// window always shows the newest cards.
    cycle: usize,
}

impl CardGroup {
    /// Creates an empty, expanded group.
    pub fn new() -> Self {
        Self::default()
    }

    /// Number of cards on screen (running and fading included).
    pub fn len(&self) -> usize {
        self.cards.len()
    }

    /// Whether no card is on screen.
    pub fn is_empty(&self) -> bool {
        self.cards.is_empty()
    }

    /// Whether the status bar collapsed the group (state stays kept).
    pub fn collapsed(&self) -> bool {
        self.collapsed
    }

    /// Collapses or re-expands the visual container without dropping
    /// card state.
    pub fn set_collapsed(&mut self, collapsed: bool) {
        self.collapsed = collapsed;
    }

    /// Starts a running card for a paste run and returns its id.
    pub fn begin_paste(&mut self, kind: CardKind, entries_total: u64) -> u64 {
        let id = self.next_id;
        self.next_id += 1;
        self.cards.push(OperationCard {
            id,
            kind,
            entries_total,
            current_item: None,
            phase: CardPhase::Running {
                progress: ProgressSmoother::new(),
                cancel_requested: false,
            },
        });
        id
    }

    /// Adds a success card directly, for operations that carry no running
    /// card (deletes) and return undoable or not.
    pub fn add_success(
        &mut self,
        kind: CardKind,
        entries_total: u64,
        undoable: bool,
        now: Instant,
    ) -> u64 {
        let id = self.next_id;
        self.next_id += 1;
        self.cards.push(OperationCard {
            id,
            kind,
            entries_total,
            current_item: None,
            phase: CardPhase::Succeeded {
                undoable,
                expires_at: now + Self::ttl(undoable),
                paused_since: None,
                hovering: false,
                exiting_since: None,
            },
        });
        id
    }

    /// Feeds a progress snapshot into the running card's smoother.
    pub fn report_progress(&mut self, id: u64, progress: &TransferProgress, now: Instant) {
        for card in &mut self.cards {
            if card.id == id {
                if let CardPhase::Running {
                    progress: smoother, ..
                } = &mut card.phase
                {
                    smoother.sample(progress, now);
                }
                return;
            }
        }
    }

    /// Requests cancellation on a running card; returns `true` only on
    /// the first press so repeated clicks stay inert.
    pub fn request_cancel(&mut self, id: u64) -> bool {
        for card in &mut self.cards {
            if card.id == id {
                if let CardPhase::Running {
                    cancel_requested, ..
                } = &mut card.phase
                {
                    if *cancel_requested {
                        return false;
                    }
                    *cancel_requested = true;
                    return true;
                }
                return false;
            }
        }
        false
    }

    /// Transitions a running card into its success state; undoable cards
    /// stay longer and carry the undo action.
    pub fn finish_running(&mut self, id: u64, undoable: bool, now: Instant) {
        for card in &mut self.cards {
            if card.id == id {
                card.phase = CardPhase::Succeeded {
                    undoable,
                    expires_at: now + Self::ttl(undoable),
                    paused_since: None,
                    hovering: false,
                    exiting_since: None,
                };
                return;
            }
        }
    }

    /// Removes a card without a success state (terminal outcomes go to
    /// the status summary instead).
    pub fn drop_card(&mut self, id: u64) {
        self.cards.retain(|card| card.id != id);
    }

    /// Removes one card (undo action pressed, close button pressed).
    pub fn remove(&mut self, id: u64) {
        self.drop_card(id);
    }

    /// Drops every card; the page calls this on navigation so stale cards
    /// never outlive their directory.
    pub fn clear(&mut self) {
        self.cards.clear();
    }

    /// Records a hover transition on a card, shifting its countdown.
    pub fn set_hover(&mut self, id: u64, hovering: bool, now: Instant) {
        for card in &mut self.cards {
            if card.id != id {
                continue;
            }
            if let CardPhase::Succeeded {
                hovering: hover,
                paused_since,
                expires_at,
                ..
            } = &mut card.phase
            {
                *hover = hovering;
                if hovering {
                    if paused_since.is_none() {
                        *paused_since = Some(now);
                    }
                } else if let Some(paused_at) = paused_since.take() {
                    *expires_at += now.saturating_duration_since(paused_at);
                }
            }
        }
    }

    /// Syncs the keyboard-focus pause of one card each frame; focus
    /// inside the card pauses its countdown like hovering does.
    pub fn set_focused(&mut self, id: u64, focused: bool, now: Instant) {
        let hovering = self.cards.iter().any(|card| {
            card.id == id && matches!(card.phase, CardPhase::Succeeded { hovering: true, .. })
        });
        for card in &mut self.cards {
            if card.id != id {
                continue;
            }
            if let CardPhase::Succeeded {
                paused_since,
                expires_at,
                ..
            } = &mut card.phase
            {
                if focused {
                    if paused_since.is_none() {
                        *paused_since = Some(now);
                    }
                } else if !hovering && let Some(paused_at) = paused_since.take() {
                    *expires_at += now.saturating_duration_since(paused_at);
                }
            }
        }
    }

    /// Advances the countdowns and fade-outs; returns `true` when the
    /// group changed, so the caller knows to redraw. A paused card
    /// (hovered or focused) freezes its countdown entirely.
    pub fn tick(&mut self, now: Instant, reduce_motion: bool) -> bool {
        let mut changed = false;
        self.cards.retain_mut(|card| {
            let CardPhase::Succeeded {
                expires_at,
                exiting_since,
                paused_since,
                ..
            } = &mut card.phase
            else {
                return true;
            };
            match exiting_since {
                Some(started) => {
                    if reduce_motion || now.saturating_duration_since(*started) >= CARD_FADE {
                        changed = true;
                        return false;
                    }
                    true
                }
                None => {
                    if paused_since.is_some() {
                        return true;
                    }
                    if now >= *expires_at {
                        changed = true;
                        *exiting_since = Some(now);
                    }
                    true
                }
            }
        });
        changed
    }

    /// Number of cards hidden behind the fold bar.
    pub fn hidden_count(&self) -> usize {
        self.cards.len().saturating_sub(CARD_MAX_VISIBLE)
    }

    /// Number of running cards.
    pub fn running_count(&self) -> usize {
        self.cards
            .iter()
            .filter(|card| matches!(card.phase, CardPhase::Running { .. }))
            .count()
    }

    /// Number of success cards still on screen.
    pub fn succeeded_count(&self) -> usize {
        self.cards
            .iter()
            .filter(|card| matches!(card.phase, CardPhase::Succeeded { .. }))
            .count()
    }

    /// Number of success cards carrying the undo action.
    pub fn undoable_count(&self) -> usize {
        self.cards
            .iter()
            .filter(|card| matches!(card.phase, CardPhase::Succeeded { undoable: true, .. }))
            .count()
    }

    /// The running card, if any.
    pub fn running_card(&self) -> Option<&OperationCard> {
        self.cards
            .iter()
            .find(|card| matches!(card.phase, CardPhase::Running { .. }))
    }

    /// Probe snapshot of the running card, `None` while nothing runs.
    pub fn running_probe(&self, now: Instant) -> Option<RunningProbe> {
        let card = self.running_card()?;
        let CardPhase::Running {
            progress,
            cancel_requested,
        } = &card.phase
        else {
            return None;
        };
        Some(RunningProbe {
            preparing: progress.is_preparing(),
            cancel_requested: *cancel_requested,
            bytes_total: progress.bytes_total,
            bytes_done: progress.displayed_bytes(now, false) as u64,
            entries_total: progress.entries_total,
            entries_done: progress.displayed_entries(now, false) as u64,
        })
    }

    /// Ids of every card currently in the group.
    pub fn card_ids(&self) -> Vec<u64> {
        self.cards.iter().map(|card| card.id).collect()
    }

    /// Ids of the success cards, whose focus state the page syncs.
    pub fn succeeded_ids(&self) -> Vec<u64> {
        self.cards
            .iter()
            .filter(|card| matches!(card.phase, CardPhase::Succeeded { .. }))
            .map(|card| card.id)
            .collect()
    }

    /// Cycles the visible batch when more cards exist than stay expanded.
    pub fn cycle_batch(&mut self) {
        if self.hidden_count() > 0 {
            self.cycle += 1;
        }
    }

    /// The cards the overlay shows right now: every card while they fit,
    /// otherwise the batch window selected by the fold bar cycling. The
    /// default window shows the newest cards.
    pub fn visible_cards(&self) -> Vec<&OperationCard> {
        let len = self.cards.len();
        if len <= CARD_MAX_VISIBLE {
            return self.cards.iter().collect();
        }
        let default_start = len - CARD_MAX_VISIBLE;
        let start = (default_start + self.cycle * CARD_MAX_VISIBLE) % len;
        (0..CARD_MAX_VISIBLE)
            .map(|offset| &self.cards[(start + offset) % len])
            .collect()
    }

    /// Whether the overlay still needs animation frames: any card on
    /// screen keeps the frame loop alive until the group empties.
    pub fn needs_frames(&self) -> bool {
        !self.cards.is_empty()
    }

    fn ttl(undoable: bool) -> Duration {
        if undoable {
            CARD_UNDOABLE_TTL
        } else {
            CARD_PLAIN_TTL
        }
    }
}

/// The resolved strings the card group renders, so this module stays free
/// of locale concerns beyond the catalog lookups the page performs.
pub struct CardTexts {
    /// Label of the undo action on success cards.
    pub undo: String,
    /// Disabled label replacing the cancel button after a cancel press.
    pub cancelling: String,
    /// Placeholder shown while the run's totals are unknown.
    pub preparing: String,
    /// Accessible label of the success-card close button.
    pub close: String,
}

/// Handler invoked with a card id when the user presses its cancel button.
pub type CardHandler = std::rc::Rc<dyn Fn(u64, &mut Window, &mut App)>;

/// Handler invoked with a card id and the new hover state when the
/// pointer enters or leaves a card; hovering pauses the countdown.
pub type CardHoverHandler = std::rc::Rc<dyn Fn(u64, bool, &mut Window, &mut App)>;

/// Focus handle of each card root, keyed by card id; the page owns the
/// handles so focus inside a card can pause its countdown.
pub type CardFocusMap = std::collections::HashMap<u64, FocusHandle>;

/// Resolves a card's title for its kind, phase and entry count.
fn card_title(card: &OperationCard, catalogs: &Catalogs) -> String {
    let count = card.entries_total.to_string();
    let key = match (&card.kind, &card.phase) {
        (CardKind::PasteCopy, CardPhase::Running { .. }) => "progress.copy_running",
        (CardKind::PasteMove, CardPhase::Running { .. }) => "progress.move_running",
        (CardKind::PasteCopy, CardPhase::Succeeded { .. }) => "progress.copy_done",
        (CardKind::PasteMove, CardPhase::Succeeded { .. }) => "progress.move_done",
        (CardKind::Delete, _) => "progress.delete_done",
    };
    catalogs.resolve(key, &[("count", &count)])
}

/// Fill ratio of one card's progress bar at `now`, `None` while preparing.
fn card_fill(card: &OperationCard, now: Instant, reduce_motion: bool) -> Option<f32> {
    match &card.phase {
        CardPhase::Running { progress, .. } => progress.fill_ratio(now, reduce_motion),
        CardPhase::Succeeded { .. } => Some(1.0),
    }
}

/// Fade alpha of a success card currently leaving the screen, 1.0 while
/// fully visible.
fn card_alpha(card: &OperationCard, now: Instant, reduce_motion: bool) -> f32 {
    if let CardPhase::Succeeded {
        exiting_since: Some(started),
        ..
    } = &card.phase
    {
        if reduce_motion {
            return 0.0;
        }
        let elapsed = now.saturating_duration_since(*started);
        if elapsed >= CARD_FADE {
            return 0.0;
        }
        return 1.0 - elapsed.as_secs_f32() / CARD_FADE.as_secs_f32();
    }
    1.0
}

/// Renders the whole overlay: the stacked visible cards plus the fold bar
/// when cards hide behind it. `bottom` is the clearance from the window
/// bottom edge; callers add the status bar height so the stack never
/// covers the bar. `extra_top` mounts one more child above every card —
/// the operation-summary reminder card (WND-133) keeps its physical place
/// at the head of the same column so the two overlays never overlap.
/// `None` when the group is empty, the status bar collapsed it, and there
/// is no extra child.
#[allow(clippy::too_many_arguments)]
pub fn render_card_group(
    palette: &Palette,
    fonts: &Fonts,
    catalogs: &Catalogs,
    texts: &CardTexts,
    group: &CardGroup,
    focuses: &CardFocusMap,
    now: Instant,
    reduce_motion: bool,
    bottom: f32,
    on_cancel: CardHandler,
    on_undo: CardHandler,
    on_close: CardHandler,
    on_fold: CardHandler,
    on_hover: CardHoverHandler,
    extra_top: Option<gpui::AnyElement>,
) -> Option<gpui::AnyElement> {
    if (group.is_empty() || group.collapsed()) && extra_top.is_none() {
        return None;
    }
    let mut stack = div()
        .absolute()
        .right(px(CARD_MARGIN))
        .bottom(px(bottom))
        .w(px(CARD_W))
        .flex()
        .flex_col()
        .gap(px(CARD_GAP));
    if let Some(extra) = extra_top {
        stack = stack.child(extra);
    }
    let hidden = group.hidden_count();
    for card in group.visible_cards() {
        let alpha = card_alpha(card, now, reduce_motion);
        if alpha <= 0.0 {
            continue;
        }
        stack = stack.child(render_one_card(
            palette,
            fonts,
            catalogs,
            texts,
            card,
            focuses.get(&card.id),
            now,
            reduce_motion,
            alpha,
            std::rc::Rc::clone(&on_cancel),
            std::rc::Rc::clone(&on_undo),
            std::rc::Rc::clone(&on_close),
            std::rc::Rc::clone(&on_hover),
        ));
    }
    if hidden > 0 {
        let running = group.running_count();
        let label = catalogs.resolve(
            "progress.fold_overflow",
            &[
                ("folded", &hidden.to_string()),
                ("running", &running.to_string()),
            ],
        );
        stack = stack.child(
            div()
                .id("op-card-fold")
                .test_support()
                .cursor_pointer()
                .flex()
                .items_center()
                .justify_center()
                .h(px(26.0))
                .rounded(px(palette.radius_ctl / 2.0))
                .bg(palette.surface_3)
                .border_1()
                .border_color(palette.line_strong)
                .text_size(px(palette.fs_xs))
                .line_height(px(palette.lh_xs))
                .text_color(palette.fg_muted)
                .aria_label(label.clone())
                .child(label)
                .on_click(move |_, window, cx| on_fold(0, window, cx)),
        );
    }
    Some(stack.into_any_element())
}

/// Renders one card: title line, optional current-item line, progress bar
/// or preparing placeholder, and the phase's action row.
#[allow(clippy::too_many_arguments)]
fn render_one_card(
    palette: &Palette,
    fonts: &Fonts,
    catalogs: &Catalogs,
    texts: &CardTexts,
    card: &OperationCard,
    focus: Option<&FocusHandle>,
    now: Instant,
    reduce_motion: bool,
    alpha: f32,
    on_cancel: CardHandler,
    on_undo: CardHandler,
    on_close: CardHandler,
    on_hover: CardHoverHandler,
) -> gpui::AnyElement {
    let title = card_title(card, catalogs);
    let id = card.id;
    let mut body = div()
        .flex()
        .flex_col()
        .gap(px(6.0))
        .px(px(12.0))
        .py(px(10.0));
    body = body.child(
        div()
            .id("op-card-title")
            .test_support()
            .min_w(px(0.0))
            .overflow_hidden()
            .whitespace_nowrap()
            .text_ellipsis()
            .text_size(px(palette.fs_sm))
            .line_height(px(palette.lh_sm))
            .text_color(palette.fg)
            .child(title.clone()),
    );
    if let Some(item) = &card.current_item {
        body = body.child(
            div()
                .id("op-card-item")
                .test_support()
                .min_w(px(0.0))
                .overflow_hidden()
                .whitespace_nowrap()
                .text_ellipsis()
                .text_size(px(palette.fs_xs))
                .line_height(px(palette.lh_xs))
                .text_color(palette.fg_muted)
                .child(item.clone()),
        );
    }
    match &card.phase {
        CardPhase::Running {
            progress,
            cancel_requested,
        } => {
            if progress.is_preparing() {
                body = body.child(
                    div()
                        .id("op-card-preparing")
                        .test_support()
                        .text_size(px(palette.fs_xs))
                        .line_height(px(palette.lh_xs))
                        .text_color(palette.fg_muted)
                        .child(texts.preparing.clone()),
                );
            } else {
                let ratio = card_fill(card, now, reduce_motion).unwrap_or(0.0);
                body = body.child(
                    div()
                        .id("op-card-bar")
                        .test_support()
                        .w_full()
                        .h(px(CARD_BAR_H))
                        .rounded(px(CARD_BAR_H / 2.0))
                        .bg(with_alpha_factor(palette.fg, 0.15))
                        .child(
                            div()
                                .id("op-card-bar-fill")
                                .test_support()
                                .h_full()
                                .w(gpui::relative(ratio))
                                .rounded(px(CARD_BAR_H / 2.0))
                                .bg(palette.accent),
                        ),
                );
            }
            let cancel_label = if *cancel_requested {
                texts.cancelling.clone()
            } else {
                catalogs.resolve("dialog.cancel", &[])
            };
            let mut cancel = div()
                .id("op-card-cancel")
                .test_support()
                .cursor_pointer()
                .flex_none()
                .px(px(8.0))
                .py(px(2.0))
                .rounded(px(palette.radius_ctl / 2.0))
                .border_1()
                .border_color(palette.line_strong)
                .text_size(px(palette.fs_xs))
                .line_height(px(palette.lh_xs))
                .text_color(palette.danger)
                .aria_label(cancel_label.clone())
                .child(cancel_label)
                .on_click({
                    let on_cancel = std::rc::Rc::clone(&on_cancel);
                    move |_, window, cx| on_cancel(id, window, cx)
                });
            if *cancel_requested {
                // The cancelling state stays visible but inert: repeated
                // presses neither re-fire nor restyle the action.
                cancel = cancel.opacity(0.55);
            }
            body = body.child(div().flex().justify_end().flex_none().child(cancel));
        }
        CardPhase::Succeeded { undoable, .. } => {
            body = body.child(
                div()
                    .flex()
                    .items_center()
                    .justify_end()
                    .gap(px(8.0))
                    .flex_none()
                    .child({
                        let mut row = div().flex().items_center().gap(px(8.0));
                        if *undoable {
                            row = row.child(
                                div()
                                    .id("op-card-undo")
                                    .test_support()
                                    .cursor_pointer()
                                    .flex_none()
                                    .px(px(8.0))
                                    .py(px(2.0))
                                    .rounded(px(palette.radius_ctl / 2.0))
                                    .text_size(px(palette.fs_xs))
                                    .line_height(px(palette.lh_xs))
                                    .text_color(palette.accent)
                                    .aria_label(texts.undo.clone())
                                    .child(texts.undo.clone())
                                    .on_click({
                                        let on_undo = std::rc::Rc::clone(&on_undo);
                                        move |_, window, cx| on_undo(id, window, cx)
                                    }),
                            );
                        }
                        row = row.child(
                            div()
                                .id("op-card-close")
                                .test_support()
                                .cursor_pointer()
                                .flex_none()
                                .px(px(6.0))
                                .py(px(2.0))
                                .rounded(px(palette.radius_ctl / 2.0))
                                .text_size(px(palette.fs_xs))
                                .line_height(px(palette.lh_xs))
                                .text_color(palette.fg_faint)
                                .aria_label(texts.close.clone())
                                .child("×")
                                .on_click({
                                    let on_close = std::rc::Rc::clone(&on_close);
                                    move |_, window, cx| on_close(id, window, cx)
                                }),
                        );
                        row
                    }),
            );
        }
    }
    let mut card_root = super::regions::with_ui_font(
        div()
            .flex()
            .flex_col()
            .rounded(px(palette.radius_pane))
            .bg(palette.surface_3)
            .border_1()
            .border_color(palette.line_strong)
            .text_color(palette.fg),
        fonts,
    )
    .id(("op-card", id))
    .test_support()
    .min_w(px(0.0))
    .overflow_hidden();
    if let Some(handle) = focus {
        card_root = card_root.track_focus(handle);
    }
    card_root = card_root.opacity(alpha).on_hover({
        let on_hover = std::rc::Rc::clone(&on_hover);
        move |hovered: &bool, window, cx| on_hover(id, *hovered, window, cx)
    });
    card_root.child(body).into_any_element()
}

#[cfg(test)]
mod cards_tests;
