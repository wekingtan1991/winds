//! View-layer modules: theme, locale catalogs, regions, tables, cards, pages, dialogs, menus and test control.

pub mod cards;
pub mod dialogs;
pub mod i18n;
pub mod keys;
pub mod menus;
pub mod pages;
pub mod regions;
pub mod tables;
pub mod test_control;
pub mod theme;

#[cfg(test)]
mod selection_tests;
#[cfg(test)]
mod sort_tests;
#[cfg(test)]
mod tests;
