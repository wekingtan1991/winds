//! Context menus (WND-44 base, WND-137 target model): the popup layer.
//!
//! Menus are fully drawn with the component library's `PopupMenu`; nothing
//! consumes Windows shell context-menu extensions (ADR-0002 red line). The
//! menu content is a pure model derived from the target kind (single file,
//! single folder, multi selection within or beyond the batch-open limit, or
//! the background directory), the delete grading of the current medium and
//! the Shift variant. The view renders the model and dispatches command ids
//! back; conditions that are not met gray the item out instead of hiding it,
//! and capabilities that have not landed (open-with associations, new-tab
//! opening, sort submenu) are never rendered. The base opens, navigates and
//! closes by keyboard and records the last executed command for probes and
//! tests.

use gpui::{
    Anchor, AnyElement, App, Entity, FocusHandle, IntoElement, ParentElement, Pixels, Point,
    Window, anchored, deferred, px,
};
use gpui_kit::actions;
use gpui_kit::base::{POPUP_PRIORITY, layer_priority};
use gpui_kit::component::menu::PopupMenu;

use super::i18n::Catalogs;

actions!(
    winds,
    [
        MenuOpenEntry,
        MenuRenameEntry,
        MenuDeleteEntry,
        MenuDeleteEntryPermanent,
        MenuNewFolder,
        MenuNewFile,
        MenuRefresh,
        MenuUndoEntry,
        MenuCopyEntry,
        MenuCutEntry,
        MenuPasteEntry,
        MenuSelectAll,
    ]
);

/// Selected-entry count at or below which the menu still offers batch open
/// (WND-137); the design table fixes the limit at five.
pub const OPEN_SELECTION_LIMIT: usize = 5;

/// What the menu acts on, derived from the selection snapshot (WND-137).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MenuTargetKind {
    /// Exactly one selected file.
    SingleFile,
    /// Exactly one selected folder. The folder model never grows the
    /// open-with submenu or a new-tab entry.
    SingleFolder,
    /// Several selected entries, within the batch-open limit.
    MultiWithinOpenLimit,
    /// Several selected entries beyond the batch-open limit; open is grayed.
    MultiOverOpenLimit,
    /// No selection: the menu acts on the background directory.
    Background,
}

impl MenuTargetKind {
    /// Stable probe key of the target kind, locale-independent.
    pub fn probe_key(self) -> &'static str {
        match self {
            Self::SingleFile => "singleFile",
            Self::SingleFolder => "singleFolder",
            Self::MultiWithinOpenLimit => "multiWithin",
            Self::MultiOverOpenLimit => "multiOver",
            Self::Background => "background",
        }
    }
}

/// Delete items the medium policy allows in the menu (WND-137).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeleteGrade {
    /// The medium keeps recycle-bin semantics: the plain menu offers delete,
    /// and only the Shift variant adds permanent delete.
    RecycleBin,
    /// The medium has no recycle bin: only permanent delete is offered, in
    /// every variant.
    PermanentOnly,
}

/// Commands the context menu offers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MenuCommand {
    /// Open the selected entry (handler lands with the open ticket).
    OpenEntry,
    /// Rename the selected entry (handler lands with the inline editor).
    RenameEntry,
    /// Delete the selected entries through the recycle bin; the plain-menu
    /// delete of a recycle-capable medium.
    DeleteEntry,
    /// Delete the selected entries permanently behind the strong confirm
    /// (WND-138); the Shift-variant item and the only delete of a medium
    /// without recycle-bin semantics.
    PermanentDeleteEntry,
    /// Copy the selected entries into the window clipboard.
    CopyEntry,
    /// Cut the selected entries into the window clipboard.
    CutEntry,
    /// Paste the clipboard content into the current directory.
    PasteEntry,
    /// Create a folder in the current directory.
    NewFolder,
    /// Create a file in the current directory.
    NewFile,
    /// Refresh the current directory.
    Refresh,
    /// Select every loaded entry of the current directory.
    SelectAll,
    /// Roll back the newest undoable operation of this window (WND-141).
    UndoEntry,
}

impl MenuCommand {
    /// Locale key of the command label.
    pub fn locale_key(self) -> &'static str {
        match self {
            Self::OpenEntry => "menu.open",
            Self::RenameEntry => "menu.rename",
            Self::DeleteEntry => "menu.delete",
            Self::PermanentDeleteEntry => "menu.delete_permanent",
            Self::CopyEntry => "menu.copy",
            Self::CutEntry => "menu.cut",
            Self::PasteEntry => "menu.paste",
            Self::NewFolder => "menu.new_folder",
            Self::NewFile => "menu.new_file",
            Self::Refresh => "menu.refresh",
            Self::SelectAll => "menu.select_all",
            Self::UndoEntry => "menu.undo",
        }
    }

    /// Stable probe key of the command, locale-independent.
    pub fn probe_key(self) -> &'static str {
        match self {
            Self::OpenEntry => "open",
            Self::RenameEntry => "rename",
            Self::DeleteEntry => "delete",
            Self::PermanentDeleteEntry => "deletePermanent",
            Self::CopyEntry => "copy",
            Self::CutEntry => "cut",
            Self::PasteEntry => "paste",
            Self::NewFolder => "newFolder",
            Self::NewFile => "newFile",
            Self::Refresh => "refresh",
            Self::SelectAll => "selectAll",
            Self::UndoEntry => "undo",
        }
    }

    fn action(self) -> Box<dyn gpui::Action> {
        match self {
            Self::OpenEntry => Box::new(MenuOpenEntry),
            Self::RenameEntry => Box::new(MenuRenameEntry),
            Self::DeleteEntry => Box::new(MenuDeleteEntry),
            Self::PermanentDeleteEntry => Box::new(MenuDeleteEntryPermanent),
            Self::CopyEntry => Box::new(MenuCopyEntry),
            Self::CutEntry => Box::new(MenuCutEntry),
            Self::PasteEntry => Box::new(MenuPasteEntry),
            Self::NewFolder => Box::new(MenuNewFolder),
            Self::NewFile => Box::new(MenuNewFile),
            Self::Refresh => Box::new(MenuRefresh),
            Self::SelectAll => Box::new(MenuSelectAll),
            Self::UndoEntry => Box::new(MenuUndoEntry),
        }
    }

    /// Whether this command opens a new visual group, so the builder puts a
    /// separator before it when it is not the first item. Groups follow the
    /// design table: main commands, edit commands, bottom actions.
    fn starts_group(self, target: MenuTargetKind) -> bool {
        match target {
            MenuTargetKind::Background => {
                matches!(self, Self::PasteEntry | Self::Refresh)
            }
            // The edit group opens with cut: the design table lists cut,
            // copy and rename in that order.
            _ => matches!(
                self,
                Self::CutEntry | Self::DeleteEntry | Self::PermanentDeleteEntry
            ),
        }
    }
}

/// The content of one context menu, derived from the target model (WND-137).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContextMenuPlan {
    /// What the menu acts on.
    pub target: MenuTargetKind,
    /// Commands the menu offers, in display order. Grayed commands stay in
    /// this list so keyboard navigation and probes see the full structure.
    pub commands: Vec<MenuCommand>,
    /// Commands that render grayed out and are skipped by keyboard
    /// navigation, because their enabling condition is not met.
    pub disabled: Vec<MenuCommand>,
}

impl ContextMenuPlan {
    /// Menu content for `target` under `delete` grading (WND-137).
    ///
    /// `shift_variant` marks the Shift+right-click menu of a recycle-capable
    /// medium, which additionally offers permanent delete; a medium without
    /// recycle-bin semantics offers permanent delete in every variant.
    /// Paste and undo always render in the background menu and gray out when
    /// `can_paste` / `can_undo` are false. Items whose capability has not
    /// landed (open-with, new-tab, sort submenu) are absent everywhere.
    pub fn for_target(
        target: MenuTargetKind,
        delete: DeleteGrade,
        shift_variant: bool,
        can_paste: bool,
        can_undo: bool,
    ) -> Self {
        let mut commands = Vec::new();
        let mut disabled = Vec::new();
        match target {
            MenuTargetKind::SingleFile | MenuTargetKind::SingleFolder => {
                commands.extend([
                    MenuCommand::OpenEntry,
                    MenuCommand::CutEntry,
                    MenuCommand::CopyEntry,
                    MenuCommand::RenameEntry,
                ]);
            }
            MenuTargetKind::MultiWithinOpenLimit | MenuTargetKind::MultiOverOpenLimit => {
                // Batch rename is not drawn (design table); open stays in the
                // model and grays beyond the batch-open limit.
                commands.extend([
                    MenuCommand::OpenEntry,
                    MenuCommand::CutEntry,
                    MenuCommand::CopyEntry,
                ]);
                if target == MenuTargetKind::MultiOverOpenLimit {
                    disabled.push(MenuCommand::OpenEntry);
                }
            }
            MenuTargetKind::Background => {
                commands.extend([
                    MenuCommand::NewFolder,
                    MenuCommand::NewFile,
                    MenuCommand::PasteEntry,
                    MenuCommand::UndoEntry,
                    MenuCommand::Refresh,
                    MenuCommand::SelectAll,
                ]);
                if !can_paste {
                    disabled.push(MenuCommand::PasteEntry);
                }
                if !can_undo {
                    disabled.push(MenuCommand::UndoEntry);
                }
            }
        }
        if target != MenuTargetKind::Background {
            match delete {
                DeleteGrade::RecycleBin => {
                    commands.push(MenuCommand::DeleteEntry);
                    if shift_variant {
                        commands.push(MenuCommand::PermanentDeleteEntry);
                    }
                }
                DeleteGrade::PermanentOnly => {
                    commands.push(MenuCommand::PermanentDeleteEntry);
                }
            }
        }
        Self {
            target,
            commands,
            disabled,
        }
    }

    /// Probe keys of the commands, in menu order.
    pub fn probe_keys(&self) -> Vec<&'static str> {
        self.commands
            .iter()
            .map(|command| command.probe_key())
            .collect()
    }

    /// Builds the popup entity: locale labels, command actions and the page
    /// focus handle as the action context, so executing an item dispatches
    /// into the page's action path. Disabled commands render grayed out and
    /// the component skips them in keyboard navigation.
    pub fn build_menu(
        &self,
        catalogs: &Catalogs,
        action_context: FocusHandle,
        window: &mut Window,
        cx: &mut App,
    ) -> Entity<PopupMenu> {
        let commands = self.commands.clone();
        let disabled = self.disabled.clone();
        let target = self.target;
        PopupMenu::build(window, cx, move |menu, _, _| {
            let mut menu = menu.action_context(action_context);
            for (index, command) in commands.iter().enumerate() {
                if index > 0 && command.starts_group(target) {
                    menu = menu.separator();
                }
                let enabled = !disabled.contains(command);
                menu = menu.menu_with_enable(
                    catalogs.resolve(command.locale_key(), &[]),
                    command.action(),
                    enabled,
                );
            }
            menu
        })
    }
}

/// Wraps a popup entity in the deferred anchored overlay the page renders.
pub fn menu_overlay(menu: Entity<PopupMenu>, position: Point<Pixels>) -> AnyElement {
    deferred(
        anchored()
            .anchor(Anchor::TopLeft)
            .position(position)
            .snap_to_window_with_margin(px(8.0))
            .child(menu),
    )
    .with_priority(layer_priority(POPUP_PRIORITY))
    .into_any_element()
}

#[cfg(test)]
mod context_menu_tests;
