//! Headless interaction test proving the gpui-kit test harness on Windows.

use gpui_kit::base::Root;
use gpui_kit::component::{
    button::Button,
    input::{Input, InputState},
};
use gpui_kit::test::{TestSupportExt, TestWindowExt};
use gpui_kit::{
    AppContext, Context, Entity, Pixels, Render, TestAppContext, Window, div, prelude::*, px, size,
};

use crate::frontend::i18n::{Catalogs, SOURCE_LOCALE};
use crate::frontend::pages::ProductPage;
use crate::frontend::test_control::execute_action;
use crate::frontend::test_control::input::parse_actions;
use crate::frontend::theme::{Fonts, load_palette};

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

#[gpui_kit::test]
fn simulated_input_actions_drive_the_window_through_its_own_input_pipeline(
    cx: &mut TestAppContext,
) {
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
        let input = window.find("rename-input").bounds().center();
        let button = window.find("commit").bounds().center();
        let script = format!(
            r#"{{
                "version": 1,
                "actions": [
                    {{"action": "move", "x": 10, "y": 10}},
                    {{"action": "drag", "from": [10, 10], "to": [40, 40], "steps": 3}},
                    {{"action": "scroll", "x": 10, "y": 10, "dx": 0, "dy": -1, "unit": "line"}},
                    {{"action": "click", "x": {}, "y": {}}},
                    {{"action": "type", "text": "季度报表x"}},
                    {{"action": "key", "key": "backspace"}},
                    {{"action": "click", "x": {}, "y": {}}}
                ]
            }}"#,
            f32::from(input.x),
            f32::from(input.y),
            f32::from(button.x),
            f32::from(button.y)
        );
        let actions = parse_actions(&script).expect("the action script parses");
        for action in &actions {
            execute_action(window, cx, action).expect("the action dispatches");
            window.render_frame(cx);
        }

        assert_eq!(view.read(cx).commits, 1);
        assert_eq!(view.read(cx).committed.as_deref(), Some("季度报表"));
    })
    .unwrap();
}

fn assert_close(actual: Pixels, expected: f32) {
    let value = f32::from(actual);
    assert!(
        (value - expected).abs() <= 1.0,
        "expected {expected}px (+/-1), got {value}px"
    );
}

#[gpui_kit::test]
fn product_page_renders_the_three_region_skeleton(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let palette = load_palette().expect("theme.json should be readable from the repo");
    let catalogs = Catalogs::load(SOURCE_LOCALE).expect("locale catalogs should load");
    let fonts = Fonts::resolve(&[], &palette);
    let mut page = None;
    let build = |window: &mut Window, cx: &mut Context<Root>| {
        let view = cx.new(|_| ProductPage::new(palette.clone(), fonts.clone(), &catalogs));
        page = Some(view.clone());
        Root::new(view, window, cx)
    };
    let window = cx.open_window(size(px(1440.0), px(900.0)), build);
    assert!(page.is_some(), "the window builder ran");

    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);

        let address = window.find("address-region");
        assert!(address.visible());
        assert_close(address.bounds().origin.y, 0.0);
        assert_close(address.bounds().size.width, 1440.0);
        assert_close(address.bounds().size.height, 48.0);

        let breadcrumb = window.find("breadcrumb");
        assert!(breadcrumb.visible());
        let bar = window.find("address-bar");
        assert!(bar.visible());
        assert_close(bar.bounds().origin.y, 8.0);
        assert_close(bar.bounds().size.width, 1416.0);
        assert_close(bar.bounds().size.height, 32.0);

        let list = window.find("list-region");
        assert!(list.visible());
        assert_close(list.bounds().origin.y, 48.0);
        assert_close(list.bounds().size.height, 824.0);

        let header = window.find("list-header");
        assert!(header.visible());
        assert_close(header.bounds().origin.y, 48.0);
        assert_close(header.bounds().size.height, 36.0);

        let columns: Vec<_> = (0..4usize)
            .map(|index| window.find(("list-column", index)))
            .collect();
        for column in &columns {
            assert!(column.visible());
        }
        assert_close(columns[1].bounds().size.width, 150.0);
        assert_close(columns[2].bounds().size.width, 120.0);
        assert_close(columns[3].bounds().size.width, 96.0);
        let header_right =
            f32::from(header.bounds().origin.x) + f32::from(header.bounds().size.width);
        let last = columns[3].bounds();
        let last_right = f32::from(last.origin.x) + f32::from(last.size.width);
        assert!(
            last_right <= header_right + 1.0,
            "last column right {last_right}px must fit header right {header_right}px"
        );

        let body = window.find("list-body");
        assert!(body.visible());
        assert_close(body.bounds().origin.y, 84.0);
        assert_close(body.bounds().size.height, 788.0);

        let status = window.find("status-bar");
        assert!(status.visible());
        assert_close(status.bounds().origin.y, 872.0);
        assert_close(status.bounds().size.width, 1440.0);
        assert_close(status.bounds().size.height, 28.0);
    })
    .unwrap();
}
