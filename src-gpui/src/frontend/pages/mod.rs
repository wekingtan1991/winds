//! Page views: the product window root page composing the single-pane skeleton.

use gpui_kit::{Context, IntoElement, Render, Window, div, prelude::*};

use super::i18n::Catalogs;
use super::regions::{self, BreadcrumbSegment, ColumnHeader};
use super::theme::{Fonts, Palette};

/// Root view of the product window: address/breadcrumb region, list region and status bar.
pub struct ProductPage {
    palette: Palette,
    fonts: Fonts,
    breadcrumbs: Vec<BreadcrumbSegment>,
    breadcrumb_separator: String,
    columns: Vec<ColumnHeader>,
    status_text: String,
}

impl ProductPage {
    /// Builds the single-pane skeleton from loaded theme, fonts and locale catalogs.
    pub fn new(palette: Palette, fonts: Fonts, catalogs: &Catalogs) -> Self {
        let breadcrumbs = vec![BreadcrumbSegment {
            label: catalogs.resolve("nav.this_pc", &[]),
        }];
        let breadcrumb_separator = catalogs.resolve("breadcrumb.separator", &[]);
        let columns = regions::default_columns(catalogs);
        let status_text = catalogs.resolve("status.item_count", &[("count", "0")]);
        Self {
            palette,
            fonts,
            breadcrumbs,
            breadcrumb_separator,
            columns,
            status_text,
        }
    }

    /// Returns the displayed page texts as probe state assertions see them.
    pub fn probe_state(&self) -> serde_json::Value {
        serde_json::json!({
            "breadcrumbs": self
                .breadcrumbs
                .iter()
                .map(|segment| segment.label.as_str())
                .collect::<Vec<_>>(),
            "columns": self
                .columns
                .iter()
                .map(|column| column.label.as_str())
                .collect::<Vec<_>>(),
            "status": self.status_text,
        })
    }
}

impl Render for ProductPage {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .size_full()
            .flex()
            .flex_col()
            .bg(self.palette.canvas)
            .child(regions::render_address_region(
                &self.palette,
                &self.fonts,
                &self.breadcrumbs,
                &self.breadcrumb_separator,
            ))
            .child(regions::render_list_region(
                &self.palette,
                &self.fonts,
                &self.columns,
            ))
            .child(regions::render_status_bar(
                &self.palette,
                &self.fonts,
                &self.status_text,
            ))
    }
}
