//! Pure view logic: selection, key bindings, columns, and layout math.
//! No GPUI dependency; ordinary `cargo test` runs without a window.

pub mod bubble;
pub mod clipboard;
pub mod history;
pub mod keybinding;
pub mod marquee;
pub mod navigation;
pub mod selection;
pub mod sort;
pub mod window;
