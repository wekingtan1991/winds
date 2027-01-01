//! Key chord normalization, command intents, and the immutable default key table.

/// Logical modifier flags; left and right variants normalize to the same bit.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub struct Modifiers {
    /// Ctrl modifier, regardless of side.
    pub ctrl: bool,
    /// Alt modifier, regardless of side.
    pub alt: bool,
    /// Shift modifier, regardless of side.
    pub shift: bool,
    /// Windows or Meta modifier, regardless of side.
    pub meta: bool,
}

impl Modifiers {
    /// Construct modifiers from the four logical flags.
    pub const fn new(ctrl: bool, alt: bool, shift: bool, meta: bool) -> Self {
        Self {
            ctrl,
            alt,
            shift,
            meta,
        }
    }

    /// Normalize left and right modifier pairs into logical flags.
    pub const fn from_sides(
        ctrl: (bool, bool),
        alt: (bool, bool),
        shift: (bool, bool),
        meta: (bool, bool),
    ) -> Self {
        Self {
            ctrl: ctrl.0 || ctrl.1,
            alt: alt.0 || alt.1,
            shift: shift.0 || shift.1,
            meta: meta.0 || meta.1,
        }
    }
}

/// Platform-independent logical key; the host translates native keystrokes here.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum LogicalKey {
    /// Function key F2.
    F2,
    /// Function key F5.
    F5,
    /// Enter key.
    Enter,
    /// Escape key.
    Escape,
    /// Uppercase ASCII letter or digit key.
    Char(char),
    /// Up arrow key.
    ArrowUp,
    /// Down arrow key.
    ArrowDown,
    /// Left arrow key.
    ArrowLeft,
    /// Right arrow key.
    ArrowRight,
    /// Home key.
    Home,
    /// End key.
    End,
    /// Page Up key.
    PageUp,
    /// Page Down key.
    PageDown,
    /// Delete key.
    Delete,
}

/// One normalized key combination; multi-key sequences are out of scope.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct KeyChord {
    /// Normalized modifier flags.
    pub modifiers: Modifiers,
    /// Normalized logical key.
    pub key: LogicalKey,
}

impl LogicalKey {
    /// Normalize ASCII letter keys to uppercase so host chords match the table.
    pub fn normalized(self) -> Self {
        match self {
            LogicalKey::Char(ch) if ch.is_ascii_lowercase() => {
                LogicalKey::Char(ch.to_ascii_uppercase())
            }
            other => other,
        }
    }
}

impl KeyChord {
    /// Build a normalized chord from logical modifiers and a logical key.
    pub fn new(modifiers: Modifiers, key: LogicalKey) -> Self {
        Self {
            modifiers,
            key: key.normalized(),
        }
    }

    /// Normalize a chord constructed directly from public fields.
    pub fn normalized(self) -> Self {
        Self::new(self.modifiers, self.key)
    }
}

/// Intent of a user command; carries no path strings or entry identifiers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CommandIntent {
    /// Open the rename editor for the selected entry.
    Rename,
    /// Open properties for the selected entry.
    OpenProperties,
    /// Select all entries in the current view.
    SelectAll,
    /// Invert the current selection; no default chord is bound yet.
    InvertSelection,
    /// Move focus or selection one row up.
    MoveUp,
    /// Move focus or selection one row down.
    MoveDown,
    /// Move focus or selection to the first row.
    MoveToFirst,
    /// Move focus or selection to the last row.
    MoveToLast,
    /// Move focus or selection up one page.
    PageUp,
    /// Move focus or selection down one page.
    PageDown,
    /// Navigate back in the address history.
    NavigateBack,
    /// Navigate forward in the address history.
    NavigateForward,
    /// Navigate to the parent directory.
    NavigateToParent,
    /// Focus the address bar.
    FocusAddressBar,
    /// Focus the search box.
    FocusSearch,
    /// Open the selected entry.
    OpenSelected,
    /// Cancel the current transient state or clear the selection.
    CancelOrClearSelection,
    /// Refresh the current directory.
    Refresh,
    /// Delete the selected entries through the medium policy: fixed disks
    /// recycle, other media require the strong confirm first.
    DeleteSelected,
    /// Delete the selected entries permanently behind the strong confirm.
    PermanentDeleteSelected,
    /// Roll back the newest transaction of the window's undo scope.
    UndoLast,
    /// Copy the selected entries into the window clipboard.
    CopySelected,
    /// Cut the selected entries into the window clipboard.
    CutSelected,
    /// Paste the clipboard content into the current directory.
    Paste,
}

/// Error returned when constructing an invalid key table.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KeyTableError {
    /// Two bindings claim the same normalized chord.
    Conflict {
        /// The normalized chord declared more than once.
        chord: KeyChord,
        /// Intent bound first.
        existing: CommandIntent,
        /// Intent that collided with the existing binding.
        incoming: CommandIntent,
    },
}

/// Immutable mapping from normalized key chords to command intents.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KeyTable {
    bindings: Vec<(KeyChord, CommandIntent)>,
}

impl KeyTable {
    /// Validate and construct a key table from declared bindings.
    pub fn from_bindings(bindings: Vec<(KeyChord, CommandIntent)>) -> Result<Self, KeyTableError> {
        let normalized: Vec<_> = bindings
            .into_iter()
            .map(|(chord, intent)| (chord.normalized(), intent))
            .collect();
        for (index, &(chord, incoming)) in normalized.iter().enumerate() {
            if let Some(&(_, existing)) = normalized[..index]
                .iter()
                .find(|&&(candidate, _)| candidate == chord)
            {
                return Err(KeyTableError::Conflict {
                    chord,
                    existing,
                    incoming,
                });
            }
        }
        Ok(Self {
            bindings: normalized,
        })
    }

    /// Look up the command intent bound to a normalized chord.
    pub fn resolve(&self, chord: KeyChord) -> Option<CommandIntent> {
        let chord = chord.normalized();
        self.bindings
            .iter()
            .find(|&&(candidate, _)| candidate == chord)
            .map(|&(_, intent)| intent)
    }

    /// Return the declared bindings in declaration order.
    pub fn bindings(&self) -> &[(KeyChord, CommandIntent)] {
        &self.bindings
    }
}

/// Return the declared default bindings in declaration order.
pub fn default_bindings() -> Vec<(KeyChord, CommandIntent)> {
    let none = Modifiers::new(false, false, false, false);
    let ctrl = Modifiers::new(true, false, false, false);
    let alt = Modifiers::new(false, true, false, false);
    let shift = Modifiers::new(false, false, true, false);

    let bind = |modifiers: Modifiers, key: LogicalKey, intent: CommandIntent| {
        (KeyChord::new(modifiers, key), intent)
    };

    vec![
        bind(none, LogicalKey::F2, CommandIntent::Rename),
        bind(alt, LogicalKey::Enter, CommandIntent::OpenProperties),
        bind(ctrl, LogicalKey::Char('A'), CommandIntent::SelectAll),
        bind(none, LogicalKey::ArrowUp, CommandIntent::MoveUp),
        bind(none, LogicalKey::ArrowDown, CommandIntent::MoveDown),
        bind(none, LogicalKey::Home, CommandIntent::MoveToFirst),
        bind(none, LogicalKey::End, CommandIntent::MoveToLast),
        bind(none, LogicalKey::PageUp, CommandIntent::PageUp),
        bind(none, LogicalKey::PageDown, CommandIntent::PageDown),
        bind(alt, LogicalKey::ArrowLeft, CommandIntent::NavigateBack),
        bind(alt, LogicalKey::ArrowRight, CommandIntent::NavigateForward),
        bind(alt, LogicalKey::ArrowUp, CommandIntent::NavigateToParent),
        bind(ctrl, LogicalKey::Char('L'), CommandIntent::FocusAddressBar),
        bind(ctrl, LogicalKey::Char('F'), CommandIntent::FocusSearch),
        bind(none, LogicalKey::Enter, CommandIntent::OpenSelected),
        bind(
            none,
            LogicalKey::Escape,
            CommandIntent::CancelOrClearSelection,
        ),
        bind(none, LogicalKey::F5, CommandIntent::Refresh),
        bind(none, LogicalKey::Delete, CommandIntent::DeleteSelected),
        bind(
            shift,
            LogicalKey::Delete,
            CommandIntent::PermanentDeleteSelected,
        ),
        bind(ctrl, LogicalKey::Char('Z'), CommandIntent::UndoLast),
        bind(ctrl, LogicalKey::Char('C'), CommandIntent::CopySelected),
        bind(ctrl, LogicalKey::Char('X'), CommandIntent::CutSelected),
        bind(ctrl, LogicalKey::Char('V'), CommandIntent::Paste),
    ]
}

/// Return the validated default key table for the product window.
pub fn default_key_table() -> KeyTable {
    match KeyTable::from_bindings(default_bindings()) {
        Ok(table) => table,
        // The default bindings are static and checked by a unit test, so a
        // conflict here violates a proven invariant.
        Err(_) => unreachable!("default bindings contain a conflict"),
    }
}

#[cfg(test)]
mod tests {
    use super::{
        CommandIntent, KeyChord, KeyTable, KeyTableError, LogicalKey, Modifiers, default_bindings,
        default_key_table,
    };

    fn chord(ctrl: bool, alt: bool, shift: bool, key: LogicalKey) -> KeyChord {
        KeyChord::new(Modifiers::new(ctrl, alt, shift, false), key)
    }

    #[test]
    fn command_intent_carries_no_path_strings() {
        fn assert_copy<T: Copy>() {}
        // String is not Copy, so this contract fails to compile if a path string
        // is ever added to an intent or chord.
        assert_copy::<CommandIntent>();
        assert_copy::<KeyChord>();
        assert_copy::<Modifiers>();
        assert_copy::<LogicalKey>();
    }

    #[test]
    fn conflicting_bindings_are_rejected() {
        let first = chord(true, false, false, LogicalKey::Char('A'));
        let second = chord(true, false, false, LogicalKey::Char('A'));
        let error = KeyTable::from_bindings(vec![
            (first, CommandIntent::SelectAll),
            (second, CommandIntent::InvertSelection),
        ])
        .unwrap_err();
        assert_eq!(
            error,
            KeyTableError::Conflict {
                chord: first,
                existing: CommandIntent::SelectAll,
                incoming: CommandIntent::InvertSelection,
            }
        );
    }

    #[test]
    fn duplicate_binding_with_same_intent_is_rejected() {
        let chord = chord(false, false, false, LogicalKey::F2);
        assert_eq!(
            KeyTable::from_bindings(vec![
                (chord, CommandIntent::Rename),
                (chord, CommandIntent::Rename),
            ]),
            Err(KeyTableError::Conflict {
                chord,
                existing: CommandIntent::Rename,
                incoming: CommandIntent::Rename,
            })
        );
    }

    #[test]
    fn modifier_order_does_not_create_distinct_chords() {
        let ctrl_then_shift = KeyChord::new(
            Modifiers {
                ctrl: true,
                alt: false,
                shift: true,
                meta: false,
            },
            LogicalKey::Char('A'),
        );
        let shift_then_ctrl = KeyChord::new(
            Modifiers {
                shift: true,
                ctrl: true,
                alt: false,
                meta: false,
            },
            LogicalKey::Char('A'),
        );
        assert_eq!(ctrl_then_shift, shift_then_ctrl);
    }

    #[test]
    fn left_and_right_modifiers_normalize_to_same_chord() {
        let left = Modifiers::from_sides(
            (true, false),
            (false, false),
            (false, false),
            (false, false),
        );
        let right = Modifiers::from_sides(
            (false, true),
            (false, false),
            (false, false),
            (false, false),
        );
        assert_eq!(left, right);
        assert_eq!(left, Modifiers::new(true, false, false, false));
    }

    #[test]
    fn default_key_table_has_no_conflicts() {
        assert!(KeyTable::from_bindings(default_bindings()).is_ok());
        assert_eq!(
            default_key_table().bindings().len(),
            default_bindings().len()
        );
    }

    #[test]
    fn default_key_table_covers_feature_baseline_bindings() {
        let table = default_key_table();
        assert_eq!(
            table.resolve(chord(false, false, false, LogicalKey::F2)),
            Some(CommandIntent::Rename)
        );
        assert_eq!(
            table.resolve(chord(false, true, false, LogicalKey::Enter)),
            Some(CommandIntent::OpenProperties)
        );
        assert_eq!(
            table.resolve(chord(true, false, false, LogicalKey::Char('A'))),
            Some(CommandIntent::SelectAll)
        );
        assert_eq!(
            table.resolve(chord(false, false, false, LogicalKey::Delete)),
            Some(CommandIntent::DeleteSelected)
        );
        assert_eq!(
            table.resolve(chord(false, false, true, LogicalKey::Delete)),
            Some(CommandIntent::PermanentDeleteSelected)
        );
        assert_eq!(
            table.resolve(chord(true, false, false, LogicalKey::Char('Z'))),
            Some(CommandIntent::UndoLast)
        );
        assert_eq!(
            table.resolve(chord(true, false, false, LogicalKey::Char('C'))),
            Some(CommandIntent::CopySelected)
        );
        assert_eq!(
            table.resolve(chord(true, false, false, LogicalKey::Char('X'))),
            Some(CommandIntent::CutSelected)
        );
        assert_eq!(
            table.resolve(chord(true, false, false, LogicalKey::Char('V'))),
            Some(CommandIntent::Paste)
        );
    }

    #[test]
    fn resolve_returns_bound_intent_and_none_for_unbound_chord() {
        let table = default_key_table();
        assert_eq!(
            table.resolve(chord(true, false, false, LogicalKey::Char('L'))),
            Some(CommandIntent::FocusAddressBar)
        );
        assert_eq!(
            table.resolve(chord(true, false, false, LogicalKey::Char('I'))),
            None
        );
    }

    #[test]
    fn lowercase_char_chords_normalize_to_uppercase() {
        let lower = chord(true, false, false, LogicalKey::Char('a'));
        let upper = chord(true, false, false, LogicalKey::Char('A'));
        assert_eq!(lower, upper);
        assert_eq!(
            KeyChord::new(Modifiers::default(), LogicalKey::Char('1')),
            KeyChord::new(Modifiers::default(), LogicalKey::Char('1'))
        );
    }

    #[test]
    fn key_table_resolves_lowercase_host_chords() {
        let table = default_key_table();
        assert_eq!(
            table.resolve(chord(true, false, false, LogicalKey::Char('a'))),
            Some(CommandIntent::SelectAll)
        );
        assert_eq!(
            table.resolve(chord(true, false, false, LogicalKey::Char('l'))),
            Some(CommandIntent::FocusAddressBar)
        );
        assert_eq!(
            table.resolve(chord(true, false, false, LogicalKey::Char('f'))),
            Some(CommandIntent::FocusSearch)
        );
    }

    #[test]
    fn from_bindings_rejects_case_variant_conflicts() {
        let lower = chord(true, false, false, LogicalKey::Char('a'));
        let upper = chord(true, false, false, LogicalKey::Char('A'));
        assert_eq!(
            KeyTable::from_bindings(vec![
                (lower, CommandIntent::SelectAll),
                (upper, CommandIntent::FocusSearch),
            ]),
            Err(KeyTableError::Conflict {
                chord: upper,
                existing: CommandIntent::SelectAll,
                incoming: CommandIntent::FocusSearch,
            })
        );
    }
}
