// ============================================================================
// NORVA: Native Open-source Rust-based Virtual Access
// File: src/config.rs
// Description: Profile path manager and filesystem isolator.
// ============================================================================

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;

/// Where every NORVA artifact lives.
///
/// In secure mode each database path is SQLite's `:memory:`, so nothing from the
/// session reaches disk.
#[derive(Debug, Clone)]
pub struct NorvaConfig {
    pub profile_dir: PathBuf,
    pub history_db_path: PathBuf,
    pub permissions_db_path: PathBuf,
    pub shields_db_path: PathBuf,
    pub settings_db_path: PathBuf,
    pub bookmarks_db_path: PathBuf,
    pub downloads_db_path: PathBuf,
    pub passwords_db_path: PathBuf,
    /// Cookies and site storage.
    pub web_data_dir: PathBuf,
    /// HTTP cache.
    pub web_cache_dir: PathBuf,
    /// Compiled content-blocking rules (no user data).
    pub filter_dir: PathBuf,
    pub secure_mode: bool,
}

impl NorvaConfig {
    /// Resolves the XDG profile and locks it to the current user.
    pub fn init(secure_mode: bool) -> Self {
        let base = dirs::data_dir().unwrap_or_else(|| PathBuf::from(".")).join("norva");
        let db_dir = base.join("databases");
        let web_data_dir = base.join("web_data");
        let web_cache_dir = base.join("cache");

        let filter_dir = if secure_mode {
            let dir = dirs::runtime_dir()
                .unwrap_or_else(std::env::temp_dir)
                .join(format!("norva-{}", std::process::id()));
            let _ = fs::create_dir_all(&dir);
            let _ = fs::set_permissions(&dir, fs::Permissions::from_mode(0o700));
            dir
        } else {
            let filter_dir = base.join("filters");
            for dir in [&base, &db_dir, &web_data_dir, &web_cache_dir, &filter_dir] {
                let _ = fs::create_dir_all(dir);
                let _ = fs::set_permissions(dir, fs::Permissions::from_mode(0o700));
            }
            filter_dir
        };

        let db = |name: &str| {
            if secure_mode { PathBuf::from(":memory:") } else { db_dir.join(name) }
        };

        Self {
            history_db_path: db("history.db"),
            permissions_db_path: db("permissions.db"),
            shields_db_path: db("privacy_shields.db"),
            settings_db_path: db("settings.db"),
            bookmarks_db_path: db("bookmarks.db"),
            downloads_db_path: db("downloads.db"),
            passwords_db_path: db("passwords.db"),
            profile_dir: base,
            web_data_dir,
            web_cache_dir,
            filter_dir,
            secure_mode,
        }
    }

    #[inline]
    pub fn is_secure_mode(&self) -> bool {
        self.secure_mode
    }
}
