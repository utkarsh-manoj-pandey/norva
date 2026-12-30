// ============================================================================
// NORVA: Native Open-source Rust-based Virtual Access
// File: src/db/shields_db.rs
// Description: Dedicated SQLite database for Privacy Shields, filter list
//              subscriptions, custom domain rules, and block telemetry.
// ============================================================================

use chrono::Utc;
use rusqlite::{params, Connection, Result};
use serde::{Deserialize, Serialize};
use std::path::Path;
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::{Arc, Mutex};

/// Classification category for blocked telemetry, advertising, and tracking requests.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BlockCategory {
    Ad,
    Tracker,
    Fingerprinter,
    Cryptominer,
    TrackingParam,
}

impl BlockCategory {
    /// Returns the static lowercase string representation of this category.
    pub fn as_str(&self) -> &'static str {
        match self {
            BlockCategory::Ad => "ad",
            BlockCategory::Tracker => "tracker",
            BlockCategory::Fingerprinter => "fingerprinter",
            BlockCategory::Cryptominer => "cryptominer",
            BlockCategory::TrackingParam => "tracking_param",
        }
    }

    /// Parses a string into a known BlockCategory variant.
    pub fn from_str(s: &str) -> Self {
        match s {
            "tracker" => BlockCategory::Tracker,
            "fingerprinter" => BlockCategory::Fingerprinter,
            "cryptominer" => BlockCategory::Cryptominer,
            "tracking_param" => BlockCategory::TrackingParam,
            _ => BlockCategory::Ad,
        }
    }
}

/// A logged block event representing a neutralized surveillance attempt.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BlockedEvent {
    pub id: i64,
    pub category: BlockCategory,
    pub blocked_domain: String,
    pub page_domain: String,
    pub timestamp: String,
}

/// A filter list subscription or imported local list stored in `privacy_shields.db`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FilterListEntry {
    pub id: String,
    pub name: String,
    /// `https://` subscription URL, or `local` for an imported file.
    pub url: String,
    /// One of `ad`, `tracker`, `annoyance`, or `custom`.
    pub category: String,
    pub enabled: bool,
    pub rule_count: i64,
    pub last_updated: Option<String>,
    pub etag: Option<String>,
    pub last_modified: Option<String>,
    pub last_error: Option<String>,
}

/// Real-time aggregate statistics of privacy shields.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ShieldStats {
    pub total_ads_blocked: i64,
    pub total_trackers_blocked: i64,
    pub total_fingerprinters_blocked: i64,
    #[serde(default)]
    pub total_cryptominers_blocked: i64,
    pub total_params_stripped: i64,
    pub total_all_time: i64,
    pub estimated_bandwidth_saved_kb: i64,
}

/// Built-in default HTTPS filter list subscriptions.
/// Updates only run when the user triggers them or enables daily auto-updates.
pub const DEFAULT_FILTER_LISTS: &[(&str, &str, &str, &str, bool)] = &[
    (
        "easylist",
        "EasyList",
        "https://easylist.to/easylist/easylist.txt",
        "ad",
        true,
    ),
    (
        "easyprivacy",
        "EasyPrivacy",
        "https://easylist.to/easylist/easyprivacy.txt",
        "tracker",
        true,
    ),
    (
        "peterlowe",
        "Peter Lowe's Ad & Tracking List",
        "https://pgl.yoyo.org/adservers/serverlist.php?hostformat=hosts&showintro=0&mimetype=plaintext",
        "ad",
        true,
    ),
    (
        "cookiemonster",
        "EasyList Cookie Notices",
        "https://secure.fanboy.co.nz/fanboy-cookiemonster.txt",
        "annoyance",
        false,
    ),
];

/// Dedicated Privacy Shields Database Manager with In-Memory Atomic Counters.
#[derive(Clone)]
pub struct ShieldsDatabase {
    conn: Arc<Mutex<Connection>>,
    cached_ads: Arc<AtomicI64>,
    cached_trackers: Arc<AtomicI64>,
    cached_fingerprinters: Arc<AtomicI64>,
    cached_miners: Arc<AtomicI64>,
    cached_params: Arc<AtomicI64>,
}

impl ShieldsDatabase {
    /// Opens or initializes the privacy shields database with WAL mode and preloaded counters.
    pub fn new(path: &Path) -> Result<Self> {
        let conn = Connection::open(path)?;

        conn.execute_batch(
            "PRAGMA journal_mode = WAL;
             PRAGMA synchronous = NORMAL;
             PRAGMA foreign_keys = ON;
             PRAGMA temp_store = MEMORY;
             PRAGMA cache_size = -2000;
             PRAGMA busy_timeout = 5000;",
        )?;

        conn.execute(
            "CREATE TABLE IF NOT EXISTS blocked_events (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                category TEXT NOT NULL,
                blocked_domain TEXT NOT NULL,
                page_domain TEXT NOT NULL,
                timestamp TEXT NOT NULL
            );",
            [],
        )?;

        conn.execute(
            "CREATE TABLE IF NOT EXISTS custom_shield_rules (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                domain TEXT UNIQUE NOT NULL,
                action TEXT NOT NULL,
                created_at TEXT NOT NULL
            );",
            [],
        )?;

        conn.execute(
            "CREATE TABLE IF NOT EXISTS shield_settings (
                key TEXT PRIMARY KEY,
                value TEXT NOT NULL
            );",
            [],
        )?;

        conn.execute(
            "CREATE TABLE IF NOT EXISTS filter_lists (
                id TEXT PRIMARY KEY,
                name TEXT NOT NULL,
                url TEXT NOT NULL,
                category TEXT NOT NULL,
                enabled INTEGER NOT NULL DEFAULT 1,
                rule_count INTEGER NOT NULL DEFAULT 0,
                last_updated TEXT,
                etag TEXT,
                last_modified TEXT,
                last_error TEXT
            );",
            [],
        )?;

        conn.execute(
            "CREATE INDEX IF NOT EXISTS idx_blocked_cat ON blocked_events(category);",
            [],
        )?;

        conn.execute(
            "CREATE INDEX IF NOT EXISTS idx_blocked_time ON blocked_events(timestamp DESC);",
            [],
        )?;

        let defaults = [
            ("adblock_enabled", "true"),
            ("tracker_protection", "true"),
            ("fingerprint_defense", "true"),
            ("strip_tracking_params", "true"),
            ("cosmetic_filtering", "true"),
            ("auto_update_filters", "false"),
        ];

        for (k, v) in defaults {
            conn.execute(
                "INSERT OR IGNORE INTO shield_settings (key, value) VALUES (?, ?)",
                params![k, v],
            )?;
        }

        for &(id, name, url, category, enabled) in DEFAULT_FILTER_LISTS {
            conn.execute(
                "INSERT OR IGNORE INTO filter_lists (id, name, url, category, enabled)
                 VALUES (?1, ?2, ?3, ?4, ?5)",
                params![id, name, url, category, enabled as i64],
            )?;
        }

        let mut initial_ads = 0i64;
        let mut initial_trackers = 0i64;
        let mut initial_fps = 0i64;
        let mut initial_miners = 0i64;
        let mut initial_params = 0i64;

        if let Ok(mut stmt) = conn.prepare("SELECT category, COUNT(*) FROM blocked_events GROUP BY category") {
            if let Ok(rows) = stmt.query_map([], |row| {
                let cat: String = row.get(0)?;
                let count: i64 = row.get(1)?;
                Ok((cat, count))
            }) {
                for item in rows.flatten() {
                    match item.0.as_str() {
                        "ad" => initial_ads = item.1,
                        "tracker" => initial_trackers = item.1,
                        "fingerprinter" => initial_fps = item.1,
                        "cryptominer" => initial_miners = item.1,
                        "tracking_param" => initial_params = item.1,
                        _ => {}
                    }
                }
            }
        }

        Ok(Self {
            conn: Arc::new(Mutex::new(conn)),
            cached_ads: Arc::new(AtomicI64::new(initial_ads)),
            cached_trackers: Arc::new(AtomicI64::new(initial_trackers)),
            cached_fingerprinters: Arc::new(AtomicI64::new(initial_fps)),
            cached_miners: Arc::new(AtomicI64::new(initial_miners)),
            cached_params: Arc::new(AtomicI64::new(initial_params)),
        })
    }

    /// Records a blocked ad, tracker, cryptominer, fingerprinter, or stripped parameter.
    pub fn record_block(&self, category: BlockCategory, blocked_domain: &str, page_domain: &str) -> Result<()> {
        match category {
            BlockCategory::Ad => self.cached_ads.fetch_add(1, Ordering::Relaxed),
            BlockCategory::Tracker => self.cached_trackers.fetch_add(1, Ordering::Relaxed),
            BlockCategory::Fingerprinter => self.cached_fingerprinters.fetch_add(1, Ordering::Relaxed),
            BlockCategory::Cryptominer => self.cached_miners.fetch_add(1, Ordering::Relaxed),
            BlockCategory::TrackingParam => self.cached_params.fetch_add(1, Ordering::Relaxed),
        };

        let conn = self.conn.lock().unwrap();
        let now = Utc::now().to_rfc3339();

        conn.execute(
            "INSERT INTO blocked_events (category, blocked_domain, page_domain, timestamp)
             VALUES (?, ?, ?, ?)",
            params![category.as_str(), blocked_domain, page_domain, now],
        )?;

        Ok(())
    }

    /// Retrieves aggregate shield metrics in O(1) time from atomic counters.
    pub fn get_stats(&self) -> Result<ShieldStats> {
        let ads = self.cached_ads.load(Ordering::Relaxed);
        let trackers = self.cached_trackers.load(Ordering::Relaxed);
        let fingerprinters = self.cached_fingerprinters.load(Ordering::Relaxed);
        let miners = self.cached_miners.load(Ordering::Relaxed);
        let params = self.cached_params.load(Ordering::Relaxed);

        let total = ads + trackers + fingerprinters + miners + params;
        let estimated_kb = total * 52;

        Ok(ShieldStats {
            total_ads_blocked: ads,
            total_trackers_blocked: trackers,
            total_fingerprinters_blocked: fingerprinters,
            total_cryptominers_blocked: miners,
            total_params_stripped: params,
            total_all_time: total,
            estimated_bandwidth_saved_kb: estimated_kb,
        })
    }

    /// Retrieves the most recent blocked events.
    pub fn get_recent_blocks(&self, limit: usize) -> Result<Vec<BlockedEvent>> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(
            "SELECT id, category, blocked_domain, page_domain, timestamp
             FROM blocked_events
             ORDER BY id DESC
             LIMIT ?",
        )?;

        let rows = stmt.query_map([limit as i64], |row| {
            let cat_str: String = row.get(1)?;
            Ok(BlockedEvent {
                id: row.get(0)?,
                category: BlockCategory::from_str(&cat_str),
                blocked_domain: row.get(2)?,
                page_domain: row.get(3)?,
                timestamp: row.get(4)?,
            })
        })?;

        let mut events = Vec::new();
        for r in rows {
            events.push(r?);
        }

        Ok(events)
    }

    /// Deletes the block log and resets all in-memory counters.
    pub fn clear_events(&self) -> Result<()> {
        let conn = self.conn.lock().unwrap();
        conn.execute("DELETE FROM blocked_events;", [])?;
        for counter in [
            &self.cached_ads,
            &self.cached_trackers,
            &self.cached_fingerprinters,
            &self.cached_miners,
            &self.cached_params,
        ] {
            counter.store(0, Ordering::Relaxed);
        }
        Ok(())
    }

    /// Sets or updates a custom domain rule (`block` or `allow`).
    pub fn set_custom_rule(&self, domain: &str, action: &str) -> Result<()> {
        let domain = domain.trim().trim_start_matches("*.").trim_end_matches('.').to_ascii_lowercase();
        let action = if action == "allow" { "allow" } else { "block" };
        let conn = self.conn.lock().unwrap();
        let now = Utc::now().to_rfc3339();

        conn.execute(
            "INSERT INTO custom_shield_rules (domain, action, created_at)
             VALUES (?, ?, ?)
             ON CONFLICT(domain) DO UPDATE SET action = excluded.action, created_at = excluded.created_at",
            params![domain, action, now],
        )?;

        Ok(())
    }

    /// Retrieves all custom domain rules.
    pub fn get_custom_rules(&self) -> Result<Vec<(String, String)>> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare("SELECT domain, action FROM custom_shield_rules ORDER BY domain ASC")?;
        let rows = stmt.query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?;

        let mut rules = Vec::new();
        for r in rows {
            rules.push(r?);
        }
        Ok(rules)
    }

    /// Deletes a custom domain rule.
    pub fn delete_custom_rule(&self, domain: &str) -> Result<()> {
        let conn = self.conn.lock().unwrap();
        conn.execute("DELETE FROM custom_shield_rules WHERE domain = ?", [domain.trim().to_ascii_lowercase()])?;
        Ok(())
    }

    /// Updates a shield toggle setting.
    pub fn set_setting(&self, key: &str, value: &str) -> Result<()> {
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "INSERT INTO shield_settings (key, value) VALUES (?, ?)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            params![key, value],
        )?;
        Ok(())
    }

    /// Retrieves a shield toggle setting.
    pub fn get_setting(&self, key: &str) -> Result<Option<String>> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare("SELECT value FROM shield_settings WHERE key = ?")?;
        let mut rows = stmt.query([key])?;
        if let Some(row) = rows.next()? {
            Ok(Some(row.get(0)?))
        } else {
            Ok(None)
        }
    }

    /// Boolean helper for shield settings.
    pub fn is_enabled(&self, key: &str, default: bool) -> bool {
        self.get_setting(key)
            .ok()
            .flatten()
            .map_or(default, |v| v == "true")
    }

    /// Returns all configured filter lists, built-in first then custom.
    pub fn get_filter_lists(&self) -> Result<Vec<FilterListEntry>> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(
            "SELECT id, name, url, category, enabled, rule_count, last_updated, etag, last_modified, last_error
             FROM filter_lists
             ORDER BY CASE id
                 WHEN 'easylist' THEN 0
                 WHEN 'easyprivacy' THEN 1
                 WHEN 'peterlowe' THEN 2
                 WHEN 'cookiemonster' THEN 3
                 ELSE 4
             END, name ASC",
        )?;

        let rows = stmt.query_map([], |row| {
            Ok(FilterListEntry {
                id: row.get(0)?,
                name: row.get(1)?,
                url: row.get(2)?,
                category: row.get(3)?,
                enabled: row.get::<_, i64>(4)? != 0,
                rule_count: row.get(5)?,
                last_updated: row.get(6)?,
                etag: row.get(7)?,
                last_modified: row.get(8)?,
                last_error: row.get(9)?,
            })
        })?;

        let mut lists = Vec::new();
        for r in rows {
            lists.push(r?);
        }
        Ok(lists)
    }

    /// Adds or updates a filter list subscription or local import.
    pub fn upsert_filter_list(&self, id: &str, name: &str, url: &str, category: &str, enabled: bool) -> Result<()> {
        let category = match category {
            "ad" | "tracker" | "annoyance" | "custom" => category,
            _ => "ad",
        };
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "INSERT INTO filter_lists (id, name, url, category, enabled)
             VALUES (?1, ?2, ?3, ?4, ?5)
             ON CONFLICT(id) DO UPDATE SET
                 name = excluded.name,
                 url = excluded.url,
                 category = excluded.category,
                 enabled = excluded.enabled",
            params![id, name, url, category, enabled as i64],
        )?;
        Ok(())
    }

    /// Enables or disables a filter list.
    pub fn set_filter_list_enabled(&self, id: &str, enabled: bool) -> Result<()> {
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "UPDATE filter_lists SET enabled = ?1 WHERE id = ?2",
            params![enabled as i64, id],
        )?;
        Ok(())
    }

    /// Deletes a custom filter list (built-in subscriptions cannot be deleted, only disabled).
    pub fn delete_filter_list(&self, id: &str) -> Result<bool> {
        if DEFAULT_FILTER_LISTS.iter().any(|(d, ..)| *d == id) {
            return Ok(false);
        }
        let conn = self.conn.lock().unwrap();
        let rows = conn.execute("DELETE FROM filter_lists WHERE id = ?1", [id])?;
        Ok(rows > 0)
    }

    /// Records a successful filter list download or local import.
    pub fn record_filter_success(
        &self,
        id: &str,
        rule_count: i64,
        etag: Option<&str>,
        last_modified: Option<&str>,
    ) -> Result<()> {
        let conn = self.conn.lock().unwrap();
        let now = Utc::now().to_rfc3339();
        conn.execute(
            "UPDATE filter_lists
             SET rule_count = ?1,
                 last_updated = ?2,
                 etag = COALESCE(?3, etag),
                 last_modified = COALESCE(?4, last_modified),
                 last_error = NULL
             WHERE id = ?5",
            params![rule_count, now, etag, last_modified, id],
        )?;
        Ok(())
    }

    /// Records a filter list timestamp refresh after HTTP 304 Not Modified.
    pub fn record_filter_unchanged(&self, id: &str) -> Result<()> {
        let conn = self.conn.lock().unwrap();
        let now = Utc::now().to_rfc3339();
        conn.execute(
            "UPDATE filter_lists SET last_updated = ?1, last_error = NULL WHERE id = ?2",
            params![now, id],
        )?;
        Ok(())
    }

    /// Records a failed update attempt without overwriting the previous good cache.
    pub fn record_filter_error(&self, id: &str, error: &str) -> Result<()> {
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "UPDATE filter_lists SET last_error = ?1 WHERE id = ?2",
            params![error, id],
        )?;
        Ok(())
    }
}
