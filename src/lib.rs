// ============================================================================
// NORVA: Native Open-source Rust-based Virtual Access
// File: src/lib.rs
// Description: Core library crate for NORVA Browser subsystems.
// ============================================================================

/// Bookmark import and export.
pub mod bookmarks_io;
/// Browser runtime: windows, tabs, downloads and page actions.
pub mod browser;
/// Profile paths and secure-mode configuration.
pub mod config;
/// One SQLite database per concern.
pub mod db;
/// Content blocking, HTTPS upgrade and device permissions.
pub mod privacy;
/// Search engines, bang shortcuts and address-bar routing.
pub mod search;
/// GTK theme and internal `norva://` pages.
pub mod ui;
/// Small security-critical helpers.
pub mod util;
/// Password vault encryption.
pub mod vault;

pub use browser::NorvaBrowser;
pub use config::NorvaConfig;
