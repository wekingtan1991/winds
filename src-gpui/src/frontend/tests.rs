//! Headless interaction test proving the gpui-kit test harness on Windows.

use gpui_kit::base::Root;
use gpui_kit::component::{
    button::Button,
    input::{Input, InputState},
};
use gpui_kit::test::{TestSupportExt, TestWindowExt};
use gpui_kit::{
    AppContext, Context, Entity, Render, TestAppContext, Window, div, prelude::*, px, size,
};

struct CommitField {
    draft: Entity<InputState>,
    committed: Option<String>,
    commits: usize,
}

impl CommitField {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        Self {
            draft: cx.new(|cx| InputState::new(window, cx)),
            committed: None,
            commits: 0,
        }
    }
}

impl Render for CommitField {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .size_full()
            .flex()
            .flex_col()
            .gap_2()
            .p_4()
            .child(
                Input::new(&self.draft)
                    .id("rename-input")
                    .aria_label("Rename target"),
            )
            .child(
                Button::new("commit")
                    .label("Commit")
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.committed = Some(this.draft.read(cx).value().to_string());
                        this.commits += 1;
                        cx.notify();
                    })),
            )
            .child(
                div()
                    .id("commit-status")
                    .test_support()
                    .child(self.committed.clone().unwrap_or_default()),
            )
    }
}

#[gpui_kit::test]
fn headless_click_input_and_element_id_assertions_work(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let mut content = None;
    let build = |window: &mut Window, cx: &mut Context<Root>| {
        let view = cx.new(|cx| CommitField::new(window, cx));
        content = Some(view.clone());
        Root::new(view, window, cx)
    };
    let window = cx.open_window(size(px(480.0), px(320.0)), build);
    let view = content.expect("the window builder ran");

    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);

        // ElementId lookup finds the input with real bounds before any interaction.
        let input = window.find("rename-input");
        assert!(input.visible());
        assert!(input.bounds().size.width > px(0.0));
        assert_eq!(input.focused(), Some(false));

        // A real click through hit testing focuses the input.
        window.click("rename-input", cx);
        assert_eq!(window.find("rename-input").focused(), Some(true));

        // Typed text reaches the focused input and is observable through both
        // the accessibility snapshot and the owning entity.
        window.input("季度报表", cx);
        assert_eq!(window.find("rename-input").value(), Some("季度报表"));
        assert_eq!(view.read(cx).draft.read(cx).value(), "季度报表");

        // Clicking the button runs the owner callback with the typed value.
        window.click("commit", cx);
        assert_eq!(view.read(cx).commits, 1);
        assert_eq!(view.read(cx).committed.as_deref(), Some("季度报表"));

        // The updated element is still addressable by ElementId after the rerender.
        let status = window.find("commit-status");
        assert!(status.visible());
        assert!(status.bounds().size.width > px(0.0));
    })
    .unwrap();
}
