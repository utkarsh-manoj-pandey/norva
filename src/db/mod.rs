// ============================================================================
// NORVA: Native Open-source Rust-based Virtual Access
// File: src/db/mod.rs
// Description: Multi-Database Manager coordinating separate SQLite databases per use case.
// ============================================================================

pub mod bookmarks_db;
pub mod downloads_db;
pub mod history_db;
pub mod passwords_db;
pub mod permissions_db;
pub mod settings_db;
pub mod shields_db;

pub use bookmarks_db::{BookmarkEntry, BookmarksDatabase};
pub use downloads_db::{DownloadEntry, DownloadsDatabase};
pub use history_db::{HistoryDatabase, HistoryEntry, HistoryStats};
pub use passwords_db::{PasswordEntry, PasswordsDatabase};
pub use permissions_db::{PermissionAuditLog, PermissionPolicy, PermissionsDatabase, SitePermission};
pub use settings_db::{SearchEngineConfig, SettingsDatabase};
pub use shields_db::{BlockCategory, BlockedEvent, FilterListEntry, ShieldStats, ShieldsDatabase};

use crate::config::NorvaConfig;
use rusqlite::Result;
use std::sync::Arc;

/// Master Database Coordinator.
///
/// Each concern has its own SQLite file, so corruption or a purge in one
/// cannot damage another.
#[derive(Clone)]
pub struct DatabaseManager {
    pub history: Arc<HistoryDatabase>,
    pub permissions: Arc<PermissionsDatabase>,
    pub shields: Arc<ShieldsDatabase>,
    pub settings: Arc<SettingsDatabase>,
    pub bookmarks: Arc<BookmarksDatabase>,
    pub downloads: Arc<DownloadsDatabase>,
    pub passwords: Arc<PasswordsDatabase>,
}

impl DatabaseManager {
    /// Initializes every database according to the application configuration.
    ///
    /// In secure mode the configured paths are `:memory:`.
    pub fn init(config: &NorvaConfig) -> Result<Self> {
        let history = Arc::new(HistoryDatabase::new(
            &config.history_db_path,
            config.secure_mode,
        )?);

        let permissions = Arc::new(PermissionsDatabase::new(
            &config.permissions_db_path,
        )?);

        let shields = Arc::new(ShieldsDatabase::new(
            &config.shields_db_path,
        )?);

        let settings = Arc::new(SettingsDatabase::new(
            &config.settings_db_path,
        )?);

        let bookmarks = Arc::new(BookmarksDatabase::new(
            &config.bookmarks_db_path,
            config.secure_mode,
        )?);

        let downloads = Arc::new(DownloadsDatabase::new(
            &config.downloads_db_path,
            config.secure_mode,
        )?);

        let passwords = Arc::new(PasswordsDatabase::new(
            &config.passwords_db_path,
            config.secure_mode,
        )?);

        Ok(Self {
            history,
            permissions,
            shields,
            settings,
            bookmarks,
            downloads,
            passwords,
        })
    }
}
