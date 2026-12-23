//! File list table over fixture entries, styled only with theme tokens.
//! Probe wiring lands with WND-17.

#![allow(dead_code)] // TODO: remove once WND-17 renders the probe list.

use std::time::{Duration, Instant};

use gpui_kit::{
    AnyElement, Div, Hsla, UniformListScrollHandle, div, point, prelude::*, px, uniform_list,
};

use super::theme::{Fonts, Palette, with_alpha_factor};

/// Re-exported so the list API carries the manifest entry type it renders.
pub use super::test_control::FixtureEntry;

pub fn describe() -> &'static str {
    "tables: fixture list rendering and animation"
}

/// Width of the size and modification-time columns in logical pixels.
const SIZE_COL_W: f32 = 120.0;
const MTIME_COL_W: f32 = 150.0;

/// Formats a byte count the way a file manager column shows it.
pub fn format_size(size: u64) -> String {
    const KB: u64 = 1024;
    const MB: u64 = KB * KB;
    const GB: u64 = MB * KB;
    if size < KB {
        format!("{size} B")
    } else if size < MB {
        format!("{:.1} KB", size as f64 / KB as f64)
    } else if size < GB {
        format!("{:.1} MB", size as f64 / MB as f64)
    } else {
        format!("{:.2} GB", size as f64 / GB as f64)
    }
}

/// Turns the manifest's ISO 8601 time into `YYYY-MM-DD HH:MM`.
pub fn format_mtime(mtime_utc: &str) -> String {
    let bytes = mtime_utc.as_bytes();
    match (bytes.len() >= 16, bytes.get(10)) {
        (true, Some(b'T')) => format!("{} {}", &mtime_utc[..10], &mtime_utc[11..16]),
        _ => mtime_utc.to_owned(),
    }
}

/// Frame-by-frame animation state the probe drives. Animations are state
/// driven on purpose: the probe measures the animations-all-on case even when
/// the operating system asks for reduced motion.
#[derive(Debug, Clone)]
pub struct ListAnimations {
    /// Vertical scroll position in logical pixels from the top of the list.
    pub scroll_y: f32,
    /// Row the selection highlight is moving to.
    pub selected: usize,
    /// Row the selection highlight is moving away from.
    pub previous: usize,
    /// When the selection last changed; drives the `motion.base` transition.
    pub selection_changed_at: Option<Instant>,
    /// When each row last scrolled into view; drives the `motion.enter` fade.
    pub row_entered_at: Vec<Option<Instant>>,
    /// 0..=1 pulse on the `motion.fast` cadence, shown in the status bar.
    pub pulse: f32,
}

impl ListAnimations {
    /// Creates the static state for a list of `row_count` rows.
    pub fn new(row_count: usize) -> Self {
        Self {
            scroll_y: 0.0,
            selected: 0,
            previous: 0,
            selection_changed_at: None,
            row_entered_at: vec![None; row_count],
            pulse: 0.0,
        }
    }

    /// Marks rows entering or leaving the viewport `[first, last)`.
    pub fn track_visible_rows(&mut self, first: usize, last: usize, now: Instant) {
        for (index, entered_at) in self.row_entered_at.iter_mut().enumerate() {
            if index >= first && index < last {
                entered_at.get_or_insert(now);
            } else {
                *entered_at = None;
            }
        }
    }

    /// Moves the selection to `row`; the highlight fades between rows on
    /// `motion.base`.
    pub fn select(&mut self, row: usize, now: Instant) {
        if row == self.selected {
            return;
        }
        self.previous = self.selected;
        self.selected = row;
        self.selection_changed_at = Some(now);
    }

    /// Opacity of row `index` during its `enter` fade.
    pub fn enter_alpha(&self, index: usize, now: Instant, enter: Duration) -> f32 {
        match self.row_entered_at[index] {
            Some(entered_at) => progress(now.saturating_duration_since(entered_at), enter),
            None => 1.0,
        }
    }

    /// Strength of the selection tint on row `index` during its `base` move.
    pub fn selection_alpha(&self, index: usize, now: Instant, base: Duration) -> f32 {
        let Some(changed_at) = self.selection_changed_at else {
            return f32::from(index == self.selected);
        };
        let t = ease_in_out(progress(now.saturating_duration_since(changed_at), base));
        if index == self.selected {
            t
        } else if index == self.previous {
            1.0 - t
        } else {
            0.0
        }
    }
}

/// Linear progress through `duration`, clamped to 0..=1.
pub fn progress(elapsed: Duration, duration: Duration) -> f32 {
    if duration.is_zero() {
        return 1.0;
    }
    (elapsed.as_secs_f32() / duration.as_secs_f32()).clamp(0.0, 1.0)
}

/// Quadratic ease-in-out, matching GPUI's `ease_in_out`.
pub fn ease_in_out(delta: f32) -> f32 {
    if delta < 0.5 {
        2.0 * delta * delta
    } else {
        1.0 - (-2.0 * delta + 2.0).powi(2) / 2.0
    }
}

/// The range of rows a viewport shows: `[first, last)`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VisibleRows {
    /// First visible row index.
    pub first: usize,
    /// Row index one past the last visible row.
    pub last: usize,
}

/// Computes the `[first, last)` rows a viewport of `list_height` pixels shows.
pub fn visible_rows(
    scroll_y: f32,
    list_height: f32,
    row_height: f32,
    row_count: usize,
) -> VisibleRows {
    let first = (scroll_y.max(0.0) / row_height).floor() as usize;
    let shown = (list_height.max(0.0) / row_height).ceil() as usize + 1;
    VisibleRows {
        first,
        last: (first + shown).min(row_count),
    }
}

/// Scrolls the list so that `scroll_y` pixels sit above the viewport.
pub fn apply_scroll(scroll: &UniformListScrollHandle, scroll_y: f32) {
    let handle = &scroll.0.borrow().base_handle;
    let max_down = -f32::from(handle.max_offset().y);
    let clamped = scroll_y.clamp(0.0, max_down.max(0.0));
    handle.set_offset(point(px(0.0), px(-clamped)));
}

/// Renders the list: column strip, virtualized rows and status bar.
pub fn render_list(
    entries: &[FixtureEntry],
    animations: &ListAnimations,
    scroll: &UniformListScrollHandle,
    palette: &Palette,
    fonts: &Fonts,
    now: Instant,
) -> AnyElement {
    let canvas = palette.canvas;
    let header = div()
        .h(px(palette.row_h))
        .w_full()
        .flex_shrink_0()
        .bg(palette.surface_1)
        .border_b_1()
        .border_color(palette.line);

    let pulse = animations.pulse;
    let status = div()
        .h(px(palette.status_h))
        .w_full()
        .flex_shrink_0()
        .bg(palette.surface_1)
        .border_t_1()
        .border_color(palette.line)
        .flex()
        .items_center()
        .px(px(palette.ctl_px))
        .child(
            div()
                .h(px(4.0))
                .w(px(120.0 + 240.0 * pulse))
                .rounded(px(palette.radius_ctl / 2.0))
                .bg(with_alpha_factor(palette.accent, 0.35 + 0.65 * pulse)),
        );

    let entries = std::rc::Rc::new(entries.to_vec());
    let palette = std::rc::Rc::new(palette.clone());
    let fonts = std::rc::Rc::new(fonts.clone());
    let animations = std::rc::Rc::new(animations.clone());
    let rows = uniform_list("fixture-list", entries.len(), move |range, _, _| {
        range
            .map(|index| render_row(index, &entries, &animations, &palette, &fonts, now))
            .collect::<Vec<AnyElement>>()
    })
    .track_scroll(scroll)
    .flex_1()
    .w_full()
    .min_h_0();

    div()
        .size_full()
        .flex()
        .flex_col()
        .bg(canvas)
        .child(header)
        .child(rows)
        .child(status)
        .into_any_element()
}

/// Renders one row. Only the visible range reaches this function.
fn render_row(
    index: usize,
    entries: &[FixtureEntry],
    animations: &ListAnimations,
    palette: &Palette,
    fonts: &Fonts,
    now: Instant,
) -> AnyElement {
    let entry = &entries[index];
    let enter = animations.enter_alpha(index, now, palette.motion_enter);
    let selection = animations.selection_alpha(index, now, palette.motion_base);
    let glyph_color = if entry.is_dir {
        with_alpha_factor(palette.accent, 0.8 * enter)
    } else {
        with_alpha_factor(palette.fg_faint, enter)
    };
    let muted_color = with_alpha_factor(palette.fg_muted, enter);
    let size = if entry.is_dir {
        String::new()
    } else {
        format_size(entry.size)
    };
    let mtime = format_mtime(&entry.mtime_utc);

    let mut row = div()
        .h(px(palette.row_h))
        .w_full()
        .flex()
        .items_center()
        .px(px(palette.ctl_px))
        .border_b_1()
        .border_color(palette.line)
        .bg(with_alpha_factor(
            palette.accent,
            palette.selection_tint * selection * enter,
        ))
        .text_size(px(palette.fs_sm))
        .line_height(px(palette.lh_sm))
        .text_color(with_alpha_factor(palette.fg, enter));
    if let Some(ui) = &fonts.ui {
        row = row.font_family(ui.clone());
    }

    row.child(
        div()
            .size(px(palette.icon))
            .flex_shrink_0()
            .mr(px(10.0))
            .rounded(px(palette.radius_ctl / 3.0))
            .border_1()
            .border_color(glyph_color),
    )
    .child(
        div()
            .flex_1()
            .overflow_hidden()
            .whitespace_nowrap()
            .text_ellipsis()
            .child(entry.name.clone()),
    )
    .child(mono_column(SIZE_COL_W, muted_color, fonts, size))
    .child(mono_column(MTIME_COL_W, muted_color, fonts, mtime))
    .into_any_element()
}

/// A right-aligned column in the monospace family.
fn mono_column(width: f32, color: Hsla, fonts: &Fonts, text: String) -> Div {
    let mut column = div()
        .w(px(width))
        .flex_shrink_0()
        .flex()
        .justify_end()
        .text_color(color);
    if let Some(mono) = &fonts.mono {
        column = column.font_family(mono.clone());
    }
    column.child(text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_sizes_in_binary_units() {
        assert_eq!(format_size(0), "0 B");
        assert_eq!(format_size(1023), "1023 B");
        assert_eq!(format_size(1024), "1.0 KB");
        assert_eq!(format_size(1536), "1.5 KB");
        assert_eq!(format_size(64 * 1024 * 1024), "64.0 MB");
        assert_eq!(format_size(3 * 1024 * 1024 * 1024), "3.00 GB");
    }

    #[test]
    fn formats_mtime_to_minute_precision() {
        assert_eq!(format_mtime("2026-03-20T02:18:00Z"), "2026-03-20 02:18");
        assert_eq!(format_mtime("2026-03-20"), "2026-03-20");
        assert_eq!(format_mtime(""), "");
    }

    #[test]
    fn selection_fades_from_the_previous_row_to_the_new_one() {
        let now = Instant::now();
        let base = Duration::from_millis(200);
        let mut animations = ListAnimations::new(4);
        animations.select(2, now);
        let alpha = |index, at| animations.selection_alpha(index, at, base);
        assert_eq!(alpha(2, now), 0.0);
        assert_eq!((alpha(0, now), alpha(1, now)), (1.0, 0.0));
        assert!((alpha(2, now + base / 2) - 0.5).abs() < 1e-6);
        let after = now + base * 2;
        assert_eq!((alpha(2, after), alpha(0, after)), (1.0, 0.0));
    }

    #[test]
    fn rows_fade_in_when_they_enter_the_viewport() {
        let now = Instant::now();
        let enter = Duration::from_millis(240);
        let mut animations = ListAnimations::new(6);
        animations.track_visible_rows(2, 5, now);
        assert_eq!(animations.enter_alpha(3, now, enter), 0.0);
        assert_eq!(animations.enter_alpha(3, now + enter, enter), 1.0);
        assert_eq!(animations.enter_alpha(5, now, enter), 1.0);
        animations.track_visible_rows(3, 6, now + enter);
        assert_eq!(animations.enter_alpha(2, now + enter, enter), 1.0);
        assert_eq!(animations.enter_alpha(5, now + enter, enter), 0.0);
    }

    #[test]
    fn computes_the_visible_row_range() {
        let rows = visible_rows(720.0, 360.0, 36.0, 500);
        assert_eq!((rows.first, rows.last), (20, 31));
        assert_eq!(visible_rows(100_000.0, 360.0, 36.0, 500).last, 500);
        let empty = visible_rows(0.0, 0.0, 36.0, 0);
        assert_eq!((empty.first, empty.last), (0, 0));
    }

    #[test]
    fn progress_and_easing_stay_within_their_ranges() {
        let duration = Duration::from_millis(100);
        assert_eq!(progress(Duration::ZERO, duration), 0.0);
        assert_eq!(progress(duration, duration), 1.0);
        assert_eq!(progress(duration * 2, duration), 1.0);
        assert_eq!(progress(duration, Duration::ZERO), 1.0);
        assert_eq!(
            (ease_in_out(0.0), ease_in_out(0.5), ease_in_out(1.0)),
            (0.0, 0.5, 1.0)
        );
    }
}
