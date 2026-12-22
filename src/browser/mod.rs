// ============================================================================
// NORVA: Native Open-source Rust-based Virtual Access
// File: src/browser/mod.rs
// Description: Browser runtime, built directly on GTK and WebKitGTK.
// ============================================================================

mod actions;
mod app;
mod bookmarks_ui;
mod menus;
mod omnibox;
mod scripts;
mod switcher;
mod tab;
mod tools;
mod vault_ui;
mod widgets;
mod window;

pub use app::NorvaBrowser;
