//! View-layer skeleton: theme, regions, tables, pages, dialogs, menus and test control.

pub mod dialogs;
pub mod menus;
pub mod pages;
pub mod regions;
pub mod tables;
pub mod test_control;
pub mod theme;

#[cfg(test)]
mod tests;

/// Describes the placeholder areas until the host integration phase fills them.
pub fn describe_areas() -> [&'static str; 6] {
    [
        regions::describe(),
        tables::describe(),
        pages::describe(),
        dialogs::describe(),
        menus::describe(),
        test_control::describe(),
    ]
}
