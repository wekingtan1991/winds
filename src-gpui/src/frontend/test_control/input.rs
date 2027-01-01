//! In-process simulated mouse and keyboard actions for isolated product instances.
//!
//! A JSON actions file passed through `--test-actions <path>` drives an isolated
//! instance without moving the system pointer or activating the window. Events
//! are dispatched straight into the window's own input pipeline, so the desktop's
//! foreground window is never touched.

use std::path::Path;

use gpui_kit::{
    App, KeyDownEvent, KeyUpEvent, Keystroke, Modifiers, ModifiersChangedEvent, MouseButton,
    MouseDownEvent, MouseMoveEvent, MouseUpEvent, OperatingSystem, Pixels, PlatformInput, Point,
    ScrollDelta, ScrollEvent, Window, point, px,
};
use serde_json::{Map, Value};

/// Maximum number of actions accepted from one file.
const MAX_ACTIONS: usize = 1_000;
/// Maximum typed text length accepted by one action.
const MAX_TEXT_CHARS: usize = 10_000;
/// Upper bound for a single `wait` action in milliseconds.
const MAX_WAIT_MS: u64 = 60_000;
/// A mouse button used by a simulated action.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TestButton {
    /// Left mouse button.
    Left,
    /// Right mouse button.
    Right,
    /// Middle mouse button.
    Middle,
}

/// One simulated input action parsed from an actions file.
#[derive(Debug, Clone, PartialEq)]
pub enum TestAction {
    /// Moves the window-local pointer without pressing a button.
    Move {
        /// Window-local logical x coordinate.
        x: f32,
        /// Window-local logical y coordinate.
        y: f32,
    },
    /// Clicks a window-local position.
    Click {
        /// Window-local logical x coordinate.
        x: f32,
        /// Window-local logical y coordinate.
        y: f32,
        /// Mouse button to click.
        button: TestButton,
        /// Number of click repetitions.
        count: usize,
        /// Modifiers held during the click.
        modifiers: Modifiers,
    },
    /// Presses and holds a mouse button at a window-local position.
    Down {
        /// Window-local logical x coordinate.
        x: f32,
        /// Window-local logical y coordinate.
        y: f32,
        /// Mouse button to press.
        button: TestButton,
        /// Modifiers held during the press.
        modifiers: Modifiers,
    },
    /// Releases a mouse button at a window-local position.
    Up {
        /// Window-local logical x coordinate.
        x: f32,
        /// Window-local logical y coordinate.
        y: f32,
        /// Mouse button to release.
        button: TestButton,
        /// Modifiers held during the release.
        modifiers: Modifiers,
    },
    /// Drags a mouse button between two window-local positions.
    Drag {
        /// Starting window-local logical coordinate.
        from: (f32, f32),
        /// Ending window-local logical coordinate.
        to: (f32, f32),
        /// Mouse button held during the drag.
        button: TestButton,
        /// Number of intermediate move events.
        steps: usize,
        /// Modifiers held during the drag.
        modifiers: Modifiers,
    },
    /// Scrolls at a window-local position.
    Scroll {
        /// Window-local logical x coordinate.
        x: f32,
        /// Window-local logical y coordinate.
        y: f32,
        /// Horizontal scroll delta.
        dx: f32,
        /// Vertical scroll delta.
        dy: f32,
        /// Whether the delta is expressed in lines instead of pixels.
        lines: bool,
        /// Modifiers held during the scroll.
        modifiers: Modifiers,
    },
    /// Presses and releases one keystroke chord.
    Key {
        /// GPUI-style chord using `+` separators, such as `ctrl+a` or `enter`.
        chord: String,
    },
    /// Types text as a sequence of character keystrokes.
    Type {
        /// Text to type into the focused element.
        text: String,
    },
    /// Waits without dispatching input.
    Wait {
        /// Delay in milliseconds.
        ms: u64,
    },
    /// Waits until the page of the current location has loaded, bounded by
    /// `max_ms`. The host reports the loaded total on standard error.
    WaitLoaded {
        /// Upper bound for the wait in milliseconds.
        max_ms: u64,
    },
    /// Opens the overwrite-conflict dialog on a fixed sample conflict, so
    /// probe steps can drive the dialog before any paste wiring raises it.
    /// No file is transferred; the dialog only decides.
    OpenConflict {
        /// Whether the sample replace is presented as undoable.
        undoable: bool,
        /// Whether the sample conflict belongs to a batch paste.
        batch: bool,
    },
}

/// Reads and parses an actions file. Errors never include the path or raw contents.
pub fn load_actions(path: &Path) -> Result<Vec<TestAction>, String> {
    let text = std::fs::read_to_string(path)
        .map_err(|error| format!("cannot read the test actions: {}", error.kind()))?;
    parse_actions(&text)
}

/// Parses an actions file of the form `{ "version": 1, "actions": [ ... ] }`.
pub fn parse_actions(text: &str) -> Result<Vec<TestAction>, String> {
    let plan: Value = serde_json::from_str(text)
        .map_err(|_| "the test actions file is not valid JSON".to_owned())?;
    let root = plan
        .as_object()
        .ok_or("the test actions file needs a JSON object")?;
    if root.get("version").and_then(Value::as_u64) != Some(1) {
        return Err("the test actions file needs \"version\": 1".to_owned());
    }
    let raw_actions = root
        .get("actions")
        .and_then(Value::as_array)
        .ok_or("the test actions file needs an \"actions\" array")?;
    if raw_actions.is_empty() || raw_actions.len() > MAX_ACTIONS {
        return Err(format!(
            "the test actions file needs 1 to {MAX_ACTIONS} actions"
        ));
    }
    raw_actions
        .iter()
        .enumerate()
        .map(|(index, raw)| parse_action(raw, index))
        .collect()
}

fn parse_action(raw: &Value, index: usize) -> Result<TestAction, String> {
    let object = raw
        .as_object()
        .ok_or_else(|| action_error(index, "must be a JSON object"))?;
    let kind = required_str(object, "action", index)?;
    match kind {
        "move" => Ok(TestAction::Move {
            x: required_f32(object, "x", index)?,
            y: required_f32(object, "y", index)?,
        }),
        "click" => Ok(TestAction::Click {
            x: required_f32(object, "x", index)?,
            y: required_f32(object, "y", index)?,
            button: optional_button(object, index)?,
            count: optional_bounded_usize(object, "count", 1, 8, 1, index)?,
            modifiers: optional_modifiers(object, index)?,
        }),
        "down" => Ok(TestAction::Down {
            x: required_f32(object, "x", index)?,
            y: required_f32(object, "y", index)?,
            button: optional_button(object, index)?,
            modifiers: optional_modifiers(object, index)?,
        }),
        "up" => Ok(TestAction::Up {
            x: required_f32(object, "x", index)?,
            y: required_f32(object, "y", index)?,
            button: optional_button(object, index)?,
            modifiers: optional_modifiers(object, index)?,
        }),
        "drag" => Ok(TestAction::Drag {
            from: required_pair(object, "from", index)?,
            to: required_pair(object, "to", index)?,
            button: optional_button(object, index)?,
            steps: optional_bounded_usize(object, "steps", 1, 256, 8, index)?,
            modifiers: optional_modifiers(object, index)?,
        }),
        "scroll" => Ok(TestAction::Scroll {
            x: required_f32(object, "x", index)?,
            y: required_f32(object, "y", index)?,
            dx: required_f32(object, "dx", index)?,
            dy: required_f32(object, "dy", index)?,
            lines: match object.get("unit") {
                None => false,
                Some(unit) => match unit.as_str() {
                    Some("pixel") => false,
                    Some("line") => true,
                    _ => {
                        return Err(action_error(
                            index,
                            "\"unit\" must be \"pixel\" or \"line\"",
                        ));
                    }
                },
            },
            modifiers: optional_modifiers(object, index)?,
        }),
        "key" => {
            let chord = required_str(object, "key", index)?;
            if chord.is_empty() || chord.len() > 128 {
                return Err(action_error(
                    index,
                    "\"key\" must be a short keystroke chord",
                ));
            }
            let normalized = chord.replace('+', "-");
            Keystroke::parse_with_os(&normalized, OperatingSystem::Windows)
                .map_err(|_| action_error(index, "\"key\" is not a valid keystroke chord"))?;
            Ok(TestAction::Key {
                chord: chord.to_owned(),
            })
        }
        "type" => {
            let text = required_str(object, "text", index)?;
            if text.is_empty() || text.chars().count() > MAX_TEXT_CHARS {
                return Err(action_error(index, "\"text\" must be non-empty and short"));
            }
            Ok(TestAction::Type {
                text: text.to_owned(),
            })
        }
        "wait" => {
            let ms = object
                .get("ms")
                .and_then(Value::as_u64)
                .filter(|ms| (1..=MAX_WAIT_MS).contains(ms))
                .ok_or_else(|| action_error(index, "\"ms\" must be 1 to 60000"))?;
            Ok(TestAction::Wait { ms })
        }
        "wait-loaded" => {
            let max_ms = object
                .get("maxMs")
                .and_then(Value::as_u64)
                .filter(|ms| (1..=MAX_WAIT_MS).contains(ms))
                .ok_or_else(|| action_error(index, "\"maxMs\" must be 1 to 60000"))?;
            Ok(TestAction::WaitLoaded { max_ms })
        }
        "open-conflict" => Ok(TestAction::OpenConflict {
            undoable: optional_flag(object, "undoable", index)?,
            batch: optional_flag(object, "batch", index)?,
        }),
        _ => Err(action_error(index, "unknown action")),
    }
}

/// Reads an optional boolean flag; a non-boolean value is an error.
fn optional_flag(object: &Map<String, Value>, field: &str, index: usize) -> Result<bool, String> {
    match object.get(field) {
        None => Ok(false),
        Some(Value::Bool(value)) => Ok(*value),
        Some(_) => Err(action_error(
            index,
            &format!("\"{field}\" must be a boolean"),
        )),
    }
}

fn action_error(index: usize, message: &str) -> String {
    format!("test action {}: {message}", index + 1)
}

fn required_str<'a>(
    object: &'a Map<String, Value>,
    field: &str,
    index: usize,
) -> Result<&'a str, String> {
    object
        .get(field)
        .and_then(Value::as_str)
        .ok_or_else(|| action_error(index, &format!("\"{field}\" must be a string")))
}

fn required_f32(object: &Map<String, Value>, field: &str, index: usize) -> Result<f32, String> {
    let value = object
        .get(field)
        .and_then(Value::as_f64)
        .filter(|value| value.is_finite())
        .ok_or_else(|| action_error(index, &format!("\"{field}\" must be a number")))?;
    let narrow = value as f32;
    if !narrow.is_finite() {
        return Err(action_error(index, &format!("\"{field}\" is out of range")));
    }
    Ok(narrow)
}

fn optional_bounded_usize(
    object: &Map<String, Value>,
    field: &str,
    min: usize,
    max: usize,
    fallback: usize,
    index: usize,
) -> Result<usize, String> {
    let Some(value) = object.get(field) else {
        return Ok(fallback);
    };
    let parsed = value.as_u64().and_then(|value| usize::try_from(value).ok());
    match parsed {
        Some(value) if (min..=max).contains(&value) => Ok(value),
        _ => Err(action_error(
            index,
            &format!("\"{field}\" must be a whole number from {min} to {max}"),
        )),
    }
}

fn required_pair(
    object: &Map<String, Value>,
    field: &str,
    index: usize,
) -> Result<(f32, f32), String> {
    let pair = object
        .get(field)
        .and_then(Value::as_array)
        .filter(|pair| pair.len() == 2)
        .ok_or_else(|| {
            action_error(index, &format!("\"{field}\" must be an [x, y] number pair"))
        })?;
    let x = pair[0]
        .as_f64()
        .filter(|value| value.is_finite())
        .map(|value| value as f32)
        .filter(|value| value.is_finite())
        .ok_or_else(|| action_error(index, &format!("\"{field}\" must contain finite numbers")))?;
    let y = pair[1]
        .as_f64()
        .filter(|value| value.is_finite())
        .map(|value| value as f32)
        .filter(|value| value.is_finite())
        .ok_or_else(|| action_error(index, &format!("\"{field}\" must contain finite numbers")))?;
    Ok((x, y))
}

fn optional_button(object: &Map<String, Value>, index: usize) -> Result<TestButton, String> {
    match object.get("button") {
        None => Ok(TestButton::Left),
        Some(value) => match value.as_str() {
            Some("left") => Ok(TestButton::Left),
            Some("right") => Ok(TestButton::Right),
            Some("middle") => Ok(TestButton::Middle),
            _ => Err(action_error(
                index,
                "\"button\" must be left, right or middle",
            )),
        },
    }
}

fn optional_modifiers(object: &Map<String, Value>, index: usize) -> Result<Modifiers, String> {
    let Some(value) = object.get("modifiers") else {
        return Ok(Modifiers::default());
    };
    let text = value
        .as_str()
        .ok_or_else(|| action_error(index, "\"modifiers\" must be a string"))?;
    let mut modifiers = Modifiers::default();
    for token in text.split(['+', ',']) {
        match token.trim().to_ascii_lowercase().as_str() {
            "ctrl" | "control" => modifiers.control = true,
            "alt" => modifiers.alt = true,
            "shift" => modifiers.shift = true,
            "meta" | "win" | "super" | "platform" => modifiers.platform = true,
            "fn" => modifiers.function = true,
            _ => return Err(action_error(index, "unknown modifier in \"modifiers\"")),
        }
    }
    Ok(modifiers)
}

fn to_gpui_button(button: TestButton) -> MouseButton {
    match button {
        TestButton::Left => MouseButton::Left,
        TestButton::Right => MouseButton::Right,
        TestButton::Middle => MouseButton::Middle,
    }
}

fn set_modifiers(window: &mut Window, cx: &mut App, modifiers: Modifiers) {
    if window.modifiers() != modifiers {
        window.dispatch_event(
            PlatformInput::ModifiersChanged(ModifiersChangedEvent {
                modifiers,
                capslock: window.capslock(),
            }),
            cx,
        );
    }
}

fn with_modifiers(
    window: &mut Window,
    cx: &mut App,
    modifiers: Modifiers,
    dispatch: impl FnOnce(&mut Window, &mut App),
) {
    let previous = window.modifiers();
    set_modifiers(window, cx, modifiers);
    dispatch(window, cx);
    set_modifiers(window, cx, previous);
}

fn dispatch_move(
    window: &mut Window,
    cx: &mut App,
    position: Point<Pixels>,
    pressed_button: Option<MouseButton>,
    modifiers: Modifiers,
) {
    window.dispatch_event(
        PlatformInput::MouseMove(MouseMoveEvent {
            position,
            pressed_button,
            modifiers,
        }),
        cx,
    );
}

fn dispatch_down(
    window: &mut Window,
    cx: &mut App,
    position: Point<Pixels>,
    button: MouseButton,
    click_count: usize,
    modifiers: Modifiers,
) {
    window.dispatch_event(
        PlatformInput::MouseDown(MouseDownEvent {
            button,
            position,
            modifiers,
            click_count,
            first_mouse: false,
        }),
        cx,
    );
}

fn dispatch_up(
    window: &mut Window,
    cx: &mut App,
    position: Point<Pixels>,
    button: MouseButton,
    click_count: usize,
    modifiers: Modifiers,
) {
    window.dispatch_event(
        PlatformInput::MouseUp(MouseUpEvent {
            button,
            position,
            modifiers,
            click_count,
        }),
        cx,
    );
}

/// Whether the action travels through the window's mouse pipeline, which
/// hit-tests the frame drawn last instead of drawing a dirty window first.
fn is_mouse_action(action: &TestAction) -> bool {
    matches!(
        action,
        TestAction::Move { .. }
            | TestAction::Click { .. }
            | TestAction::Down { .. }
            | TestAction::Up { .. }
            | TestAction::Drag { .. }
            | TestAction::Scroll { .. }
    )
}

/// Dispatches one action into the window without touching OS focus or the pointer.
pub fn execute_action(
    window: &mut Window,
    cx: &mut App,
    action: &TestAction,
) -> Result<(), String> {
    if is_mouse_action(action) {
        // Keyboard dispatch draws a dirty window before routing keys, but
        // mouse dispatch hit-tests the frame drawn last. Draw pending state
        // changes here, or a click right after one would address the
        // previous frame's elements.
        window.draw(cx).clear(cx);
    }
    match action {
        TestAction::Move { x, y } => {
            let modifiers = window.modifiers();
            dispatch_move(window, cx, point(px(*x), px(*y)), None, modifiers);
        }
        TestAction::Click {
            x,
            y,
            button,
            count,
            modifiers,
        } => {
            let button = to_gpui_button(*button);
            let position = point(px(*x), px(*y));
            with_modifiers(window, cx, *modifiers, |window, cx| {
                dispatch_move(window, cx, position, None, *modifiers);
                for click_count in 1..=*count {
                    dispatch_down(window, cx, position, button, click_count, *modifiers);
                    dispatch_up(window, cx, position, button, click_count, *modifiers);
                }
            });
        }
        TestAction::Down {
            x,
            y,
            button,
            modifiers,
        } => {
            let button = to_gpui_button(*button);
            let position = point(px(*x), px(*y));
            with_modifiers(window, cx, *modifiers, |window, cx| {
                dispatch_move(window, cx, position, None, *modifiers);
                dispatch_down(window, cx, position, button, 1, *modifiers);
            });
        }
        TestAction::Up {
            x,
            y,
            button,
            modifiers,
        } => {
            let position = point(px(*x), px(*y));
            with_modifiers(window, cx, *modifiers, |window, cx| {
                dispatch_up(window, cx, position, to_gpui_button(*button), 1, *modifiers);
            });
        }
        TestAction::Drag {
            from,
            to,
            button,
            steps,
            modifiers,
        } => {
            let button = to_gpui_button(*button);
            let start = point(px(from.0), px(from.1));
            let end = point(px(to.0), px(to.1));
            with_modifiers(window, cx, *modifiers, |window, cx| {
                dispatch_move(window, cx, start, None, *modifiers);
                dispatch_down(window, cx, start, button, 1, *modifiers);
                for step in 1..=*steps {
                    let fraction = step as f32 / *steps as f32;
                    let position = point(
                        px(from.0 + (to.0 - from.0) * fraction),
                        px(from.1 + (to.1 - from.1) * fraction),
                    );
                    dispatch_move(window, cx, position, Some(button), *modifiers);
                }
                dispatch_up(window, cx, end, button, 1, *modifiers);
            });
        }
        TestAction::Scroll {
            x,
            y,
            dx,
            dy,
            lines,
            modifiers,
        } => {
            let position = point(px(*x), px(*y));
            let delta = if *lines {
                ScrollDelta::Lines(point(*dx, *dy))
            } else {
                ScrollDelta::Pixels(point(px(*dx), px(*dy)))
            };
            with_modifiers(window, cx, *modifiers, |window, cx| {
                dispatch_move(window, cx, position, None, *modifiers);
                window.dispatch_event(
                    PlatformInput::Scroll(ScrollEvent {
                        position,
                        delta,
                        modifiers: *modifiers,
                        ..Default::default()
                    }),
                    cx,
                );
            });
        }
        TestAction::Key { chord } => {
            let os = cx.platform_info().os;
            let normalized = chord.replace('+', "-");
            let key = Keystroke::parse_with_os(&normalized, os)
                .map_err(|_| "invalid key in test action".to_owned())?;
            let key = if matches!(key.key.as_str(), "enter" | "tab") {
                window.dispatch_event(
                    PlatformInput::KeyDown(KeyDownEvent {
                        keystroke: key.clone(),
                        is_held: false,
                        prefer_character_input: false,
                    }),
                    cx,
                );
                key
            } else {
                let key = key.with_simulated_ime();
                window.dispatch_keystroke(key.clone(), cx);
                key
            };
            window.dispatch_event(PlatformInput::KeyUp(KeyUpEvent { keystroke: key }), cx);
        }
        TestAction::Type { text } => {
            let os = cx.platform_info().os;
            for character in text.chars() {
                let text = character.to_string();
                let mut key = Keystroke::parse_with_os(&text, os)
                    .map_err(|_| "invalid character in test action".to_owned())?;
                key.key_char = Some(text);
                window.dispatch_keystroke(key, cx);
            }
        }
        // Waits and the page-level conflict opening are driven by the host
        // loop, which owns the timers and the page entity.
        TestAction::Wait { .. }
        | TestAction::WaitLoaded { .. }
        | TestAction::OpenConflict { .. } => {}
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{TestAction, TestButton, parse_actions};
    use gpui_kit::Modifiers;

    #[test]
    fn parses_the_action_set_with_defaults_and_modifiers() {
        let actions = parse_actions(
            r#"{
                "version": 1,
                "actions": [
                    {"action": "move", "x": 10, "y": 20.5},
                    {"action": "click", "x": 30, "y": 40},
                    {"action": "click", "x": 30, "y": 40, "button": "right", "count": 2, "modifiers": "ctrl+shift"},
                    {"action": "down", "x": 5, "y": 6, "button": "middle"},
                    {"action": "up", "x": 5, "y": 6},
                    {"action": "drag", "from": [1, 2], "to": [9, 8], "steps": 4},
                    {"action": "scroll", "x": 7, "y": 8, "dx": 0, "dy": -3, "unit": "line"},
                    {"action": "key", "key": "ctrl+a"},
                    {"action": "type", "text": "季度报表"},
                    {"action": "wait", "ms": 25},
                    {"action": "wait-loaded", "maxMs": 30000}
                ]
            }"#,
        )
        .expect("all supported actions parse");
        assert_eq!(actions.len(), 11);
        assert_eq!(actions[0], TestAction::Move { x: 10.0, y: 20.5 });
        assert!(matches!(
            &actions[1],
            TestAction::Click {
                button: TestButton::Left,
                count: 1,
                ..
            }
        ));
        assert!(matches!(
            &actions[2],
            TestAction::Click { button: TestButton::Right, count: 2, modifiers, .. }
                if modifiers.control && modifiers.shift && !modifiers.alt
        ));
        assert!(matches!(
            &actions[5],
            TestAction::Drag {
                from: (1.0, 2.0),
                to: (9.0, 8.0),
                steps: 4,
                ..
            }
        ));
        assert!(matches!(
            &actions[6],
            TestAction::Scroll {
                lines: true,
                dx: 0.0,
                dy: -3.0,
                ..
            }
        ));
        assert_eq!(
            actions[7],
            TestAction::Key {
                chord: "ctrl+a".to_owned()
            }
        );
        assert_eq!(
            actions[8],
            TestAction::Type {
                text: "季度报表".to_owned()
            }
        );
        assert_eq!(actions[9], TestAction::Wait { ms: 25 });
        assert_eq!(actions[10], TestAction::WaitLoaded { max_ms: 30000 });
    }

    #[test]
    fn parses_the_conflict_opening_with_default_and_explicit_flags() {
        let parsed = parse_actions(
            r#"{"version":1,"actions":[
                {"action":"open-conflict"},
                {"action":"open-conflict","undoable":true,"batch":true}
            ]}"#,
        )
        .expect("the actions parse");
        assert_eq!(
            parsed,
            vec![
                TestAction::OpenConflict {
                    undoable: false,
                    batch: false,
                },
                TestAction::OpenConflict {
                    undoable: true,
                    batch: true,
                },
            ],
        );
        assert!(
            parse_actions(r#"{"version":1,"actions":[{"action":"open-conflict","batch":"yes"}]}"#)
                .is_err(),
            "a non-boolean flag is rejected"
        );
    }

    #[test]
    fn rejects_invalid_files_without_echoing_contents() {
        let marker = "do-not-echo-this";
        for text in [
            "not json".to_owned(),
            format!(r#"{{"version": 2, "actions": [{{"action": "{marker}"}}]}}"#),
            r#"{"version": 1, "actions": []}"#.to_owned(),
            format!(r#"{{"version": 1, "actions": [{{"action": "{marker}"}}]}}"#),
            r#"{"version": 1, "actions": [{"action": "click", "x": 1}]}"#.to_owned(),
            r#"{"version": 1, "actions": [{"action": "click", "x": 1, "y": 2, "count": 0}]}"#.to_owned(),
            r#"{"version": 1, "actions": [{"action": "click", "x": 1, "y": 2, "count": 9}]}"#.to_owned(),
            r#"{"version": 1, "actions": [{"action": "click", "x": 1, "y": 2, "button": "back"}]}"#.to_owned(),
            r#"{"version": 1, "actions": [{"action": "click", "x": 1, "y": 2, "modifiers": "hyper"}]}"#.to_owned(),
            r#"{"version": 1, "actions": [{"action": "drag", "from": [1], "to": [2, 3]}]}"#.to_owned(),
            r#"{"version": 1, "actions": [{"action": "scroll", "x": 1, "y": 2, "dx": 0, "dy": 1, "unit": "page"}]}"#.to_owned(),
            r#"{"version": 1, "actions": [{"action": "key", "key": "ctrl+q+w"}]}"#.to_owned(),
            r#"{"version": 1, "actions": [{"action": "type", "text": ""}]}"#.to_owned(),
            r#"{"version": 1, "actions": [{"action": "wait", "ms": 0}]}"#.to_owned(),
        ] {
            let error = parse_actions(&text).expect_err("invalid actions are rejected");
            assert!(!error.contains(marker), "error leaked input contents: {error}");
        }
    }

    #[test]
    fn modifiers_default_and_reject_empty_tokens() {
        assert_eq!(
            parse_actions(r#"{"version":1,"actions":[{"action":"key","key":"enter"}]}"#)
                .unwrap()
                .len(),
            1
        );
        let modifiers: Modifiers = Modifiers::default();
        assert!(!modifiers.modified());
        assert!(
            parse_actions(
                r#"{"version":1,"actions":[{"action":"click","x":0,"y":0,"modifiers":""}]}"#
            )
            .is_err()
        );
    }
}
