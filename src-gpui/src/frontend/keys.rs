//! Host key conversion: native GPUI keystrokes to logical chords and command intents.
//!
//! Native key names stay in this module; the view layer only handles the
//! [`CommandIntent`] values resolved through the shared default key table.

use std::sync::OnceLock;

use gpui_kit::Keystroke;
use winds_view_logic::keybinding::{
    CommandIntent, KeyChord, KeyTable, LogicalKey, Modifiers, default_key_table,
};

/// Translates native modifier flags into the logical modifier flags.
pub fn logical_modifiers(native: &gpui_kit::Modifiers) -> Modifiers {
    Modifiers::new(native.control, native.alt, native.shift, native.platform)
}

/// Translates a native keystroke into a logical chord.
pub fn chord_from_keystroke(keystroke: &Keystroke) -> Option<KeyChord> {
    let key = logical_key(&keystroke.key)?;
    let modifiers = logical_modifiers(&keystroke.modifiers);
    Some(KeyChord::new(modifiers, key))
}

/// Resolves a native keystroke against the default key table.
pub fn command_for_keystroke(keystroke: &Keystroke) -> Option<CommandIntent> {
    static TABLE: OnceLock<KeyTable> = OnceLock::new();
    let chord = chord_from_keystroke(keystroke)?;
    TABLE.get_or_init(default_key_table).resolve(chord)
}

/// Resolves a Shift-modified navigation chord through the default key table.
///
/// Shift extends the selection for navigation keys instead of claiming a key
/// binding, so the chord is looked up without the Shift bit and the caller
/// reads Shift from [`logical_modifiers`].
pub fn navigation_command_for_keystroke(keystroke: &Keystroke) -> Option<CommandIntent> {
    static TABLE: OnceLock<KeyTable> = OnceLock::new();
    let key = logical_key(&keystroke.key)?;
    let native = &keystroke.modifiers;
    if native.control || native.alt || native.platform || !native.shift {
        return None;
    }
    let intent = TABLE.get_or_init(default_key_table).resolve(KeyChord::new(
        Modifiers::new(false, false, false, false),
        key,
    ))?;
    matches!(
        intent,
        CommandIntent::MoveUp
            | CommandIntent::MoveDown
            | CommandIntent::MoveToFirst
            | CommandIntent::MoveToLast
            | CommandIntent::PageUp
            | CommandIntent::PageDown
    )
    .then_some(intent)
}

/// Maps a native key name to its logical key.
pub fn logical_key(key: &str) -> Option<LogicalKey> {
    match key {
        "up" => Some(LogicalKey::ArrowUp),
        "down" => Some(LogicalKey::ArrowDown),
        "left" => Some(LogicalKey::ArrowLeft),
        "right" => Some(LogicalKey::ArrowRight),
        "home" => Some(LogicalKey::Home),
        "end" => Some(LogicalKey::End),
        "pageup" => Some(LogicalKey::PageUp),
        "pagedown" => Some(LogicalKey::PageDown),
        "delete" => Some(LogicalKey::Delete),
        "enter" => Some(LogicalKey::Enter),
        "escape" => Some(LogicalKey::Escape),
        "f2" => Some(LogicalKey::F2),
        "f5" => Some(LogicalKey::F5),
        other => {
            let mut chars = other.chars();
            match (chars.next(), chars.next()) {
                (Some(ch), None) if ch.is_ascii_alphanumeric() => Some(LogicalKey::Char(ch)),
                _ => None,
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use gpui_kit::{Keystroke, Modifiers as GpuiModifiers};
    use winds_view_logic::keybinding::{CommandIntent, LogicalKey};

    use super::{
        command_for_keystroke, logical_key, logical_modifiers, navigation_command_for_keystroke,
    };

    fn keystroke(key: &str, control: bool, alt: bool) -> Keystroke {
        Keystroke {
            key: key.to_owned(),
            key_char: None,
            modifiers: GpuiModifiers {
                control,
                alt,
                ..GpuiModifiers::default()
            },
        }
    }

    #[test]
    fn maps_native_key_names_to_logical_keys() {
        assert_eq!(logical_key("left"), Some(LogicalKey::ArrowLeft));
        assert_eq!(logical_key("right"), Some(LogicalKey::ArrowRight));
        assert_eq!(logical_key("up"), Some(LogicalKey::ArrowUp));
        assert_eq!(logical_key("pageup"), Some(LogicalKey::PageUp));
        assert_eq!(logical_key("enter"), Some(LogicalKey::Enter));
        assert_eq!(logical_key("escape"), Some(LogicalKey::Escape));
        assert_eq!(logical_key("delete"), Some(LogicalKey::Delete));
        assert_eq!(logical_key("l"), Some(LogicalKey::Char('l')));
        assert_eq!(logical_key("7"), Some(LogicalKey::Char('7')));
        assert_eq!(logical_key("unknown-key"), None);
        assert_eq!(logical_key(""), None);
    }

    #[test]
    fn resolves_address_and_history_chords_through_the_default_key_table() {
        assert_eq!(
            command_for_keystroke(&keystroke("l", true, false)),
            Some(CommandIntent::FocusAddressBar)
        );
        assert_eq!(
            command_for_keystroke(&keystroke("left", false, true)),
            Some(CommandIntent::NavigateBack)
        );
        assert_eq!(
            command_for_keystroke(&keystroke("right", false, true)),
            Some(CommandIntent::NavigateForward)
        );
        assert_eq!(
            command_for_keystroke(&keystroke("up", false, true)),
            Some(CommandIntent::NavigateToParent)
        );
        assert_eq!(
            command_for_keystroke(&keystroke("escape", false, false)),
            Some(CommandIntent::CancelOrClearSelection)
        );
        assert_eq!(
            command_for_keystroke(&keystroke("enter", false, false)),
            Some(CommandIntent::OpenSelected)
        );
        assert_eq!(
            command_for_keystroke(&keystroke("left", false, false)),
            None
        );
    }

    #[test]
    fn shift_navigation_chords_resolve_without_claiming_a_key_binding() {
        let shifted = Keystroke {
            key: "down".to_owned(),
            key_char: None,
            modifiers: GpuiModifiers {
                shift: true,
                ..GpuiModifiers::default()
            },
        };
        assert_eq!(command_for_keystroke(&shifted), None);
        assert_eq!(
            navigation_command_for_keystroke(&shifted),
            Some(CommandIntent::MoveDown)
        );
        assert!(logical_modifiers(&shifted.modifiers).shift);
        assert_eq!(
            navigation_command_for_keystroke(&keystroke("down", true, false)),
            None
        );
        assert_eq!(
            navigation_command_for_keystroke(&keystroke("enter", false, false)),
            None
        );
    }
}
