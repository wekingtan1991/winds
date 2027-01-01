//! Context menus (WND-44): the popup layer base.
//!
//! Menus are fully drawn with the component library's `PopupMenu`; nothing
//! consumes Windows shell context-menu extensions (ADR-0002 red line). Menu
//! content follows the selection: selected entries act on the selection,
//! the empty area acts on the directory. Command execution lands with the
//! consuming tickets; the base opens, navigates and closes by keyboard and
//! records the last executed command for probes and tests.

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
        MenuNewFolder,
        MenuNewFile,
        MenuRefresh,
        MenuUndoEntry,
        MenuCopyEntry,
        MenuCutEntry,
        MenuPasteEntry,
    ]
);

/// Commands the context menu offers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MenuCommand {
    /// Open the selected entry (handler lands with the open ticket).
    OpenEntry,
    /// Rename the selected entry (handler lands with the inline editor).
    RenameEntry,
    /// Delete the selected entry through the medium policy (WND-141).
    DeleteEntry,
    /// Copy the selected entries into the window clipboard.
    CopyEntry,
    /// Cut the selected entries into the window clipboard.
    CutEntry,
    /// Paste the clipboard content into the current directory; offered only
    /// while the clipboard holds content.
    PasteEntry,
    /// Create a folder in the current directory.
    NewFolder,
    /// Create a file in the current directory.
    NewFile,
    /// Refresh the current directory.
    Refresh,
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
            Self::CopyEntry => "menu.copy",
            Self::CutEntry => "menu.cut",
            Self::PasteEntry => "menu.paste",
            Self::NewFolder => "menu.new_folder",
            Self::NewFile => "menu.new_file",
            Self::Refresh => "menu.refresh",
            Self::UndoEntry => "menu.undo",
        }
    }

    /// Stable probe key of the command, locale-independent.
    pub fn probe_key(self) -> &'static str {
        match self {
            Self::OpenEntry => "open",
            Self::RenameEntry => "rename",
            Self::DeleteEntry => "delete",
            Self::CopyEntry => "copy",
            Self::CutEntry => "cut",
            Self::PasteEntry => "paste",
            Self::NewFolder => "newFolder",
            Self::NewFile => "newFile",
            Self::Refresh => "refresh",
            Self::UndoEntry => "undo",
        }
    }

    fn action(self) -> Box<dyn gpui::Action> {
        match self {
            Self::OpenEntry => Box::new(MenuOpenEntry),
            Self::RenameEntry => Box::new(MenuRenameEntry),
            Self::DeleteEntry => Box::new(MenuDeleteEntry),
            Self::CopyEntry => Box::new(MenuCopyEntry),
            Self::CutEntry => Box::new(MenuCutEntry),
            Self::PasteEntry => Box::new(MenuPasteEntry),
            Self::NewFolder => Box::new(MenuNewFolder),
            Self::NewFile => Box::new(MenuNewFile),
            Self::Refresh => Box::new(MenuRefresh),
            Self::UndoEntry => Box::new(MenuUndoEntry),
        }
    }
}

/// The content of one context menu, derived from the selection state.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContextMenuPlan {
    /// Commands the menu offers, in display order.
    pub commands: Vec<MenuCommand>,
}

impl ContextMenuPlan {
    /// Menu content for the current selection state: entries act on the
    /// selection, the empty area acts on the directory. Paste appears only
    /// while the window clipboard holds content (`can_paste`).
    pub fn for_selection(selected: bool, can_paste: bool) -> Self {
        let mut commands = if selected {
            vec![
                MenuCommand::OpenEntry,
                MenuCommand::CopyEntry,
                MenuCommand::CutEntry,
                MenuCommand::RenameEntry,
                MenuCommand::DeleteEntry,
            ]
        } else {
            vec![
                MenuCommand::NewFolder,
                MenuCommand::NewFile,
                MenuCommand::Refresh,
            ]
        };
        if can_paste {
            commands.push(MenuCommand::PasteEntry);
        }
        commands.push(MenuCommand::UndoEntry);
        Self { commands }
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
    /// into the page's action path.
    pub fn build_menu(
        &self,
        catalogs: &Catalogs,
        action_context: FocusHandle,
        window: &mut Window,
        cx: &mut App,
    ) -> Entity<PopupMenu> {
        let commands = self.commands.clone();
        PopupMenu::build(window, cx, move |menu, _, _| {
            let mut menu = menu.action_context(action_context);
            for (index, command) in commands.iter().enumerate() {
                if index > 0 {
                    menu = menu.separator();
                }
                menu = menu.menu(
                    catalogs.resolve(command.locale_key(), &[]),
                    command.action(),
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
