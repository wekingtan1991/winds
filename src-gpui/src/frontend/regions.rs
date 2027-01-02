//! Region views for the product window's single-pane skeleton: the
//! address/breadcrumb region, the list region and the status bar.

use gpui_kit::{
    AnyElement, App, ClickEvent, Div, FontWeight, IntoElement, TestSupportExt, Window, div,
    prelude::*, px,
};
use winds_core::contract::{SortDirection, SortField, SortIntent};
use winds_view_logic::sort::ColumnSortState;

use super::theme::{Fonts, Palette};

/// Height of the address/breadcrumb region in logical pixels (prototype toolbar row).
const ADDRESS_REGION_H: f32 = 48.0;
/// Horizontal padding of the full-width bars in logical pixels.
const BAR_PAD_X: f32 = 12.0;
/// Height of one breadcrumb item in logical pixels.
const CRUMB_H: f32 = 26.0;
/// Horizontal padding of one breadcrumb item in logical pixels.
const CRUMB_PAD_X: f32 = 8.0;
/// Horizontal padding inside the address bar in logical pixels.
const ADDRESS_BAR_PAD_R: f32 = 6.0;
/// Fixed width of the date-modified column in logical pixels.
pub const MODIFIED_COL_W: f32 = 150.0;
/// Fixed width of the type column in logical pixels.
pub const TYPE_COL_W: f32 = 120.0;
/// Fixed width of the size column in logical pixels.
pub const SIZE_COL_W: f32 = 96.0;
/// Height of the fixed chrome above and below the list body in logical pixels.
pub const LIST_CHROME_H: f32 = 112.0;
/// Weight of emphasized labels such as the current crumb and column titles.
const LABEL_WEIGHT: FontWeight = FontWeight(550.0);

/// Element id of the address/breadcrumb region.
pub const ADDRESS_REGION_ID: &str = "address-region";
/// Element id of the inset address bar.
pub const ADDRESS_BAR_ID: &str = "address-bar";
/// Element id of the breadcrumb trail.
pub const BREADCRUMB_ID: &str = "breadcrumb";
/// Element id of the editable address input shown while editing.
pub const ADDRESS_INPUT_ID: &str = "address-input";
/// Element id of the empty area of the address bar that switches to editing.
pub const ADDRESS_EDIT_ZONE_ID: &str = "address-edit-zone";
/// Element id of the rejected address-bar input message.
pub const ADDRESS_ERROR_ID: &str = "address-error";
/// Element id of the list region.
pub const LIST_REGION_ID: &str = "list-region";
/// Element id of the list column header strip.
pub const LIST_HEADER_ID: &str = "list-header";
/// Element id of the list body.
pub const LIST_BODY_ID: &str = "list-body";
/// Element id of the status bar.
pub const STATUS_BAR_ID: &str = "status-bar";
/// Element id of the non-interactive inline-edit bubble below the editor.
pub const EDIT_BUBBLE_ID: &str = "inline-edit-error";
/// Element id of the non-modal continue-edit action inside the bubble.
pub const EDIT_CONTINUE_ID: &str = "inline-edit-continue";

/// Horizontal sizing of a list column header.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ColumnWidth {
    /// Takes the remaining row width.
    Flex,
    /// Fixed width in logical pixels.
    Fixed(f32),
}

/// One column title in the list header.
#[derive(Debug, Clone, PartialEq)]
pub struct ColumnHeader {
    /// Column title resolved from the locale catalogs.
    pub label: String,
    /// Horizontal sizing of the column.
    pub width: ColumnWidth,
    /// Sort field the column header toggles when clicked.
    pub sort_field: SortField,
}

/// All user-visible strings the sortable column header needs to render.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SortHeaderLabels {
    /// Ascending sort indicator glyph.
    pub ascending_glyph: String,
    /// Descending sort indicator glyph.
    pub descending_glyph: String,
    /// Accessible label template for an ascending column.
    pub ascending_aria: String,
    /// Accessible label template for a descending column.
    pub descending_aria: String,
}

impl SortHeaderLabels {
    /// Resolves the sort header labels from the locale catalogs.
    pub fn from_catalogs(catalogs: &super::i18n::Catalogs) -> Self {
        Self {
            ascending_glyph: catalogs.resolve("list.sort.arrow_ascending", &[]),
            descending_glyph: catalogs.resolve("list.sort.arrow_descending", &[]),
            ascending_aria: catalogs.resolve("list.sort.aria_ascending", &[]),
            descending_aria: catalogs.resolve("list.sort.aria_descending", &[]),
        }
    }

    /// Accessible label of one column header in the given sort state.
    pub fn aria_label(&self, title: &str, state: ColumnSortState) -> String {
        match state {
            ColumnSortState::Inactive => title.to_owned(),
            ColumnSortState::Ascending => {
                super::i18n::format_message(&self.ascending_aria, &[("column", title)])
            }
            ColumnSortState::Descending => {
                super::i18n::format_message(&self.descending_aria, &[("column", title)])
            }
        }
    }

    /// Indicator glyph shown after a column title, if any.
    pub fn glyph(&self, state: ColumnSortState) -> Option<&str> {
        match state {
            ColumnSortState::Inactive => None,
            ColumnSortState::Ascending => Some(&self.ascending_glyph),
            ColumnSortState::Descending => Some(&self.descending_glyph),
        }
    }
}

/// The columns the skeleton list header shows: name, modification date, type and size.
pub fn default_columns(catalogs: &super::i18n::Catalogs) -> Vec<ColumnHeader> {
    vec![
        ColumnHeader {
            label: catalogs.resolve("list.column.name", &[]),
            width: ColumnWidth::Flex,
            sort_field: SortField::Name,
        },
        ColumnHeader {
            label: catalogs.resolve("list.column.modified", &[]),
            width: ColumnWidth::Fixed(MODIFIED_COL_W),
            sort_field: SortField::Modified,
        },
        ColumnHeader {
            label: catalogs.resolve("list.column.type", &[]),
            width: ColumnWidth::Fixed(TYPE_COL_W),
            sort_field: SortField::Kind,
        },
        ColumnHeader {
            label: catalogs.resolve("list.column.size", &[]),
            width: ColumnWidth::Fixed(SIZE_COL_W),
            sort_field: SortField::Size,
        },
    ]
}

/// Column header sort state for rendering one header strip.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HeaderSortState {
    /// Explicit sort intent currently declared by the view layer.
    pub intent: Option<SortIntent>,
}

pub(crate) fn with_ui_font(mut element: Div, fonts: &Fonts) -> Div {
    if let Some(ui) = fonts.ui.clone() {
        element = element.font_family(ui);
    }
    element
}

/// Renders the background of one breadcrumb step without click handling.
///
/// Interactive steps attach their own element id and click handler on the
/// returned element; the current step uses emphasized text.
pub fn breadcrumb_item(palette: &Palette, label: &str, is_current: bool) -> Div {
    let mut item = div()
        .h(px(CRUMB_H))
        .px(px(CRUMB_PAD_X))
        .flex()
        .items_center()
        .flex_none()
        .whitespace_nowrap()
        .text_color(if is_current {
            palette.fg
        } else {
            palette.fg_muted
        })
        .child(label.to_owned());
    if is_current {
        item = item.font_weight(LABEL_WEIGHT);
    }
    item
}

/// Renders the separator glyph between two breadcrumb steps.
pub fn breadcrumb_separator(palette: &Palette, separator: &str) -> Div {
    div()
        .flex_none()
        .text_color(palette.fg_faint)
        .child(separator.to_owned())
}

/// Renders the inset address bar shell that holds the breadcrumb trail or the
/// editable address input.
pub fn render_address_bar(palette: &Palette, children: Vec<AnyElement>) -> AnyElement {
    div()
        .id(ADDRESS_BAR_ID)
        .test_support()
        .h(px(palette.ctl_h))
        .w_full()
        .flex()
        .items_center()
        .gap(px(4.0))
        .pl(px(10.0))
        .pr(px(ADDRESS_BAR_PAD_R))
        .bg(palette.surface_2)
        .border_1()
        .border_color(palette.line)
        .rounded(px(palette.radius_ctl))
        .text_size(px(palette.fs_sm))
        .line_height(px(palette.lh_sm))
        .children(children)
        .into_any_element()
}

/// Renders the address/breadcrumb region: a surface-1 row holding the inset
/// address bar built by [`render_address_bar`].
pub fn render_address_region(palette: &Palette, fonts: &Fonts, bar: AnyElement) -> AnyElement {
    let region = with_ui_font(
        div()
            .h(px(ADDRESS_REGION_H))
            .w_full()
            .flex_shrink_0()
            .flex()
            .items_center()
            .px(px(BAR_PAD_X))
            .bg(palette.surface_1)
            .border_b_1()
            .border_color(palette.line),
        fonts,
    )
    .id(ADDRESS_REGION_ID)
    .test_support()
    .child(bar);
    region.into_any_element()
}

/// Renders the list region: a column header strip over a flexible list body.
///
/// `sort` carries the explicit sort intent for indicator and accessible-label
/// state; `on_sort_click` receives the clicked column's sort field. `overlay`
/// renders inside the list body as absolutely positioned content — the
/// inline-edit rejection bubble — without taking layout space.
#[allow(clippy::too_many_arguments)]
pub fn render_list_region(
    palette: &Palette,
    fonts: &Fonts,
    columns: &[ColumnHeader],
    sort_labels: &SortHeaderLabels,
    sort: HeaderSortState,
    on_sort_click: impl Fn(&SortField, &mut Window, &mut App) + 'static,
    body: AnyElement,
    overlay: Option<AnyElement>,
) -> AnyElement {
    let on_sort_click = std::rc::Rc::new(on_sort_click);
    let mut header = with_ui_font(
        div()
            .h(px(palette.row_h))
            .w_full()
            .flex_shrink_0()
            .flex()
            .items_center()
            .px(px(4.0))
            .bg(palette.canvas)
            .border_b_1()
            .border_color(palette.line)
            .text_size(px(palette.fs_sm))
            .line_height(px(palette.lh_sm))
            .text_color(palette.fg_muted),
        fonts,
    )
    .id(LIST_HEADER_ID)
    .test_support();
    let controller = sort.intent;
    for (index, column) in columns.iter().enumerate() {
        let state = match controller {
            Some(intent) if intent.field == column.sort_field => match intent.direction {
                SortDirection::Ascending => ColumnSortState::Ascending,
                SortDirection::Descending => ColumnSortState::Descending,
            },
            _ => ColumnSortState::Inactive,
        };
        let mut cell = div()
            .id(("list-column", index))
            .test_support()
            .h_full()
            .flex()
            .items_center()
            .gap(px(4.0))
            .px(px(BAR_PAD_X))
            .overflow_hidden()
            .whitespace_nowrap()
            .font_weight(LABEL_WEIGHT)
            .cursor_pointer()
            .text_color(if state == ColumnSortState::Inactive {
                palette.fg_muted
            } else {
                palette.fg
            })
            .aria_label(sort_labels.aria_label(&column.label, state))
            .on_click({
                let field = column.sort_field;
                let on_sort_click = std::rc::Rc::clone(&on_sort_click);
                move |_, window, cx| on_sort_click(&field, window, cx)
            })
            .child(column.label.clone());
        if let Some(glyph) = sort_labels.glyph(state) {
            cell = cell.child(
                div()
                    .id(("sort-indicator", index))
                    .test_support()
                    .flex_none()
                    .text_color(palette.accent)
                    .child(glyph.to_owned()),
            );
        }
        cell = match column.width {
            ColumnWidth::Flex => cell.flex_1().min_w(px(0.0)),
            ColumnWidth::Fixed(width) => cell.flex_none().w(px(width)),
        };
        if index + 1 < columns.len() {
            cell = cell.border_r_1().border_color(palette.line);
        }
        header = header.child(cell);
    }

    let region = with_ui_font(
        div()
            .flex_1()
            .w_full()
            .min_h_0()
            .flex()
            .flex_col()
            .bg(palette.canvas),
        fonts,
    )
    .id(LIST_REGION_ID)
    .test_support()
    .child(header)
    .child(
        div()
            .id(LIST_BODY_ID)
            .test_support()
            .flex_1()
            .w_full()
            .min_h_0()
            .relative()
            .bg(palette.canvas)
            .child(body)
            .children(overlay),
    );
    region.into_any_element()
}

/// Renders a centered state message filling the list body (empty, loading, error).
pub fn render_list_message(
    palette: &Palette,
    fonts: &Fonts,
    message: &str,
    detail: Option<&str>,
) -> AnyElement {
    let mut content = div()
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .gap(px(6.0))
        .w_full()
        .h_full()
        .text_size(px(palette.fs_sm))
        .line_height(px(palette.lh_sm))
        .text_color(palette.fg_muted)
        .child(message.to_owned());
    if let Some(detail) = detail {
        content = content.child(
            div()
                .text_size(px(palette.fs_xs))
                .line_height(px(palette.lh_xs))
                .text_color(palette.fg_faint)
                .child(detail.to_owned()),
        );
    }
    with_ui_font(div().size_full(), fonts)
        .child(content)
        .into_any_element()
}

/// Renders the status bar: a surface-1 strip with the localized item count
/// and optional trailing slots — the operations-in-progress button the card
/// group contributes while a transfer runs, and the operation-summary slot
/// (WND-133) that toggles the result panel.
pub fn render_status_bar(
    palette: &Palette,
    fonts: &Fonts,
    text: &str,
    ops_slot: Option<AnyElement>,
    summary_slot: Option<AnyElement>,
) -> AnyElement {
    let region = with_ui_font(
        div()
            .h(px(palette.status_h))
            .w_full()
            .flex_shrink_0()
            .flex()
            .items_center()
            .gap(px(16.0))
            .px(px(BAR_PAD_X))
            .bg(palette.surface_1)
            .border_t_1()
            .border_color(palette.line)
            .text_size(px(palette.fs_xs))
            .line_height(px(palette.lh_xs))
            .text_color(palette.fg_faint),
        fonts,
    )
    .id(STATUS_BAR_ID)
    .test_support()
    .child(
        div()
            .flex()
            .items_center()
            .whitespace_nowrap()
            .child(text.to_owned()),
    )
    .child(div().flex_1().min_w(px(0.0)))
    .children(ops_slot)
    .children(summary_slot);
    region.into_any_element()
}

/// Handler the bubble's continue-edit action invokes.
pub type EditContinueHandler = std::rc::Rc<dyn Fn(&ClickEvent, &mut Window, &mut App)>;

/// Maximum width of the inline-edit rejection bubble in logical pixels.
pub const EDIT_BUBBLE_MAX_W: f32 = 360.0;
/// Estimated single-line height of the inline-edit rejection bubble.
pub const EDIT_BUBBLE_H: f32 = 28.0;
/// Left offset of the rejection bubble, aligned with the name column text.
pub const EDIT_BUBBLE_LEFT_X: f32 = 44.0;

/// Renders the non-interactive inline-edit rejection bubble anchored inside
/// the list body: the redacted reason of the last inline edit with a danger
/// marker, and — after a blur failure — the non-modal continue-edit action
/// that restores the stashed draft. The bubble takes no layout space, does
/// not join the Tab sequence, keeps its accessible label complete, and
/// truncates its visible text with an ellipsis.
#[allow(clippy::too_many_arguments)]
pub fn render_edit_bubble(
    palette: &Palette,
    fonts: &Fonts,
    message: String,
    continue_label: Option<String>,
    on_continue: Option<EditContinueHandler>,
    top: f32,
    left: f32,
) -> AnyElement {
    let mut bubble = with_ui_font(
        div()
            .absolute()
            .top(px(top))
            .left(px(left))
            .max_w(px(EDIT_BUBBLE_MAX_W))
            .flex()
            .items_center()
            .gap(px(6.0))
            .px(px(10.0))
            .py(px(5.0))
            .bg(palette.surface_2)
            .border_1()
            .border_color(palette.line)
            .rounded(px(palette.radius_ctl / 2.0))
            .text_size(px(palette.fs_sm))
            .line_height(px(palette.lh_sm))
            .text_color(palette.fg),
        fonts,
    )
    .id(EDIT_BUBBLE_ID)
    .test_support()
    .aria_label(message.clone())
    .child(
        div()
            .size(px(6.0))
            .flex_none()
            .rounded_full()
            .bg(palette.danger),
    )
    .child(
        div()
            .min_w(px(0.0))
            .overflow_hidden()
            .whitespace_nowrap()
            .text_ellipsis()
            .child(message),
    );
    if let (Some(label), Some(on_continue)) = (continue_label, on_continue) {
        bubble = bubble.child(
            div()
                .id(EDIT_CONTINUE_ID)
                .test_support()
                .flex_none()
                .cursor_pointer()
                .px(px(8.0))
                .py(px(2.0))
                .rounded(px(palette.radius_ctl / 2.0))
                .border_1()
                .border_color(palette.line_strong)
                .text_color(palette.accent)
                .aria_label(label.clone())
                .child(label)
                .on_click(move |event, window, cx| on_continue(event, window, cx)),
        );
    }
    bubble.into_any_element()
}
