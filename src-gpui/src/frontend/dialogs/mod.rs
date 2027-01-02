//! Dialog views (WND-138): the permanent-delete strong confirm gate.
//!
//! Irreversible deletion opens a modal strong confirm built on the component
//! library's `Dialog`, opened through the window root plugin the product
//! window mounts at start-up. The gate only decides allow/deny: it never
//! performs a deletion, and cancel paths (cancel button, Escape, close
//! button) all record the same safe deny. Actual deletion wiring and the
//! medium capability that chooses it land with their consuming tickets.
//! The overwrite-conflict decision dialog lives in [`conflict`] (WND-142).
//!
//! Design rules come from `docs/design/file-operations-ui.md`: 440px width,
//! title names the irreversible action, the body explains the medium keeps
//! no recycle bin, the preview lists the first three entry names with a
//! remaining count, the danger button label carries the count, initial
//! keyboard focus sits on cancel, the backdrop does not close the dialog,
//! and the entrance uses the theme's plain fade.
//!
//! The operation-summary notice (WND-133) is the informational counterpart:
//! it reports a zero-success or wholesale failed run, focuses its details
//! action, and lets the backdrop and Escape close it like the close button.

pub mod conflict;

pub use conflict::{ConflictChoice, ConflictDialogModel, ConflictResolution};

use std::cell::Cell;
use std::rc::Rc;

use gpui::{
    App, FocusHandle, IntoElement, ParentElement as _, SharedString, Styled as _, Window, div,
    prelude::*, px,
};
use gpui_kit::TestSupportExt as _;
use gpui_kit::component::WindowExt as _;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::dialog::{DialogEntrance, DialogFooter, DialogId};

/// Width of the strong-confirm dialog in logical pixels (design baseline).
const CONFIRM_WIDTH: f32 = 440.0;

/// What the user decided inside the strong-confirm gate.
///
/// The probe key is locale-independent so tests and probe steps assert
/// decisions without knowing the UI language.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConfirmDecision {
    /// The user pressed the solid danger button; the caller may proceed.
    Allow,
    /// A cancel path: cancel button, Escape or the close button.
    Deny,
}

impl ConfirmDecision {
    /// Stable probe key of the decision.
    pub fn probe_key(self) -> &'static str {
        match self {
            Self::Allow => "allow",
            Self::Deny => "deny",
        }
    }
}

/// Everything the strong-confirm dialog renders, resolved by the caller so
/// this module stays free of locale concerns.
pub struct PermanentDeleteTexts {
    /// Dialog title naming the irreversible action.
    pub title: String,
    /// Body explaining the medium keeps no recycle bin.
    pub description: String,
    /// Label of the safe cancel button.
    pub cancel: String,
    /// Label of the solid danger button; carries the entry count.
    pub danger: String,
    /// Tail line listing the remaining entries; absent when all names fit
    /// into the preview.
    pub more: Option<String>,
}

/// Called once with the decision, before the dialog closes.
pub type DecisionHandler = Rc<dyn Fn(ConfirmDecision, &mut App)>;

/// Called when the dialog leaves the screen, on every close path.
pub type ClosedHandler = Rc<dyn Fn(&mut Window, &mut App)>;

/// Opens the permanent-delete strong confirm on the window's dialog layer.
///
/// `cancel_focus` is the focus handle of the cancel button; the builder
/// focuses it exactly once on the first render, so library rebuilds of the
/// dialog layer never steal focus back. The returned [`DialogId`] lets the
/// caller correlate later callbacks with this opening.
pub fn open_permanent_delete_confirm(
    texts: PermanentDeleteTexts,
    preview: Vec<String>,
    cancel_focus: FocusHandle,
    on_decision: DecisionHandler,
    on_closed: ClosedHandler,
    window: &mut Window,
    cx: &mut App,
) -> DialogId {
    let initial_focus = Rc::new(Cell::new(true));
    let title = SharedString::from(texts.title);
    let description = SharedString::from(texts.description);
    let cancel_label = SharedString::from(texts.cancel);
    let danger_label = SharedString::from(texts.danger);
    let more = texts.more.map(SharedString::from);
    let preview: Vec<SharedString> = preview.into_iter().map(SharedString::from).collect();
    let builder_cancel_focus = cancel_focus.clone();
    window.open_dialog(cx, move |dialog, window, cx| {
        // The initial focus lands on the safe cancel button. Only the first
        // builder run focuses it: later runs are layer rebuilds.
        if initial_focus.replace(false) {
            builder_cancel_focus.focus(window, cx);
        }
        let on_ok = Rc::clone(&on_decision);
        let on_cancel = Rc::clone(&on_decision);
        let closed_ok = Rc::clone(&on_closed);
        let closed_allow_click = Rc::clone(&on_closed);
        let closed_deny_click = Rc::clone(&on_closed);
        let allow_click = Rc::clone(&on_decision);
        let deny_click = Rc::clone(&on_decision);
        dialog
            .title(title.clone())
            .w(px(CONFIRM_WIDTH))
            .overlay_closable(false)
            .shadow_none()
            .entrance(DialogEntrance::Fade)
            .on_ok(move |_, _, cx| {
                on_ok(ConfirmDecision::Allow, cx);
                true
            })
            .on_cancel(move |_, _, cx| {
                on_cancel(ConfirmDecision::Deny, cx);
                true
            })
            .on_close(move |_, window, cx| closed_ok(window, cx))
            .footer(
                DialogFooter::new()
                    .child(
                        Button::new("confirm-cancel")
                            .label(cancel_label.clone())
                            .track_focus(&builder_cancel_focus)
                            .on_click({
                                let deny = Rc::clone(&deny_click);
                                let closed = Rc::clone(&closed_deny_click);
                                move |_, window, cx| {
                                    deny(ConfirmDecision::Deny, cx);
                                    closed(window, cx);
                                    window.close_dialog(cx);
                                }
                            }),
                    )
                    .child(
                        Button::new("confirm-danger")
                            .danger()
                            .label(danger_label.clone())
                            .on_click({
                                let allow = Rc::clone(&allow_click);
                                let closed = Rc::clone(&closed_allow_click);
                                move |_, window, cx| {
                                    allow(ConfirmDecision::Allow, cx);
                                    closed(window, cx);
                                    window.close_dialog(cx);
                                }
                            }),
                    ),
            )
            .child(confirm_body(
                description.clone(),
                preview.clone(),
                more.clone(),
            ))
    })
}

/// The dialog body: description line, preview names and the remaining count.
fn confirm_body(
    description: SharedString,
    preview: Vec<SharedString>,
    more: Option<SharedString>,
) -> impl IntoElement {
    let mut body = div()
        .id("confirm-body")
        .test_support()
        .flex()
        .flex_col()
        .gap_2()
        .child(
            div()
                .id("confirm-description")
                .test_support()
                .child(description),
        );
    for (index, name) in preview.into_iter().enumerate() {
        body = body.child(
            div()
                .id(("confirm-entry", index))
                .test_support()
                .whitespace_nowrap()
                .overflow_hidden()
                .text_ellipsis()
                .child(name),
        );
    }
    if let Some(more) = more {
        body = body.child(div().id("confirm-more").test_support().child(more));
    }
    body
}

/// What the user decided inside the operation-summary notice.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NoticeDecision {
    /// The user pressed the details button; the caller opens the summary.
    ViewDetails,
    /// A dismiss path: close button, Escape or the backdrop.
    Close,
}

impl NoticeDecision {
    /// Stable probe key of the decision.
    pub fn probe_key(self) -> &'static str {
        match self {
            Self::ViewDetails => "viewDetails",
            Self::Close => "close",
        }
    }
}

/// Everything the operation-summary notice renders, resolved by the caller
/// so this module stays free of locale concerns.
pub struct NoticeTexts {
    /// Dialog title naming the failed run.
    pub title: String,
    /// The count line above the reason summary.
    pub count_line: String,
    /// One line per distinct failure reason.
    pub reasons: Vec<String>,
    /// Label of the details button that opens the summary panel.
    pub view_details: String,
    /// Label of the plain close button.
    pub close: String,
}

/// Called once with the decision, before the notice closes.
pub type NoticeDecisionHandler = Rc<dyn Fn(NoticeDecision, &mut App)>;

/// Opens the operation-summary notice on the window's dialog layer.
///
/// Unlike the strong confirm this is informational: the backdrop and Escape
/// close it like the close button, and the initial keyboard focus sits on
/// the details button. [`NoticeDecision::Close`] covers every dismiss path.
pub fn open_summary_notice(
    texts: NoticeTexts,
    view_focus: FocusHandle,
    on_decision: NoticeDecisionHandler,
    on_closed: ClosedHandler,
    window: &mut Window,
    cx: &mut App,
) -> DialogId {
    let initial_focus = Rc::new(Cell::new(true));
    let title = SharedString::from(texts.title);
    let count_line = SharedString::from(texts.count_line);
    let reasons: Vec<SharedString> = texts.reasons.into_iter().map(SharedString::from).collect();
    let view_label = SharedString::from(texts.view_details);
    let close_label = SharedString::from(texts.close);
    let builder_view_focus = view_focus.clone();
    window.open_dialog(cx, move |dialog, window, cx| {
        if initial_focus.replace(false) {
            builder_view_focus.focus(window, cx);
        }
        let on_ok = Rc::clone(&on_decision);
        let on_cancel = Rc::clone(&on_decision);
        let closed = Rc::clone(&on_closed);
        let closed_view = Rc::clone(&on_closed);
        let closed_close = Rc::clone(&on_closed);
        let view_click = Rc::clone(&on_decision);
        let close_click = Rc::clone(&on_decision);
        dialog
            .title(title.clone())
            .w(px(CONFIRM_WIDTH))
            .shadow_none()
            .entrance(DialogEntrance::Fade)
            .on_ok(move |_, _, cx| {
                on_ok(NoticeDecision::ViewDetails, cx);
                true
            })
            .on_cancel(move |_, _, cx| {
                on_cancel(NoticeDecision::Close, cx);
                true
            })
            .on_close(move |_, window, cx| closed(window, cx))
            .footer(
                DialogFooter::new()
                    .child(
                        Button::new("notice-view")
                            .label(view_label.clone())
                            .primary()
                            .track_focus(&builder_view_focus)
                            .on_click({
                                let view = Rc::clone(&view_click);
                                let closed = Rc::clone(&closed_view);
                                move |_, window, cx| {
                                    view(NoticeDecision::ViewDetails, cx);
                                    closed(window, cx);
                                    window.close_dialog(cx);
                                }
                            }),
                    )
                    .child(
                        Button::new("notice-close")
                            .label(close_label.clone())
                            .on_click({
                                let close = Rc::clone(&close_click);
                                let closed = Rc::clone(&closed_close);
                                move |_, window, cx| {
                                    close(NoticeDecision::Close, cx);
                                    closed(window, cx);
                                    window.close_dialog(cx);
                                }
                            }),
                    ),
            )
            .child(notice_body(count_line.clone(), reasons.clone()))
    })
}

/// The notice body: the count line and one line per reason.
fn notice_body(count_line: SharedString, reasons: Vec<SharedString>) -> impl IntoElement {
    let mut body = div()
        .id("notice-body")
        .test_support()
        .flex()
        .flex_col()
        .gap_2()
        .child(div().id("notice-count").test_support().child(count_line));
    for (index, reason) in reasons.into_iter().enumerate() {
        body = body.child(
            div()
                .id(("notice-reason", index))
                .test_support()
                .whitespace_nowrap()
                .overflow_hidden()
                .text_ellipsis()
                .child(reason),
        );
    }
    body
}

#[cfg(test)]
mod confirm_tests;
#[cfg(test)]
mod conflict_tests;
#[cfg(test)]
mod notice_tests;
