//! Headless overwrite-conflict dialog tests (WND-142): the dialog opens on
//! a sample conflict with the comparison cards and the right initial focus,
//! every button resolves its own intent, the apply-to-all box travels with
//! the resolution, Escape, the backdrop and the close button are the same
//! safe cancel, and the modal keeps background keys and Tab inside.

use gpui_kit::test::{TestQueryExt, TestWindowExt};
use gpui_kit::{AppContext, TestAppContext};

use super::super::pages::conflict_sample;
use super::super::test_control::execute_action;
use super::super::test_control::input::{TestAction, TestButton};
use super::confirm_tests::{Fixture, setup};

/// Opens the conflict dialog on the fixed sample conflict.
fn open(cx: &mut TestAppContext, fixture: &Fixture, undoable: bool, batch: bool) {
    cx.update_window(fixture.window.into(), |_, window, cx| {
        let sample = conflict_sample(undoable);
        fixture.view.update(cx, |page, cx| {
            page.open_conflict_dialog(&sample, batch, window, cx)
        });
        window.render_frame(cx);
    })
    .unwrap();
    fixture.settle(cx);
}

fn conflict_state(cx: &mut TestAppContext, fixture: &Fixture) -> serde_json::Value {
    fixture.probe(cx)["conflict"].clone()
}

fn labels(cx: &mut TestAppContext, fixture: &Fixture) -> (String, String) {
    let state = conflict_state(cx, fixture);
    (
        state["replaceLabel"]
            .as_str()
            .expect("replace label")
            .to_owned(),
        state["cancelLabel"]
            .as_str()
            .expect("cancel label")
            .to_owned(),
    )
}

#[gpui_kit::test]
fn undoable_conflict_opens_with_both_cards_and_focus_on_replace(cx: &mut TestAppContext) {
    let fixture = setup(cx, &["a.txt", "b.txt"]);
    open(cx, &fixture, true, false);

    let state = conflict_state(cx, &fixture);
    assert_eq!(state["open"], true);
    assert_eq!(state["name"], "报告.txt");
    assert_eq!(state["undoable"], true);
    assert_eq!(state["batch"], false);
    // The sample's incoming entry is newer and larger; badges derive from
    // the pure comparison, one per dimension.
    assert_eq!(state["targetBadges"], serde_json::json!([]));
    assert_eq!(
        state["incomingBadges"],
        serde_json::json!(["newer", "larger"])
    );
    assert_eq!(
        labels(cx, &fixture),
        ("替换目标项目".to_owned(), "取消".to_owned())
    );
    assert!(
        state["decision"].is_null(),
        "no decision before the user acts"
    );

    // Initial focus rests on replace for an undoable overwrite, and both
    // comparison cards plus all four actions are on screen.
    fixture.render(cx);
    cx.update_window(fixture.window.into(), |_, window, _| {
        assert_eq!(
            window.find("conflict-replace").focused(),
            Some(true),
            "focus rests on replace for an undoable overwrite"
        );
        for id in [
            "conflict-card-target",
            "conflict-card-incoming",
            "conflict-cancel",
            "conflict-skip",
            "conflict-keep-both",
            "conflict-replace",
            "conflict-replace-hint",
        ] {
            assert!(window.find(id).visible(), "{id} is visible");
        }
    })
    .unwrap();
}

#[gpui_kit::test]
fn every_button_resolves_its_own_intent(cx: &mut TestAppContext) {
    let fixture = setup(cx, &["a.txt"]);
    fixture.click_row(cx, 0);
    for (button, expected) in [
        ("conflict-skip", "skip"),
        ("conflict-keep-both", "keep_both"),
        ("conflict-replace", "replace"),
        ("conflict-cancel", "cancel"),
    ] {
        let selected_before = fixture.probe(cx)["selection"]["rows"].clone();
        open(cx, &fixture, true, false);
        fixture.click_center(cx, button);
        fixture.settle(cx);

        let state = conflict_state(cx, &fixture);
        assert_eq!(state["open"], false, "{button} closes the dialog");
        assert_eq!(state["lastDecision"], expected);
        // Resolving only records the intent: the page behind the dialog is
        // untouched and still lists the entry.
        let probe = fixture.probe(cx);
        assert_eq!(probe["selection"]["rows"], selected_before);
        assert!(
            probe["listWindow"]["names"]
                .as_array()
                .expect("names is an array")
                .contains(&serde_json::json!("a.txt"))
        );
    }
}

#[gpui_kit::test]
fn the_apply_to_all_box_travels_with_the_resolution(cx: &mut TestAppContext) {
    let fixture = setup(cx, &["a.txt"]);
    open(cx, &fixture, true, true);

    // The checkbox is addressed by its label: the component owns its id.
    cx.update_window(fixture.window.into(), |_, window, cx| {
        window.render_frame(cx);
        let center = window
            .find_by_label("对后续所有冲突执行相同操作")
            .bounds()
            .center();
        let action = TestAction::Click {
            x: f32::from(center.x),
            y: f32::from(center.y),
            button: TestButton::Left,
            count: 1,
            modifiers: Default::default(),
        };
        execute_action(window, cx, &action).expect("the checkbox toggles");
        window.render_frame(cx);
    })
    .unwrap();
    fixture.click_center(cx, "conflict-replace");
    fixture.settle(cx);

    assert_eq!(conflict_state(cx, &fixture)["lastDecision"], "replace+all");
}

#[gpui_kit::test]
fn irreversible_batch_conflict_uses_the_danger_labels_and_focuses_cancel(cx: &mut TestAppContext) {
    let fixture = setup(cx, &["a.txt"]);
    open(cx, &fixture, false, true);

    let state = conflict_state(cx, &fixture);
    assert_eq!(state["undoable"], false);
    assert_eq!(state["batch"], true);
    assert_eq!(
        labels(cx, &fixture),
        ("永久覆盖".to_owned(), "取消后续任务".to_owned())
    );
    fixture.render(cx);
    cx.update_window(fixture.window.into(), |_, window, _| {
        assert_eq!(
            window.find("conflict-cancel").focused(),
            Some(true),
            "an irreversible overwrite forces focus onto cancel"
        );
        assert!(window.find("conflict-cancel-hint").visible());
        assert!(window.find("conflict-replace-hint").visible());
    })
    .unwrap();

    // Escape is the same safe cancel as the cancel button.
    fixture.press(cx, "escape");
    fixture.settle(cx);
    let state = conflict_state(cx, &fixture);
    assert_eq!(state["open"], false);
    assert_eq!(state["lastDecision"], "cancel");
}

#[gpui_kit::test]
fn backdrop_click_is_a_safe_cancel(cx: &mut TestAppContext) {
    let fixture = setup(cx, &["a.txt"]);
    open(cx, &fixture, true, false);

    // The backdrop closes the dialog; a press far outside the 560px modal
    // lands on it and records the same safe cancel as Escape.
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
    let state = conflict_state(cx, &fixture);
    assert_eq!(state["open"], false);
    assert_eq!(state["lastDecision"], "cancel");
}

#[gpui_kit::test]
fn close_button_is_a_safe_cancel(cx: &mut TestAppContext) {
    let fixture = setup(cx, &["a.txt"]);
    open(cx, &fixture, true, false);

    // The header close button is the third cancel path: close, cancel, and
    // focus back on the page.
    fixture.click_center(cx, "close");
    fixture.settle(cx);
    let state = conflict_state(cx, &fixture);
    assert_eq!(state["open"], false);
    assert_eq!(state["lastDecision"], "cancel");
}

#[gpui_kit::test]
fn the_modal_keeps_background_keys_out_and_tab_inside(cx: &mut TestAppContext) {
    let fixture = setup(cx, &["a.txt", "b.txt", "c.txt"]);
    fixture.click_row(cx, 0);
    let selected_before = fixture.probe(cx)["selection"]["rows"].clone();
    open(cx, &fixture, true, false);

    fixture.press(cx, "ctrl+a");
    assert_eq!(
        fixture.probe(cx)["selection"]["rows"],
        selected_before,
        "select-all does not reach the list under the mask"
    );
    fixture.press(cx, "down");
    assert_eq!(
        fixture.probe(cx)["selection"]["rows"],
        selected_before,
        "arrow keys do not move the list selection under the mask"
    );

    // Tab cycles inside the dialog only: after leaving replace the focus
    // still rests on one of the dialog's controls (header close, the
    // apply-to-all box or a footer button).
    let inside = [
        "conflict-cancel",
        "conflict-skip",
        "conflict-keep-both",
        "conflict-replace",
        "conflict-apply-all",
        "close",
    ];
    fixture.press(cx, "tab");
    fixture.render(cx);
    cx.update_window(fixture.window.into(), |_, window, _| {
        assert_ne!(
            window.find("conflict-replace").focused(),
            Some(true),
            "tab moved focus away from replace"
        );
        assert!(
            inside.iter().any(|id| window
                .try_find(*id)
                .is_some_and(|c| c.focused() == Some(true))),
            "focus stays inside the dialog"
        );
    })
    .unwrap();
    fixture.press(cx, "tab");
    fixture.press(cx, "tab");
    fixture.render(cx);
    cx.update_window(fixture.window.into(), |_, window, _| {
        assert!(
            inside.iter().any(|id| window
                .try_find(*id)
                .is_some_and(|c| c.focused() == Some(true))),
            "tab keeps cycling inside the dialog"
        );
    })
    .unwrap();
}
