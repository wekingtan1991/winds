//! File list tables over `winds-core` entry rows, styled only with theme tokens.

use std::rc::Rc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use gpui_kit::component::input::{Input, InputState};
use gpui_kit::{
    AnyElement, App, Div, Entity, Hsla, MouseButton, MouseDownEvent, Pixels, Point, TestSupportExt,
    UniformListScrollHandle, Window, div, point, prelude::*, px, uniform_list,
};
use winds_core::contract::{
    EntryAttributes, EntryIdIssuer, EntryKind, EntryName, EntryRow, FileEntry, PlaceholderState,
    RootId,
};
use winds_view_logic::keybinding::Modifiers as LogicalModifiers;
use winds_view_logic::window::PageWindow;

use super::i18n::Catalogs;
use super::keys;
use super::regions::{MODIFIED_COL_W, SIZE_COL_W, TYPE_COL_W};
use super::theme::{Fonts, Palette, with_alpha_factor};

/// Handler invoked when a visible row is clicked, carrying row index and logical modifiers.
pub type RowClickHandler = Rc<dyn Fn(&(usize, LogicalModifiers), &mut Window, &mut App)>;
/// Handler invoked when a row receives the context-menu input, carrying the
/// window-local anchor position for the popup.
pub type RowMenuHandler = Rc<dyn Fn(&Point<Pixels>, &mut Window, &mut App)>;

/// Localized labels for the type column.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ListTypeLabels {
    /// Type text for directories.
    pub directory: String,
    /// Type text for regular files.
    pub file: String,
    /// Type text for links and reparse points.
    pub link: String,
}

impl ListTypeLabels {
    /// Resolves the type column labels from the locale catalogs.
    pub fn from_catalogs(catalogs: &Catalogs) -> Self {
        Self {
            directory: catalogs.resolve("file.type.directory", &[]),
            file: catalogs.resolve("file.type.file", &[]),
            link: catalogs.resolve("file.type.link", &[]),
        }
    }

    fn of(&self, kind: EntryKind) -> &str {
        match kind {
            EntryKind::Directory => &self.directory,
            EntryKind::File => &self.file,
            EntryKind::Link => &self.link,
        }
    }
}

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

/// Parses an ISO 8601 UTC timestamp (`YYYY-MM-DDTHH:MM:SSZ`) into `SystemTime`.
///
/// Rejects non-ASCII text before slicing, so multi-byte input cannot split a
/// character boundary, and validates every field range.
pub fn parse_iso_utc(text: &str) -> Option<SystemTime> {
    if !text.is_ascii() || text.len() < 20 {
        return None;
    }
    let bytes = text.as_bytes();
    if bytes[4] != b'-'
        || bytes[7] != b'-'
        || bytes[10] != b'T'
        || bytes[13] != b':'
        || bytes[16] != b':'
    {
        return None;
    }
    if bytes[19] == b'.' {
        let suffix = &text[19..];
        if !suffix.ends_with('Z') {
            return None;
        }
    } else if bytes[19] != b'Z' || text.len() != 20 {
        return None;
    }
    let year: i64 = text[0..4].parse().ok()?;
    let month: u32 = text[5..7].parse().ok()?;
    let day: u32 = text[8..10].parse().ok()?;
    let hour: u32 = text[11..13].parse().ok()?;
    let minute: u32 = text[14..16].parse().ok()?;
    let second: u32 = text[17..19].parse().ok()?;
    if !(1..=12).contains(&month)
        || !(1..=31).contains(&day)
        || hour >= 24
        || minute >= 60
        || second >= 60
    {
        return None;
    }
    let days = days_from_civil(year, month, day);
    let secs = days
        .checked_mul(86_400)?
        .checked_add(i64::from(hour) * 3_600 + i64::from(minute) * 60 + i64::from(second))?;
    if secs >= 0 {
        Some(UNIX_EPOCH + Duration::from_secs(secs as u64))
    } else {
        Some(UNIX_EPOCH - Duration::from_secs(secs.unsigned_abs()))
    }
}

/// Formats a modification time as `YYYY-MM-DD HH:MM` in UTC.
pub fn format_timestamp(time: Option<SystemTime>) -> String {
    let Some(time) = time else {
        return String::new();
    };
    let Ok(since_epoch) = time.duration_since(UNIX_EPOCH) else {
        return String::new();
    };
    let secs = since_epoch.as_secs();
    let days = (secs / 86_400) as i64;
    let rem = secs % 86_400;
    let (year, month, day) = civil_from_days(days);
    if !(1..=9999).contains(&year) {
        return String::new();
    }
    let hour = rem / 3_600;
    let minute = (rem % 3_600) / 60;
    format!("{year:04}-{month:02}-{day:02} {hour:02}:{minute:02}")
}

fn days_from_civil(year: i64, month: u32, day: u32) -> i64 {
    let month = i64::from(month);
    let day = i64::from(day);
    let adjusted_year = year - i64::from(month <= 2);
    let era = if adjusted_year >= 0 {
        adjusted_year
    } else {
        adjusted_year - 399
    } / 400;
    let year_of_era = adjusted_year - era * 400;
    let month_prime = month + if month > 2 { -3 } else { 9 };
    let day_of_year = (153 * month_prime + 2) / 5 + day - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    era * 146_097 + day_of_era - 719_468
}

fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let day_of_era = z - era * 146_097;
    let year_of_era =
        (day_of_era - day_of_era / 1_460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let year = year_of_era + era * 400;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_prime = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * month_prime + 2) / 5 + 1;
    let month = month_prime + if month_prime < 10 { 3 } else { -9 };
    let year = year + i64::from(month <= 2);
    (year, month as u32, day as u32)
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
        match self.row_entered_at.get(index).copied().flatten() {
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

/// Scrolls the list so that `scroll_y` pixels sit above the viewport.
pub fn apply_scroll(scroll: &UniformListScrollHandle, scroll_y: f32) {
    let handle = &scroll.0.borrow().base_handle;
    let max_down = -f32::from(handle.max_offset().y);
    let clamped = scroll_y.clamp(0.0, max_down.max(0.0));
    handle.set_offset(point(px(0.0), px(-clamped)));
}

/// Compact fixture data the probe list renders from.
///
/// This mirrors what `winds-core` keeps in a snapshot: names and metadata for
/// the whole directory in compact form. `EntryRow` values are built for the
/// visible range only, so the probe never holds view-level rows for the whole
/// fixture (ADR-0006 architecture layer).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FixtureRow {
    /// Entry name as the manifest lists it.
    pub name: String,
    /// Whether the entry is a directory.
    pub is_dir: bool,
    /// Size in bytes; `None` for directories.
    pub size: Option<u64>,
    /// Modification time; directories may carry one too.
    pub modified: Option<SystemTime>,
}

fn fixture_entry_row(rows: &[FixtureRow], index: usize, issuer: &EntryIdIssuer) -> EntryRow {
    let row = &rows[index];
    EntryRow::Data(FileEntry {
        id: issuer.issue_degraded(&RootId("fixture".to_owned()), 0, index as u64),
        name: EntryName::new(row.name.clone()).unwrap_or_else(|| {
            EntryName::new(format!("entry-{index}")).expect("the fallback fixture name is valid")
        }),
        kind: if row.is_dir {
            EntryKind::Directory
        } else {
            EntryKind::File
        },
        size: if row.is_dir { None } else { row.size },
        modified: row.modified,
        attributes: EntryAttributes::default(),
        placeholder: PlaceholderState::Local,
    })
}

/// Renders the probe list: column strip, virtualized fixture rows and status bar.
///
/// Only the visible range is turned into `EntryRow` values, one per frame.
pub fn render_list(
    rows: &Rc<Vec<FixtureRow>>,
    animations: &ListAnimations,
    scroll: &UniformListScrollHandle,
    palette: &Palette,
    fonts: &Fonts,
    labels: &ListTypeLabels,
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

    let rows = Rc::clone(rows);
    let issuer = EntryIdIssuer::new();
    let palette = Rc::new(palette.clone());
    let fonts = Rc::new(fonts.clone());
    let labels = Rc::new(labels.clone());
    let animations = Rc::new(animations.clone());
    let total = rows.len();
    let list = uniform_list("fixture-list", total, move |range, _, _| {
        range
            .map(|index| {
                let row = fixture_entry_row(&rows, index, &issuer);
                let enter = animations.enter_alpha(index, now, palette.motion_enter);
                let selection = animations.selection_alpha(index, now, palette.motion_base);
                render_entry_row(
                    &row, enter, selection, false, &palette, &fonts, &labels, None, None, None,
                    None,
                )
            })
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
        .child(list)
        .child(status)
        .into_any_element()
}

/// Renders the product's virtualized list over the bounded page window.
///
/// Only the visible range reaches the row closure; rows outside the loaded
/// page render as fixed-height placeholders until scrolling requests their page.
#[allow(clippy::too_many_arguments)]
pub fn render_virtual_list(
    window: Rc<PageWindow>,
    selected_rows: Rc<Vec<usize>>,
    focused_row: Option<usize>,
    scroll: &UniformListScrollHandle,
    palette: &Palette,
    fonts: &Fonts,
    labels: &ListTypeLabels,
    on_row_click: RowClickHandler,
    on_row_menu: RowMenuHandler,
    edit_cell: Option<(usize, Entity<InputState>)>,
    edit_error: Option<String>,
) -> AnyElement {
    let palette = Rc::new(palette.clone());
    let fonts = Rc::new(fonts.clone());
    let labels = Rc::new(labels.clone());
    let row_height = palette.row_h;
    uniform_list("file-list", window.total(), move |range, _, _| {
        range
            .map(|index| match window.row(index) {
                Some(row) => {
                    let edit_here = edit_cell
                        .as_ref()
                        .and_then(|(row, input)| (*row == index).then_some(input.clone()));
                    render_entry_row(
                        row,
                        1.0,
                        f32::from(selected_rows.contains(&index)),
                        focused_row == Some(index),
                        &palette,
                        &fonts,
                        &labels,
                        Some((index, &on_row_click)),
                        Some(&on_row_menu),
                        edit_here,
                        edit_error.clone(),
                    )
                }
                None => placeholder_row(row_height),
            })
            .collect::<Vec<AnyElement>>()
    })
    .track_scroll(scroll)
    .size_full()
    .into_any_element()
}

fn placeholder_row(row_height: f32) -> AnyElement {
    div()
        .h(px(row_height))
        .w_full()
        .flex_shrink_0()
        .into_any_element()
}

/// Renders one row. Only the visible range reaches this function.
#[allow(clippy::too_many_arguments)]
fn render_entry_row(
    row: &EntryRow,
    enter: f32,
    selection: f32,
    focused: bool,
    palette: &Palette,
    fonts: &Fonts,
    labels: &ListTypeLabels,
    click: Option<(usize, &RowClickHandler)>,
    menu: Option<&RowMenuHandler>,
    edit_here: Option<Entity<InputState>>,
    edit_error: Option<String>,
) -> AnyElement {
    let element = match row {
        EntryRow::GroupHeader(header) => div()
            .h(px(palette.row_h))
            .w_full()
            .flex()
            .items_center()
            .px(px(palette.ctl_px))
            .border_b_1()
            .border_color(palette.line)
            .text_size(px(palette.fs_sm))
            .line_height(px(palette.lh_sm))
            .text_color(palette.fg_muted)
            .child(header.label.clone()),
        EntryRow::Data(entry) => render_file_row(
            entry, enter, selection, focused, palette, fonts, labels, edit_here, edit_error,
        ),
    };
    if let Some((index, handler)) = click {
        let handler = Rc::clone(handler);
        let menu = menu.map(Rc::clone);
        return element
            .id(("file-row", index))
            .test_support()
            .cursor_pointer()
            .on_click(move |event, window, cx| {
                let modifiers = keys::logical_modifiers(&event.modifiers());
                handler(&(index, modifiers), window, cx);
            })
            .when_some(menu, |element, menu| {
                element.on_mouse_down(
                    MouseButton::Right,
                    move |event: &MouseDownEvent, window, cx| {
                        menu(&event.position, window, cx);
                    },
                )
            })
            .into_any_element();
    }
    element.into_any_element()
}

#[allow(clippy::too_many_arguments)]
fn render_file_row(
    entry: &FileEntry,
    enter: f32,
    selection: f32,
    focused: bool,
    palette: &Palette,
    fonts: &Fonts,
    labels: &ListTypeLabels,
    edit_here: Option<Entity<InputState>>,
    edit_error: Option<String>,
) -> Div {
    let is_dir = entry.kind == EntryKind::Directory;
    let glyph_color = if is_dir {
        with_alpha_factor(palette.fg_muted, 0.8 * enter)
    } else {
        with_alpha_factor(palette.fg_faint, enter)
    };
    let muted_color = with_alpha_factor(palette.fg_muted, enter);
    let size = if is_dir {
        String::new()
    } else {
        entry.size.map(format_size).unwrap_or_default()
    };
    let modified = format_timestamp(entry.modified);

    let mut row = div()
        .h(px(palette.row_h))
        .w_full()
        .flex()
        .items_center()
        .px(px(4.0))
        .border_b_1()
        .border_color(palette.line)
        .bg(with_alpha_factor(
            palette.fg,
            palette.selection_tint * selection * enter,
        ))
        .text_size(px(palette.fs_sm))
        .line_height(px(palette.lh_sm))
        .text_color(with_alpha_factor(palette.fg, enter));
    if focused {
        row = row.border_l_2().border_color(palette.accent);
    }
    if let Some(ui) = &fonts.ui {
        row = row.font_family(ui.clone());
    }

    row.child(
        div()
            .flex_1()
            .min_w(px(0.0))
            .h_full()
            .flex()
            .items_center()
            .px(px(12.0))
            .overflow_hidden()
            .child(
                div()
                    .size(px(palette.icon))
                    .flex_shrink_0()
                    .mr(px(10.0))
                    .rounded(px(palette.radius_ctl / 3.0))
                    .border_1()
                    .border_color(glyph_color),
            )
            .child(match edit_here {
                Some(input) => {
                    // While the editor carries a rejection the message is
                    // also its accessible label, pairing the focused input
                    // with the bubble node below it.
                    let mut editor = Input::new(&input)
                        .id("inline-edit")
                        .appearance(false)
                        .bordered(false)
                        .text_size(px(palette.fs_sm))
                        .text_color(palette.fg)
                        .flex_1()
                        .min_w(px(0.0));
                    if let Some(error) = edit_error {
                        editor = editor.aria_label(error);
                    }
                    editor.into_any_element()
                }
                None => div()
                    .min_w(px(0.0))
                    .flex_1()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .child(entry.name.as_str().to_owned())
                    .into_any_element(),
            }),
    )
    .child(fixed_column(
        MODIFIED_COL_W,
        muted_color,
        fonts,
        modified,
        true,
    ))
    .child(fixed_column(
        TYPE_COL_W,
        muted_color,
        fonts,
        labels.of(entry.kind).to_owned(),
        false,
    ))
    .child(fixed_column(SIZE_COL_W, muted_color, fonts, size, true))
}

fn fixed_column(width: f32, color: Hsla, fonts: &Fonts, text: String, right_aligned: bool) -> Div {
    let mut column = div()
        .w(px(width))
        .h_full()
        .flex_none()
        .flex()
        .items_center()
        .px(px(12.0))
        .overflow_hidden()
        .whitespace_nowrap();
    if right_aligned {
        column = column.justify_end();
    } else if let Some(ui) = &fonts.ui {
        column = column.font_family(ui.clone());
    }
    let mut text = div().text_color(color).child(text);
    if right_aligned && let Some(mono) = &fonts.mono {
        text = text.font_family(mono.clone());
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
    fn parses_and_formats_timestamps_without_slicing_multibyte_text() {
        let parsed = parse_iso_utc("2026-03-20T02:18:00Z").expect("valid ISO UTC");
        assert_eq!(format_timestamp(Some(parsed)), "2026-03-20 02:18");
        assert_eq!(format_timestamp(None), "");
        assert!(parse_iso_utc("").is_none());
        assert!(parse_iso_utc("2026-03-20").is_none());
        assert!(parse_iso_utc("二〇二六-03-20T02:18:00Z").is_none());
        assert!(parse_iso_utc("2026-13-20T02:18:00Z").is_none());
        assert!(parse_iso_utc("2026-03-20T25:18:00Z").is_none());
        assert!(parse_iso_utc("2026-03-20T02:18:00+08:00").is_none());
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
        assert_eq!(animations.enter_alpha(99, now, enter), 1.0);
        animations.track_visible_rows(3, 6, now + enter);
        assert_eq!(animations.enter_alpha(2, now + enter, enter), 1.0);
        assert_eq!(animations.enter_alpha(5, now + enter, enter), 0.0);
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
