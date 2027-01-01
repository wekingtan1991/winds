//! Window-local clipboard logical state: the copied or cut entries, their
//! source attribution, and the cut intent.
//!
//! The clipboard holds logical identifiers and entry names only; path
//! assembly stays in `winds-core`, so no path string is stored here. The
//! cut intent follows the platform convention: a successful paste of a cut
//! clears the clipboard, while a cancelled or failed paste keeps it so the
//! cut can be retried elsewhere.

use winds_core::contract::{DirTarget, EntryId, EntryName};

/// One entry held by the clipboard: the logical identity the view selected
/// plus the page-row name that bridges the selection to the path engine.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ClipboardEntry {
    /// Logical identifier of the entry as the page snapshot issued it.
    pub entry_id: EntryId,
    /// Entry name at copy or cut time; the paste resolves the entry through
    /// its source directory and this name, never through the snapshot id.
    pub name: EntryName,
}

/// Whether the clipboard content was copied or cut.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ClipboardIntent {
    /// The paste duplicates the entries; the sources stay in place.
    Copy,
    /// The paste moves the entries; a successful paste clears the clipboard.
    Cut,
}

/// The clipboard logical state of one product window.
///
/// Copying or cutting replaces the previous content; pasting consumes only
/// a cut. The state survives navigation inside the window so entries can be
/// carried across directories.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Clipboard {
    intent: Option<ClipboardIntent>,
    source: Option<DirTarget>,
    entries: Vec<ClipboardEntry>,
}

impl Clipboard {
    /// Creates an empty clipboard.
    pub fn new() -> Self {
        Self::default()
    }

    /// Whether the clipboard holds no entries.
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Whether a paste command has content to act on.
    pub fn can_paste(&self) -> bool {
        !self.entries.is_empty() && self.source.is_some()
    }

    /// The pending intent, if the clipboard holds content.
    pub fn intent(&self) -> Option<ClipboardIntent> {
        self.intent
    }

    /// The directory the entries were copied or cut from, if any.
    pub fn source(&self) -> Option<&DirTarget> {
        self.source.as_ref()
    }

    /// The held entries in selection order.
    pub fn entries(&self) -> &[ClipboardEntry] {
        &self.entries
    }

    /// Copies `entries` out of `source`, replacing any previous content.
    ///
    /// An empty selection clears the clipboard instead of recording an
    /// unusable copy.
    pub fn copy(&mut self, source: DirTarget, entries: Vec<ClipboardEntry>) {
        self.store(ClipboardIntent::Copy, source, entries);
    }

    /// Cuts `entries` out of `source`, replacing any previous content.
    ///
    /// The cut intent stays armed until a paste succeeds; a cancelled or
    /// failed paste keeps the clipboard so the move can be retried.
    pub fn cut(&mut self, source: DirTarget, entries: Vec<ClipboardEntry>) {
        self.store(ClipboardIntent::Cut, source, entries);
    }

    /// Applies the completion semantics of one paste run: a successful cut
    /// paste clears the clipboard, everything else keeps it.
    ///
    /// Returns whether the clipboard was cleared.
    pub fn paste_finished(&mut self, cleared_by_success: bool) -> bool {
        if cleared_by_success && self.intent == Some(ClipboardIntent::Cut) {
            *self = Self::new();
            true
        } else {
            false
        }
    }

    /// Shared body of [`Self::copy`] and [`Self::cut`].
    fn store(&mut self, intent: ClipboardIntent, source: DirTarget, entries: Vec<ClipboardEntry>) {
        if entries.is_empty() {
            *self = Self::new();
            return;
        }
        self.intent = Some(intent);
        self.source = Some(source);
        self.entries = entries;
    }
}

#[cfg(test)]
mod tests {
    use winds_core::contract::{DirTarget, EntryIdIssuer, EntryName, FileIdentity};
    use winds_core::paths::RootId;

    use super::{Clipboard, ClipboardEntry, ClipboardIntent};

    fn entry(name: &str, file_id: u128) -> ClipboardEntry {
        ClipboardEntry {
            entry_id: EntryIdIssuer::new().issue_from_file_identity(
                &RootId("test".to_owned()),
                FileIdentity {
                    volume_serial: 1,
                    file_id,
                },
            ),
            name: EntryName::new(name).expect("test names are valid"),
        }
    }

    fn source_target() -> DirTarget {
        DirTarget::new(EntryIdIssuer::new().issue_from_file_identity(
            &RootId("test".to_owned()),
            FileIdentity {
                volume_serial: 1,
                file_id: 0,
            },
        ))
    }

    fn sample_entries() -> Vec<ClipboardEntry> {
        vec![entry("报告.txt", 1), entry("资料", 2)]
    }

    #[test]
    fn an_empty_clipboard_cannot_paste() {
        let clipboard = Clipboard::new();
        assert!(clipboard.is_empty());
        assert!(!clipboard.can_paste());
        assert_eq!(clipboard.intent(), None);
        assert_eq!(clipboard.source(), None);
    }

    #[test]
    fn copy_keeps_the_content_for_repeated_pastes() {
        let mut clipboard = Clipboard::new();
        clipboard.copy(source_target(), sample_entries());
        assert!(clipboard.can_paste());
        assert_eq!(clipboard.intent(), Some(ClipboardIntent::Copy));
        assert_eq!(clipboard.entries().len(), 2);

        // A finished copy paste keeps the content so the next paste repeats it.
        assert!(!clipboard.paste_finished(true));
        assert!(clipboard.can_paste());
    }

    #[test]
    fn a_successful_cut_paste_clears_the_clipboard() {
        let mut clipboard = Clipboard::new();
        clipboard.cut(source_target(), sample_entries());
        assert_eq!(clipboard.intent(), Some(ClipboardIntent::Cut));

        assert!(clipboard.paste_finished(true));
        assert!(clipboard.is_empty());
        assert!(!clipboard.can_paste());
    }

    #[test]
    fn a_cancelled_or_failed_cut_paste_keeps_the_mark() {
        let mut clipboard = Clipboard::new();
        clipboard.cut(source_target(), sample_entries());

        assert!(!clipboard.paste_finished(false), "failure keeps the cut");
        assert!(clipboard.can_paste());
        assert_eq!(clipboard.intent(), Some(ClipboardIntent::Cut));
    }

    #[test]
    fn a_new_copy_or_cut_replaces_the_previous_content() {
        let mut clipboard = Clipboard::new();
        clipboard.copy(source_target(), sample_entries());
        let replacement = vec![entry("替换.txt", 3)];
        clipboard.cut(source_target(), replacement.clone());

        assert_eq!(clipboard.entries(), replacement.as_slice());
        assert_eq!(clipboard.intent(), Some(ClipboardIntent::Cut));
    }

    #[test]
    fn an_empty_selection_clears_the_clipboard() {
        let mut clipboard = Clipboard::new();
        clipboard.copy(source_target(), sample_entries());

        clipboard.cut(source_target(), Vec::new());
        assert!(clipboard.is_empty(), "an empty selection stores nothing");
        assert!(!clipboard.can_paste());
    }

    #[test]
    fn clipboard_entries_carry_names_and_identifiers_only() {
        // The clipboard state holds logical identifiers and entry names; the
        // paste bridges through the source directory plus the stored name, so
        // no path string belongs here. The assertion pins the fields the state
        // exposes: accessors return ids and names, never owned path text.
        let mut clipboard = Clipboard::new();
        clipboard.cut(source_target(), sample_entries());
        let held = clipboard.entries();
        assert_eq!(held[0].name.as_str(), "报告.txt");
        assert!(clipboard.source().is_some());
    }
}
