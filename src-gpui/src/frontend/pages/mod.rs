//! Page views: the product window root page composing the single-pane skeleton.

use std::rc::Rc;

use gpui_kit::{
    AnyElement, Context, IntoElement, Render, UniformListScrollHandle, Window, div, prelude::*,
};
use winds_app::ports::directory::DirectoryPort;
use winds_app::usecases::directory_navigation::{DirectoryNavigation, PageLoad};
use winds_core::contract::{DirTarget, FilterIntent, PageRequest};
use winds_core::diagnostics::{MessageKey, UserFacingError};
use winds_view_logic::window::{LIST_PAGE_SIZE, PageRange, PageWindow, visible_rows};

use super::i18n::Catalogs;
use super::regions::{self, BreadcrumbSegment, ColumnHeader, LIST_CHROME_H};
use super::tables::{self, ListTypeLabels};
use super::theme::{Fonts, Palette};

/// Root view of the product window: address/breadcrumb region, paged list region and status bar.
pub struct ProductPage<P: DirectoryPort> {
    palette: Palette,
    fonts: Fonts,
    catalogs: Catalogs,
    breadcrumbs: Vec<BreadcrumbSegment>,
    breadcrumb_separator: String,
    columns: Vec<ColumnHeader>,
    type_labels: ListTypeLabels,
    navigation: Rc<DirectoryNavigation<P>>,
    target: DirTarget,
    scroll: UniformListScrollHandle,
    window: Rc<PageWindow>,
    pending: Option<PageRange>,
    loaded_once: bool,
    failed: Option<MessageKey>,
    failed_range: Option<PageRange>,
}

impl<P: DirectoryPort + 'static> ProductPage<P> {
    /// Builds the single pane from loaded theme, fonts, locale catalogs and the
    /// paged directory navigation use case.
    pub fn new(
        palette: Palette,
        fonts: Fonts,
        catalogs: &Catalogs,
        navigation: Rc<DirectoryNavigation<P>>,
        target: DirTarget,
    ) -> Self {
        let breadcrumbs = vec![BreadcrumbSegment {
            label: catalogs.resolve("nav.this_pc", &[]),
        }];
        let breadcrumb_separator = catalogs.resolve("breadcrumb.separator", &[]);
        let columns = regions::default_columns(catalogs);
        let type_labels = ListTypeLabels::from_catalogs(catalogs);
        Self {
            palette,
            fonts,
            catalogs: catalogs.clone(),
            breadcrumbs,
            breadcrumb_separator,
            columns,
            type_labels,
            navigation,
            target,
            scroll: UniformListScrollHandle::new(),
            window: Rc::new(PageWindow::empty()),
            pending: None,
            loaded_once: false,
            failed: None,
            failed_range: None,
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
            "status": self.status_text(),
        })
    }

    /// Snapshot of the loaded page window used by host tests.
    #[cfg(test)]
    pub(crate) fn loaded_window_for_test(&self) -> (Option<usize>, usize, usize) {
        (
            self.window.snapshot().map(|snapshot| snapshot.0 as usize),
            self.window.start(),
            self.window.end(),
        )
    }

    /// Moves the virtual list scroll offset without dispatching a wheel event.
    #[cfg(test)]
    pub(crate) fn scroll_to_for_test(&self, scroll_y: f32) {
        let handle = &self.scroll.0.borrow().base_handle;
        handle.set_offset(gpui_kit::point(gpui_kit::px(0.0), gpui_kit::px(-scroll_y)));
    }

    fn status_text(&self) -> String {
        self.catalogs.resolve(
            "status.item_count",
            &[("count", &self.window.total().to_string())],
        )
    }

    /// Issues the initial page request or the next page for the scrolled range.
    fn ensure_page(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.pending.is_some() {
            return;
        }
        if !self.loaded_once {
            if self.failed.is_none() {
                self.request_page(
                    PageRange {
                        start: 0,
                        page_size: LIST_PAGE_SIZE,
                    },
                    cx,
                );
            }
            return;
        }
        let total = self.window.total();
        if total == 0 {
            return;
        }
        let viewport_height = f32::from(window.viewport_size().height);
        let list_height = (viewport_height - LIST_CHROME_H).max(0.0);
        let scroll_y = -f32::from(self.scroll.0.borrow().base_handle.offset().y);
        let visible = visible_rows(scroll_y, list_height, self.palette.row_h, total);
        let Some(range) = self.window.request_for_visible(visible, LIST_PAGE_SIZE) else {
            return;
        };
        if self.failed.is_some() && self.failed_range == Some(range) {
            return;
        }
        self.failed = None;
        self.failed_range = None;
        self.request_page(range, cx);
    }

    fn request_page(&mut self, range: PageRange, cx: &mut Context<Self>) {
        let request = PageRequest {
            target: self.target.clone(),
            start: range.start as u64,
            page_size: range.page_size,
            snapshot: self.window.snapshot(),
            sort: None,
            filter: FilterIntent::None,
        };
        self.pending = Some(range);
        let navigation = Rc::clone(&self.navigation);
        cx.spawn(async move |this, cx| {
            let result = navigation.load_page(request).await;
            let _ = this.update(cx, |page, cx| {
                page.finish_page_load(range, result, cx);
                cx.notify();
            });
        })
        .detach();
    }

    fn finish_page_load(
        &mut self,
        range: PageRange,
        result: Result<PageLoad, winds_app::ports::directory::DirectoryError>,
        cx: &mut Context<Self>,
    ) {
        self.pending = None;
        match result {
            Ok(PageLoad::Page(page)) => {
                let mut window = PageWindow::empty();
                let valid = window.apply(&page);
                self.window = Rc::new(window);
                self.loaded_once = true;
                self.failed = None;
                self.failed_range = None;
                if !valid {
                    self.request_page(
                        PageRange {
                            start: 0,
                            page_size: LIST_PAGE_SIZE,
                        },
                        cx,
                    );
                }
            }
            Ok(PageLoad::Cancelled) => {}
            Err(error) => {
                self.failed = Some(error.user_summary().key());
                self.failed_range = Some(range);
            }
        }
    }

    fn render_body(&self) -> AnyElement {
        if let Some(key) = self.failed {
            let message = self.catalogs.resolve(key.as_str(), &[]);
            return regions::render_list_message(&self.palette, &self.fonts, &message, None);
        }
        if !self.loaded_once || (self.window.total() == 0 && self.pending.is_some()) {
            let message = self.catalogs.resolve("list.loading", &[]);
            return regions::render_list_message(&self.palette, &self.fonts, &message, None);
        }
        if self.window.total() == 0 {
            let message = self.catalogs.resolve("list.empty", &[]);
            return regions::render_list_message(&self.palette, &self.fonts, &message, None);
        }
        tables::render_virtual_list(
            Rc::clone(&self.window),
            &self.scroll,
            &self.palette,
            &self.fonts,
            &self.type_labels,
        )
    }
}

impl<P: DirectoryPort + 'static> Render for ProductPage<P> {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.ensure_page(window, cx);
        let body = self.render_body();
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
                body,
            ))
            .child(regions::render_status_bar(
                &self.palette,
                &self.fonts,
                &self.status_text(),
            ))
    }
}
