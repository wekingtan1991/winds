//! Headless operation-summary notice tests (WND-133): the notice opens with
//! focus on the details action, every dismiss path (Escape, backdrop, close
//! button) records the same `Close` decision, and `ViewDetails` reports
//! exactly once.

use std::cell::Cell;
use std::rc::Rc;

use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{AppContext as _, TestAppContext, Window};

use super::super::test_control::execute_action;
use super::super::test_control::input::{TestAction, TestButton};
use super::confirm_tests::{Fixture, setup};
use super::{ClosedHandler, NoticeDecisionHandler, NoticeTexts, open_summary_notice};

struct Recorder {
    decisions: Rc<Cell<Option<&'static str>>>,
    closed: Rc<Cell<usize>>,
}

impl Recorder {
    fn new() -> Self {
        Self {
            decisions: Rc::new(Cell::new(None)),
            closed: Rc::new(Cell::new(0)),
        }
    }

    fn open(&self, cx: &mut TestAppContext, fixture: &Fixture) {
        let on_decision: NoticeDecisionHandler = {
            let decisions = Rc::clone(&self.decisions);
            Rc::new(move |decision, _| decisions.set(Some(decision.probe_key())))
        };
        let on_closed: ClosedHandler = {
            let closed = Rc::clone(&self.closed);
            Rc::new(move |_, _| closed.set(closed.get() + 1))
        };
        cx.update_window(fixture.window.into(), |_, window: &mut Window, cx| {
            open_summary_notice(
                NoticeTexts {
                    title: "操作未完成".to_owned(),
                    count_line: "0 个项目完成".to_owned(),
                    reasons: vec!["目标位置不可用".to_owned()],
                    view_details: "查看详情".to_owned(),
                    close: "关闭".to_owned(),
                },
                cx.focus_handle(),
                on_decision,
                on_closed,
                window,
                cx,
            );
            window.render_frame(cx);
        })
        .unwrap();
        fixture.settle(cx);
    }
}

#[gpui_kit::test]
fn notice_opens_with_focus_on_the_details_action(cx: &mut TestAppContext) {
    let fixture = setup(cx, &["a.txt", "b.txt"]);
    let recorder = Recorder::new();
    recorder.open(cx, &fixture);

    fixture.render(cx);
    cx.update_window(fixture.window.into(), |_, window, _| {
        assert_eq!(
            window.find("notice-view").focused(),
            Some(true),
            "initial focus rests on the details action"
        );
        assert!(window.find("notice-close").visible());
        assert!(window.find("notice-count").visible());
        assert!(window.find(("notice-reason", 0usize)).visible());
    })
    .unwrap();
    assert!(
        recorder.decisions.get().is_none(),
        "no decision before the user acts"
    );
}

#[gpui_kit::test]
fn the_details_button_reports_view_details_once(cx: &mut TestAppContext) {
    let fixture = setup(cx, &["a.txt", "b.txt"]);
    let recorder = Recorder::new();
    recorder.open(cx, &fixture);

    fixture.click_center(cx, "notice-view");
    fixture.settle(cx);
    assert_eq!(recorder.decisions.get(), Some("viewDetails"));
    assert_eq!(
        recorder.closed.get(),
        1,
        "the notice leaves the screen exactly once"
    );
}

#[gpui_kit::test]
fn escape_backdrop_and_close_are_the_same_close(cx: &mut TestAppContext) {
    let fixture = setup(cx, &["a.txt", "b.txt"]);

    // Escape.
    let recorder = Recorder::new();
    recorder.open(cx, &fixture);
    fixture.press(cx, "escape");
    fixture.settle(cx);
    assert_eq!(recorder.decisions.get(), Some("close"));

    // The header close button.
    let recorder = Recorder::new();
    recorder.open(cx, &fixture);
    fixture.click_center(cx, "close");
    fixture.settle(cx);
    assert_eq!(recorder.decisions.get(), Some("close"));

    // The backdrop.
    let recorder = Recorder::new();
    recorder.open(cx, &fixture);
    cx.update_window(fixture.window.into(), |_, window, cx| {
        window.render_frame(cx);
        let action = TestAction::Click {
            x: 40.0,
            y: 840.0,
            button: TestButton::Left,
            count: 1,
            modifiers: Default::default(),
        };
        execute_action(window, cx, &action).expect("the backdrop click dispatches");
        window.render_frame(cx);
    })
    .unwrap();
    fixture.settle(cx);
    assert_eq!(
        recorder.decisions.get(),
        Some("close"),
        "the backdrop records the same informational close"
    );
}
