// ============================================================================
// NORVA: Native Open-source Rust-based Virtual Access
// File: src/browser/app.rs
// Description: Process-wide state: WebKit contexts, content filters,
//              downloads, session and window lifecycle.
// ============================================================================

use std::cell::{Cell, RefCell};
use std::collections::BTreeSet;
use std::path::PathBuf;
use std::rc::{Rc, Weak};

use gtk::prelude::*;
use gtk::{gio, glib};
use webkit2gtk::SettingsExt as _;
use webkit2gtk::*;

use super::scripts;
use super::window::Window;
use crate::config::NorvaConfig;
use crate::db::DatabaseManager;
use crate::privacy::{AdBlockEngine, PermissionsManager, ShieldConfig, adblocker, filter_lists, filters};
use crate::search::QueryRouter;
use crate::ui::{icons, pages, theme};
use crate::util;
use crate::vault::Vault;

pub const HOME: &str = "norva://newtab";
pub const APP_ID: &str = "org.norva.Browser";

/// `(url, title, pinned)`.
type SavedTab = (String, String, bool);

fn restorable(url: &str) -> bool {
    util::is_web_url(url) || url.starts_with("norva://") || url.starts_with("file://")
}

/// Asks before reopening tabs, in case one of them caused the crash.
fn offer_restore(window: &Rc<Window>, session: &str) {
    let tabs: Vec<SavedTab> = serde_json::from_str(session).unwrap_or_default();
    let tabs: Vec<SavedTab> = tabs.into_iter().filter(|(url, _, pinned)| !pinned && restorable(url)).collect();
    let Some(tab) = window.active_tab() else { return };
    if tabs.is_empty() {
        return;
    }
    let weak = Rc::downgrade(window);
    let noun = if tabs.len() == 1 { "tab" } else { "tabs" };
    let text = format!("NORVA didn't shut down cleanly. Restore {} {noun}?", tabs.len());
    tab.ask(&text, &["No", "Restore"], None, true, move |choice, _| {
        if choice == Some(1)
            && let Some(window) = weak.upgrade()
        {
            for (url, title, _) in &tabs {
                window.open_lazy_tab(url, title, false);
            }
        }
    });
}

/// The browser process.
pub struct NorvaBrowser {
    config: NorvaConfig,
    initial_url: Option<String>,
}

impl NorvaBrowser {
    pub fn new(config: NorvaConfig, initial_url: Option<String>) -> Self {
        Self { config, initial_url }
    }

    /// Initializes GTK and storage, then runs until the last window closes.
    pub fn run(self) -> Result<(), Box<dyn std::error::Error>> {
        glib::set_prgname(Some("norva"));
        gtk::init()?;
        // Some displays report no DPI, which WebKit turns into a broken viewport.
        if let Some(screen) = gtk::gdk::Screen::default()
            && screen.resolution() <= 0.0
        {
            screen.set_resolution(96.0);
        }

        let secure = self.config.secure_mode;
        let filter_dir = self.config.filter_dir.clone();

        // One process per profile: a second launch hands its link to the first.
        // A secure session is always its own process.
        let unique = !secure && std::env::var_os("NORVA_NEW_INSTANCE").is_none();
        let flags = if unique { gio::ApplicationFlags::empty() } else { gio::ApplicationFlags::NON_UNIQUE };
        let application = gio::Application::new(Some(APP_ID), flags);
        let open = gio::SimpleAction::new("open", Some(glib::VariantTy::STRING));
        application.add_action(&open);
        if application.register(gio::Cancellable::NONE).is_ok() && application.is_remote() {
            application.activate_action("open", Some(&self.initial_url.unwrap_or_default().to_variant()));
            if let Some(connection) = application.dbus_connection() {
                connection.flush_sync(gio::Cancellable::NONE)?;
            }
            return Ok(());
        }

        let app = App::new(self.config)?;
        app.apply_theme();
        let weak = Rc::downgrade(&app);
        let weak = glib::thread_guard::ThreadGuard::new(weak);
        open.connect_activate(move |_, value| {
            let url = value.and_then(|v| v.get::<String>()).unwrap_or_default();
            if let Some(app) = weak.get_ref().upgrade() {
                app.open_from_outside(&url);
            }
        });
        app.start_memory_saver();
        app.start_filter_updater();
        // Ctrl+C, logout and shutdown are ordinary exits, not crashes.
        const SIGHUP: i32 = 1;
        const SIGINT: i32 = 2;
        const SIGTERM: i32 = 15;
        for signal in [SIGHUP, SIGINT, SIGTERM] {
            let weak = Rc::downgrade(&app);
            glib::unix_signal_add_local(signal, move || {
                if let Some(app) = weak.upgrade() {
                    app.quit();
                    // Backstop for a dialog `quit` cannot close, such as the desktop's file chooser.
                    let temporary = app.config.secure_mode.then(|| app.config.filter_dir.clone());
                    glib::timeout_add_seconds_local_once(5, move || {
                        if let Some(dir) = temporary {
                            let _ = std::fs::remove_dir_all(dir);
                        }
                        std::process::exit(0);
                    });
                }
                glib::ControlFlow::Break
            });
        }

        // The flag stays set if the process dies without quitting.
        let crashed = !secure && app.flag("running", false);
        app.set_pref("running", "true");
        let lost = app.pref("session", "[]");

        let initial = self.initial_url.map(|u| app.router.resolve(&u).into_url());
        // Nothing may load before the filters are in place.
        app.compile_filters(move |app| {
            let window = Window::new(&app, secure);
            if !secure {
                app.restore_session(&window);
            }
            match initial {
                Some(url) => {
                    window.open_tab(&url, true);
                }
                None if window.tabs.borrow().iter().all(|t| t.pinned.get()) => {
                    window.open_tab(HOME, true);
                }
                None => window.activate_last(),
            }
            window.present();
            if crashed {
                offer_restore(&window, &lost);
            }
        });
        gtk::main();

        if secure {
            let _ = std::fs::remove_dir_all(filter_dir);
        }
        Ok(())
    }
}

fn page_settings(javascript: bool) -> Settings {
    let settings = Settings::new();
    settings.set_enable_javascript_markup(javascript);
    settings.set_enable_developer_extras(true);
    settings.set_enable_smooth_scrolling(true);
    settings.set_enable_page_cache(true);
    settings.set_enable_back_forward_navigation_gestures(true);
    settings.set_enable_fullscreen(true);
    settings.set_enable_media_stream(true);
    settings.set_media_playback_requires_user_gesture(true);
    settings.set_javascript_can_open_windows_automatically(false);
    settings.set_javascript_can_access_clipboard(false);
    settings.set_allow_file_access_from_file_urls(false);
    settings.set_allow_universal_access_from_file_urls(false);
    settings.set_enable_dns_prefetching(false);
    settings
}

/// One file transfer, shown in the downloads popover.
pub struct Transfer {
    pub download: Download,
    pub private: bool,
    pub path: RefCell<PathBuf>,
    pub state: Cell<TransferState>,
    record: Cell<Option<i64>>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum TransferState {
    Active,
    Done,
    Failed,
}

impl Transfer {
    pub fn name(&self) -> String {
        self.path.borrow().file_name().map_or_else(|| "download".into(), |n| n.to_string_lossy().into_owned())
    }
}

pub struct App {
    pub config: NorvaConfig,
    pub db: DatabaseManager,
    pub router: QueryRouter,
    pub adblock: AdBlockEngine,
    pub permissions: PermissionsManager,
    pub vault: RefCell<Option<Vault>>,
    pub windows: RefCell<Vec<Rc<Window>>>,
    /// Recently closed normal tabs, newest last.
    pub closed: RefCell<Vec<String>>,
    pub transfers: RefCell<Vec<Rc<Transfer>>>,
    /// Hosts the user chose to open over plain HTTP, for this run only.
    insecure_hosts: RefCell<BTreeSet<String>>,
    /// Origins whose certificate failed; WebKit reports repeats less precisely.
    pub bad_certs: RefCell<BTreeSet<String>>,
    pub web_settings: Settings,
    /// The same, for sites where the user switched JavaScript off.
    pub web_settings_nojs: Settings,
    style: gtk::CssProvider,
    context: RefCell<Option<WebContext>>,
    private_context: RefCell<Option<WebContext>>,
    block_filters: RefCell<Vec<filters::Filter>>,
    https_filter: RefCell<Option<filters::Filter>>,
    compile_serial: Cell<u64>,
    pub filter_updating: Cell<bool>,
    pub filter_status: RefCell<Option<String>>,
    managers: RefCell<Vec<glib::WeakRef<UserContentManager>>>,
    seed: u32,
    next_id: Cell<u64>,
}

impl App {
    fn new(config: NorvaConfig) -> Result<Rc<Self>, Box<dyn std::error::Error>> {
        let db = DatabaseManager::init(&config)?;
        // One-time migration: carry legacy `settings.db` "fingerprint" toggle into `shields_db`.
        if db.settings.get_preference("fingerprint_migrated").ok().flatten().is_none() {
            if let Ok(Some(val)) = db.settings.get_preference("fingerprint") {
                let _ = db.shields.set_setting("fingerprint_defense", &val);
            }
            let _ = db.settings.set_preference("fingerprint_migrated", "true");
        }
        let web_settings = page_settings(true);
        let web_settings_nojs = page_settings(false);

        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.subsec_nanos());

        Ok(Rc::new(Self {
            router: QueryRouter::new(db.settings.clone()),
            adblock: AdBlockEngine::new(db.shields.clone()),
            permissions: PermissionsManager::new(db.permissions.clone()),
            db,
            config,
            vault: RefCell::new(None),
            windows: RefCell::new(Vec::new()),
            closed: RefCell::new(Vec::new()),
            transfers: RefCell::new(Vec::new()),
            insecure_hosts: RefCell::new(BTreeSet::new()),
            bad_certs: RefCell::new(BTreeSet::new()),
            web_settings,
            web_settings_nojs,
            style: theme::install(),
            context: RefCell::new(None),
            private_context: RefCell::new(None),
            block_filters: RefCell::new(Vec::new()),
            https_filter: RefCell::new(None),
            compile_serial: Cell::new(0),
            filter_updating: Cell::new(false),
            filter_status: RefCell::new(None),
            managers: RefCell::new(Vec::new()),
            seed: nanos ^ std::process::id().rotate_left(16),
            next_id: Cell::new(1),
        }))
    }

    pub fn next_id(&self) -> u64 {
        let id = self.next_id.get();
        self.next_id.set(id + 1);
        id
    }

    // ---- preferences -----------------------------------------------------

    pub fn pref(&self, key: &str, default: &str) -> String {
        self.db.settings.get_preference(key).ok().flatten().unwrap_or_else(|| default.to_string())
    }

    pub fn flag(&self, key: &str, default: bool) -> bool {
        self.pref(key, if default { "true" } else { "false" }) == "true"
    }

    pub fn set_pref(&self, key: &str, value: &str) {
        let _ = self.db.settings.set_preference(key, value);
    }

    pub fn dark(&self) -> bool {
        theme::is_dark(&self.pref("theme", "dark"))
    }

    pub fn apply_theme(&self) {
        theme::apply(&self.style, self.dark());
        for window in self.windows.borrow().iter() {
            icons::repaint(window.win.upcast_ref());
            if let Some(titlebar) = window.win.titlebar() {
                icons::repaint(&titlebar);
            }
        }
    }

    pub fn default_zoom(&self) -> f64 {
        self.pref("zoom_default", "1").parse::<f64>().unwrap_or(1.0).clamp(0.3, 4.0)
    }

    pub fn js_off(&self) -> Vec<String> {
        self.pref("js_off", "").split(',').filter(|s| !s.is_empty()).map(str::to_string).collect()
    }

    pub fn set_js(&self, host: &str, on: bool) {
        let mut off = self.js_off();
        off.retain(|h| h != host);
        if !on && util::is_host_name(host) {
            off.push(host.to_string());
        }
        self.set_pref("js_off", &off.join(","));
    }

    // ---- memory saver ------------------------------------------------------

    /// Puts long-unused background tabs to sleep, freeing their web processes.
    fn start_memory_saver(self: &Rc<Self>) {
        let weak = Rc::downgrade(self);
        glib::timeout_add_seconds_local(60, move || {
            let Some(app) = weak.upgrade() else { return glib::ControlFlow::Break };
            let minutes: u64 = app.pref("memory_saver", "30").parse().unwrap_or(30);
            if minutes > 0 {
                let limit = std::time::Duration::from_secs(minutes * 60);
                for window in app.windows.borrow().clone() {
                    let tabs = window.tabs.borrow().clone();
                    for tab in tabs.iter().filter(|t| t.id != window.active_id()) {
                        if tab.last_used.get().elapsed() >= limit {
                            tab.sleep(&window);
                        }
                    }
                }
            }
            glib::ControlFlow::Continue
        });
    }

    // ---- network -----------------------------------------------------------

    /// Routes both contexts through the configured proxy, e.g. Tor.
    pub fn apply_proxy(&self) {
        let proxy = self.pref("proxy", "");
        for slot in [&self.context, &self.private_context] {
            if let Some(context) = slot.borrow().as_ref() {
                set_proxy(context, &proxy);
            }
        }
    }

    /// Deletes cookies, storage and cache belonging to one site.
    pub fn clear_site_data(self: &Rc<Self>, host: &str, private: bool, done: impl FnOnce() + 'static) {
        let Some(data) = self.web_context(private).website_data_manager() else { return };
        let host = host.to_string();
        let manager = data.clone();
        data.fetch(WebsiteDataTypes::all(), gio::Cancellable::NONE, move |result| {
            let records = result.unwrap_or_default();
            let matching: Vec<&WebsiteData> = records
                .iter()
                .filter(|r| r.name().is_some_and(|n| host == n || host.ends_with(&format!(".{n}"))))
                .collect();
            if matching.is_empty() {
                return done();
            }
            let done = glib::thread_guard::ThreadGuard::new(done);
            manager.remove(WebsiteDataTypes::all(), &matching, gio::Cancellable::NONE, move |_| {
                (done.into_inner())()
            });
        });
    }

    // ---- links from other programs ------------------------------------------

    fn open_from_outside(self: &Rc<Self>, url: &str) {
        // Anything that can reach the session bus may call this.
        let url = (util::is_web_url(url) || url.starts_with("file://")).then_some(url);
        let existing = self.windows.borrow().iter().rev().find(|w| !w.private).cloned();
        match existing {
            Some(window) => {
                if let Some(url) = url {
                    window.open_tab(url, true);
                }
                window.win.present();
            }
            None => {
                let window = Window::new(self, false);
                window.open_tab(url.unwrap_or(HOME), true);
                window.present();
            }
        }
    }

    // ---- shields, filters and scripts ------------------------------------

    pub fn shields_off(&self) -> Vec<String> {
        self.pref("shields_off", "").split(',').filter(|s| !s.is_empty()).map(str::to_string).collect()
    }

    pub fn set_shields(self: &Rc<Self>, host: &str, on: bool, done: impl FnOnce(Rc<Self>) + 'static) {
        let mut off = self.shields_off();
        off.retain(|h| h != host);
        // Only well-formed host names may enter the rule list.
        let valid = !host.is_empty() && host.chars().all(|c| c.is_ascii_alphanumeric() || "-._".contains(c));
        if !on && valid {
            off.push(host.to_string());
        }
        self.set_pref("shields_off", &off.join(","));
        self.compile_filters(done);
    }

    pub fn allow_insecure(self: &Rc<Self>, host: &str, done: impl FnOnce(Rc<Self>) + 'static) {
        self.insecure_hosts.borrow_mut().insert(host.to_string());
        self.compile_filters(done);
    }

    pub fn shield_config(&self) -> ShieldConfig {
        let mut custom_blocks = Vec::new();
        let mut custom_allows = Vec::new();
        for (domain, action) in self.db.shields.get_custom_rules().unwrap_or_default() {
            if action == "allow" {
                custom_allows.push(domain);
            } else {
                custom_blocks.push(domain);
            }
        }
        ShieldConfig {
            adblock_enabled: self.db.shields.is_enabled("adblock_enabled", true),
            tracker_protection: self.db.shields.is_enabled("tracker_protection", true),
            cosmetic_filtering: self.db.shields.is_enabled("cosmetic_filtering", true),
            shields_off: self.shields_off(),
            custom_blocks,
            custom_allows,
        }
    }

    pub fn fingerprint_enabled(&self) -> bool {
        self.db.shields.is_enabled("fingerprint_defense", true)
    }

    pub fn set_shield_toggle(self: &Rc<Self>, key: &str, enabled: bool) {
        let val = if enabled { "true" } else { "false" };
        let _ = self.db.shields.set_setting(key, val);
        if key == "fingerprint_defense" {
            self.set_pref("fingerprint", val);
            self.refresh_managers();
        } else if matches!(key, "adblock_enabled" | "tracker_protection" | "cosmetic_filtering") {
            let weak = Rc::downgrade(self);
            self.compile_filters(move |_| {
                if let Some(app) = weak.upgrade() {
                    app.reload_internal_pages("shields");
                }
            });
        }
    }

    pub fn reload_internal_pages(&self, page: &str) {
        let prefix = format!("norva://{page}");
        for window in self.windows.borrow().clone() {
            for tab in window.tabs.borrow().clone() {
                if tab.url().starts_with(&prefix) {
                    tab.view.reload();
                }
            }
        }
    }

    /// Loads the cached filter manifest when up to date, or rebuilds modular
    /// content-blocker chunks on a background thread and applies them.
    pub fn compile_filters(self: &Rc<Self>, done: impl FnOnce(Rc<Self>) + 'static) {
        let serial = self.compile_serial.get().wrapping_add(1);
        self.compile_serial.set(serial);
        let dir = self.config.filter_dir.clone();
        let _ = std::fs::create_dir_all(&dir);
        let config = self.shield_config();
        let lists = self.db.shields.get_filter_lists().unwrap_or_default();
        let https = adblocker::https_rules(self.insecure_hosts.borrow().iter());
        let fingerprint = adblocker::bundle_fingerprint(&dir, &config, &lists);
        let state = glib::thread_guard::ThreadGuard::new((self.clone(), done));
        let build_dir = dir.clone();
        let fp_bg = fingerprint.clone();

        enum Prepared {
            Cached {
                chunk_keys: Vec<String>,
                matcher: crate::privacy::DomainMatcher,
            },
            Rebuilt {
                chunks: Vec<(String, String)>,
                matcher: crate::privacy::DomainMatcher,
            },
        }

        std::thread::spawn(move || {
            let prepared = match adblocker::load_manifest(&build_dir, &fp_bg) {
                Some((chunk_keys, matcher)) => Prepared::Cached { chunk_keys, matcher },
                None => {
                    let (chunks, matcher) = adblocker::build_filter_bundle(&build_dir, &config, &lists);
                    Prepared::Rebuilt { chunks, matcher }
                }
            };
            glib::idle_add_once(move || {
                let (app, done) = state.into_inner();
                if app.compile_serial.get() != serial {
                    return done(app);
                }
                match prepared {
                    Prepared::Cached { chunk_keys, matcher } => {
                        let app_ok = app.clone();
                        let dir_ok = dir.clone();
                        let https_ok = https.clone();
                        filters::load_existing_many(&dir, chunk_keys, move |result| {
                            if app_ok.compile_serial.get() != serial {
                                return done(app_ok);
                            }
                            match result {
                                Ok(compiled) => {
                                    app_ok.adblock.set_matcher(matcher);
                                    *app_ok.block_filters.borrow_mut() = compiled;
                                    finish_https_filter(app_ok, dir_ok, https_ok, serial, done);
                                }
                                Err(err) => {
                                    eprintln!("norva: cached filter load failed ({err}); rebuilding");
                                    let config = app_ok.shield_config();
                                    let lists = app_ok.db.shields.get_filter_lists().unwrap_or_default();
                                    let rebuild_fp = adblocker::bundle_fingerprint(&dir_ok, &config, &lists);
                                    let rebuild_dir = dir_ok.clone();
                                    let fallback_state = glib::thread_guard::ThreadGuard::new((app_ok, done));
                                    std::thread::spawn(move || {
                                        let (chunks, matcher) =
                                            adblocker::build_filter_bundle(&rebuild_dir, &config, &lists);
                                        glib::idle_add_once(move || {
                                            let (app_fb, done_fb) = fallback_state.into_inner();
                                            if app_fb.compile_serial.get() != serial {
                                                return done_fb(app_fb);
                                            }
                                            apply_rebuilt_bundle(
                                                app_fb,
                                                dir_ok,
                                                https_ok,
                                                rebuild_fp,
                                                chunks,
                                                matcher,
                                                serial,
                                                done_fb,
                                            );
                                        });
                                    });
                                }
                            }
                        });
                    }
                    Prepared::Rebuilt { chunks, matcher } => {
                        apply_rebuilt_bundle(app, dir, https, fingerprint, chunks, matcher, serial, done);
                    }
                }
            });
        });
    }

    /// Downloads updates for all enabled remote filter list subscriptions.
    pub fn update_filter_lists(self: &Rc<Self>, manual: bool) {
        if self.filter_updating.get() {
            return;
        }
        if self.config.secure_mode && !manual {
            return;
        }
        let lists: Vec<_> = self
            .db
            .shields
            .get_filter_lists()
            .unwrap_or_default()
            .into_iter()
            .filter(|l| l.enabled && l.url.starts_with("https://"))
            .collect();
        if lists.is_empty() {
            *self.filter_status.borrow_mut() = Some("No enabled remote filter lists.".into());
            self.reload_internal_pages("shields");
            return;
        }
        self.filter_updating.set(true);
        *self.filter_status.borrow_mut() = Some(format!("Updating {} filter list(s)…", lists.len()));
        self.reload_internal_pages("shields");
        let proxy = self.pref("proxy", "");
        self.fetch_next_list(lists, proxy, 0, 0);
    }

    fn fetch_next_list(
        self: &Rc<Self>,
        mut remaining: Vec<crate::db::FilterListEntry>,
        proxy: String,
        updated: usize,
        failed: usize,
    ) {
        if remaining.is_empty() {
            self.filter_updating.set(false);
            let summary = match (updated, failed) {
                (u, 0) => format!("Updated {u} list(s)."),
                (u, f) => format!("Updated {u} list(s), {f} failed."),
            };
            *self.filter_status.borrow_mut() = Some(summary);
            let weak = Rc::downgrade(self);
            self.compile_filters(move |_| {
                if let Some(app) = weak.upgrade() {
                    app.reload_internal_pages("shields");
                }
            });
            return;
        }
        let entry = remaining.remove(0);
        let dir = self.config.filter_dir.clone();
        let app = self.clone();
        let id = entry.id.clone();
        let proxy_next = proxy.clone();
        filter_lists::fetch_list(
            &entry.url,
            entry.etag.clone(),
            entry.last_modified.clone(),
            &proxy,
            move |result| {
                let (mut updated, mut failed) = (updated, failed);
                match result {
                    Ok(filter_lists::FetchOutcome::NotModified) => {
                        let _ = app.db.shields.record_filter_unchanged(&id);
                    }
                    Ok(filter_lists::FetchOutcome::Updated { body, etag, last_modified }) => {
                        let parsed = filter_lists::parse(&body, true);
                        if parsed.total_rules == 0 {
                            let _ = app.db.shields.record_filter_error(&id, "No compatible rules found.");
                            failed += 1;
                        } else if let Err(err) = filter_lists::write_cached(&dir, &id, &body) {
                            let _ = app.db.shields.record_filter_error(&id, &err);
                            failed += 1;
                        } else {
                            let _ = app.db.shields.record_filter_success(
                                &id,
                                parsed.total_rules as i64,
                                etag.as_deref(),
                                last_modified.as_deref(),
                            );
                            updated += 1;
                        }
                    }
                    Err(err) => {
                        let _ = app.db.shields.record_filter_error(&id, &err);
                        failed += 1;
                    }
                }
                app.fetch_next_list(remaining, proxy_next, updated, failed);
            },
        );
    }

    /// Opt-in daily background filter update check (disabled by default).
    fn start_filter_updater(self: &Rc<Self>) {
        if self.config.secure_mode {
            return;
        }
        let weak = Rc::downgrade(self);
        glib::timeout_add_seconds_local(3600, move || {
            let Some(app) = weak.upgrade() else { return glib::ControlFlow::Break };
            if app.db.shields.is_enabled("auto_update_filters", false) && !app.filter_updating.get() {
                let now = chrono::Utc::now();
                let stale = app.db.shields.get_filter_lists().unwrap_or_default().into_iter().any(|l| {
                    l.enabled
                        && l.url.starts_with("https://")
                        && l.last_updated
                            .as_deref()
                            .and_then(|t| chrono::DateTime::parse_from_rfc3339(t).ok())
                            .is_none_or(|dt| (now - dt.with_timezone(&chrono::Utc)).num_hours() >= 24)
                });
                if stale {
                    app.update_filter_lists(false);
                }
            }
            glib::ControlFlow::Continue
        });
    }

    fn equip(&self, manager: &UserContentManager) {
        manager.remove_all_filters();
        manager.remove_all_scripts();
        for filter in self.block_filters.borrow().iter() {
            filter.apply(manager);
        }
        if self.flag("https_only", true)
            && let Some(filter) = self.https_filter.borrow().as_ref()
        {
            filter.apply(manager);
        }

        let off = self.shields_off();
        let patterns: Vec<String> =
            off.iter().flat_map(|h| [format!("*://{h}/*"), format!("*://*.{h}/*")]).collect();
        let excluded: Vec<&str> = patterns.iter().map(String::as_str).collect();

        let isolated = |source: &str, when, excluded: &[&str]| {
            UserScript::for_world(source, UserContentInjectedFrames::TopFrame, when, scripts::WORLD, &[], excluded)
        };
        use UserScriptInjectionTime::{End, Start};
        manager.add_script(&isolated(scripts::BRIDGE, End, &[]));
        manager.add_script(&isolated(scripts::LOGIN_WATCHER, Start, &[]));
        manager.add_script(&isolated(scripts::RESOURCE_WATCHER, Start, &excluded));

        if self.fingerprint_enabled() {
            manager.add_script(&UserScript::new(
                &scripts::fingerprint_guard(self.seed),
                UserContentInjectedFrames::AllFrames,
                Start,
                &[],
                &excluded,
            ));
        }
    }

    pub fn new_manager(&self) -> UserContentManager {
        let manager = UserContentManager::new();
        manager.register_script_message_handler_in_world(scripts::WORLD, scripts::WORLD);
        self.equip(&manager);
        self.managers.borrow_mut().push(manager.downgrade());
        manager
    }

    pub fn refresh_managers(&self) {
        let live: Vec<UserContentManager> = self.managers.borrow().iter().filter_map(|m| m.upgrade()).collect();
        *self.managers.borrow_mut() = live.iter().map(|m| m.downgrade()).collect();
        live.iter().for_each(|m| self.equip(m));
    }

    // ---- WebKit contexts ---------------------------------------------------

    /// The shared persistent context, or the ephemeral one for private windows.
    pub fn web_context(self: &Rc<Self>, private: bool) -> WebContext {
        let slot = if private { &self.private_context } else { &self.context };
        if let Some(context) = slot.borrow().as_ref() {
            return context.clone();
        }
        let context = if private {
            WebContext::new_ephemeral()
        } else {
            let data = self.config.web_data_dir.to_string_lossy();
            let cache = self.config.web_cache_dir.to_string_lossy();
            let manager = WebsiteDataManager::builder()
                .base_data_directory(&*data)
                .base_cache_directory(&*cache)
                .build();
            WebContext::builder()
                .website_data_manager(&manager)
                .process_swap_on_cross_site_navigation_enabled(true)
                .build()
        };
        self.configure(&context, private);
        set_proxy(&context, &self.pref("proxy", ""));
        *slot.borrow_mut() = Some(context.clone());
        context
    }

    fn configure(self: &Rc<Self>, context: &WebContext, private: bool) {
        // Must precede the first web process.
        context.set_sandbox_enabled(true);
        context.set_spell_checking_enabled(true);
        if let Some(lang) = glib::language_names().iter().find(|l| l.len() >= 2 && l.as_str() != "C") {
            let lang = lang.split('.').next().unwrap_or("en_US");
            context.set_spell_checking_languages(&[lang]);
        }

        if let Some(data) = context.website_data_manager() {
            data.set_itp_enabled(true);
            data.set_tls_errors_policy(TLSErrorsPolicy::Fail);
        }
        if let Some(cookies) = context.cookie_manager() {
            cookies.set_accept_policy(CookieAcceptPolicy::NoThirdParty);
            if !private {
                let jar = self.config.web_data_dir.join("cookies");
                cookies.set_persistent_storage(&jar.to_string_lossy(), CookiePersistentStorage::Text);
            }
        }
        if !private {
            let icons = self.config.web_cache_dir.join("favicons");
            context.set_favicon_database_directory(Some(&icons.to_string_lossy()));
        }

        // Web content may neither load, frame nor fetch `norva://`.
        if let Some(security) = context.security_manager() {
            security.register_uri_scheme_as_local("norva");
            security.register_uri_scheme_as_secure("norva");
        }
        let weak = Rc::downgrade(self);
        context.register_uri_scheme("norva", move |request| serve(&weak, request));

        let weak = Rc::downgrade(self);
        context.connect_download_started(move |_, download| {
            if let Some(app) = weak.upgrade() {
                app.track_download(download, private);
            }
        });
    }

    // ---- downloads ---------------------------------------------------------

    fn track_download(self: &Rc<Self>, download: &Download, private: bool) {
        let transfer = Rc::new(Transfer {
            download: download.clone(),
            private,
            path: RefCell::new(PathBuf::new()),
            state: Cell::new(TransferState::Active),
            record: Cell::new(None),
        });

        let (weak, item) = (Rc::downgrade(self), transfer.clone());
        download.connect_decide_destination(move |download, suggested| {
            let Some(app) = weak.upgrade() else { return false };
            let dir = dirs::download_dir()
                .or_else(dirs::home_dir)
                .unwrap_or_else(std::env::temp_dir);
            let _ = std::fs::create_dir_all(&dir);
            let path = util::unique_path(&dir, &util::safe_filename(suggested));
            let Ok(uri) = glib::filename_to_uri(&path, None) else {
                download.cancel();
                return true;
            };
            download.set_destination(&uri);
            *item.path.borrow_mut() = path;

            if !item.private {
                let source = download.request().and_then(|r| r.uri()).unwrap_or_default();
                let record = app.db.downloads.record_download(
                    &source,
                    &item.name(),
                    &item.path.borrow().to_string_lossy(),
                    0,
                    "interrupted",
                );
                item.record.set(record.ok());
            }
            app.transfers.borrow_mut().push(item.clone());
            app.windows.borrow().iter().for_each(|w| w.downloads_changed(true));
            true
        });

        let item = transfer.clone();
        download.connect_failed(move |_, _| item.state.set(TransferState::Failed));

        let (weak, item) = (Rc::downgrade(self), transfer);
        download.connect_finished(move |download| {
            let Some(app) = weak.upgrade() else { return };
            if item.state.get() == TransferState::Active {
                item.state.set(TransferState::Done);
            }
            if let Some(id) = item.record.get() {
                let status = if item.state.get() == TransferState::Done { "completed" } else { "failed" };
                let _ = app.db.downloads.finish(id, download.received_data_length() as i64, status);
            }
            app.windows.borrow().iter().for_each(|w| w.downloads_changed(false));
        });
    }

    // ---- session, data and windows ----------------------------------------

    /// Remembers the tabs of normal windows.
    pub fn save_session(&self) {
        let windows: Vec<Rc<Window>> = self.windows.borrow().iter().filter(|w| !w.private).cloned().collect();
        if windows.is_empty() || self.config.secure_mode {
            return;
        }
        let tabs: Vec<SavedTab> = windows
            .iter()
            .flat_map(|w| {
                w.tabs
                    .borrow()
                    .iter()
                    .map(|t| (t.url(), t.title(), t.pinned.get()))
                    .collect::<Vec<_>>()
            })
            .filter(|(url, _, pinned)| *pinned || util::is_web_url(url))
            .collect();
        self.set_pref("session", &serde_json::to_string(&tabs).unwrap_or_default());
    }

    /// Reopens pinned tabs, and the rest if asked to. Tabs load when first shown.
    fn restore_session(&self, window: &Rc<Window>) {
        let tabs: Vec<SavedTab> = serde_json::from_str(&self.pref("session", "[]")).unwrap_or_default();
        let everything = self.flag("restore_session", false);
        for (url, title, pinned) in tabs {
            if restorable(&url) && (pinned || everything) {
                window.open_lazy_tab(&url, &title, pinned);
            }
        }
    }

    /// History, cookies, caches, site storage and logs.
    pub fn clear_data(self: &Rc<Self>, then: impl FnOnce() + Send + 'static) {
        let _ = self.db.history.clear_all();
        let _ = self.db.downloads.clear_all();
        let _ = self.db.permissions.clear_audits();
        let _ = self.db.shields.clear_events();
        self.closed.borrow_mut().clear();
        self.set_pref("session", "[]");
        let data = self.web_context(false).website_data_manager();
        match data {
            Some(data) => data.clear(
                WebsiteDataTypes::all(),
                glib::TimeSpan::from_seconds(0),
                gio::Cancellable::NONE,
                move |_| then(),
            ),
            None => then(),
        }
    }

    pub fn close_window(self: &Rc<Self>, window: &Rc<Window>) {
        let other_normal = self.windows.borrow().iter().any(|w| !w.private && !Rc::ptr_eq(w, window));
        if !window.private && !other_normal {
            self.save_session();
        }
        self.windows.borrow_mut().retain(|w| !Rc::ptr_eq(w, window));
        if !window.private && other_normal {
            self.save_session();
        }
        window.destroy();

        if !self.windows.borrow().iter().any(|w| w.private) {
            // Dropping the ephemeral context discards all private site data.
            self.private_context.borrow_mut().take();
            self.transfers.borrow_mut().retain(|t| !t.private || t.state.get() == TransferState::Active);
        }
        if self.windows.borrow().is_empty() {
            self.finish();
        }
    }

    pub fn quit(self: &Rc<Self>) {
        self.save_session();
        // A dialog runs its own loop, which would keep the process alive.
        for window in gtk::Window::list_toplevels() {
            if let Some(dialog) = window.downcast_ref::<gtk::Dialog>() {
                dialog.response(gtk::ResponseType::DeleteEvent);
            }
        }
        let windows: Vec<Rc<Window>> = self.windows.borrow_mut().drain(..).collect();
        windows.iter().for_each(|w| w.destroy());
        self.finish();
    }

    fn finish(self: &Rc<Self>) {
        self.vault.borrow_mut().take();
        self.set_pref("running", "false");
        if self.flag("clear_on_exit", false) && !self.config.secure_mode {
            self.clear_data(gtk::main_quit);
        } else {
            gtk::main_quit();
        }
    }
}

fn apply_rebuilt_bundle(
    app: Rc<App>,
    dir: PathBuf,
    https: String,
    fingerprint: String,
    chunks: Vec<(String, String)>,
    matcher: crate::privacy::DomainMatcher,
    serial: u64,
    done: impl FnOnce(Rc<App>) + 'static,
) {
    let chunk_keys: Vec<String> = chunks
        .iter()
        .map(|(name, rules)| filters::store_key(name, rules))
        .collect();
    let app_next = app.clone();
    let dir_next = dir.clone();
    let matcher_slot = Rc::new(RefCell::new(Some(matcher)));
    let matcher_ref = matcher_slot.clone();
    filters::load_or_compile_many(&dir, "shield-", chunks, move |compiled, errors| {
        if app_next.compile_serial.get() != serial {
            return done(app_next);
        }
        for err in &errors {
            eprintln!("norva: content filter error: {err}");
        }
        if let Some(matcher) = matcher_ref.borrow_mut().take() {
            if errors.is_empty()
                && let Err(err) = adblocker::save_manifest(&dir_next, &fingerprint, chunk_keys, &matcher)
            {
                eprintln!("norva: could not save filter manifest: {err}");
            }
            app_next.adblock.set_matcher(matcher);
        }
        *app_next.block_filters.borrow_mut() = compiled;
        finish_https_filter(app_next, dir_next, https, serial, done);
    });
}

fn finish_https_filter(
    app: Rc<App>,
    dir: PathBuf,
    https: String,
    serial: u64,
    done: impl FnOnce(Rc<App>) + 'static,
) {
    let app_final = app.clone();
    filters::load_or_compile(&dir, "https", https, move |result| {
        if app_final.compile_serial.get() == serial {
            match result {
                Ok(filter) => *app_final.https_filter.borrow_mut() = Some(filter),
                Err(err) => eprintln!("norva: HTTPS upgrade unavailable: {err}"),
            }
            app_final.refresh_managers();
        }
        done(app_final);
    });
}

fn set_proxy(context: &WebContext, proxy: &str) {
    let Some(data) = context.website_data_manager() else { return };
    if util::is_proxy_uri(proxy) {
        let mut settings = NetworkProxySettings::new(Some(proxy), &[]);
        data.set_network_proxy_settings(NetworkProxyMode::Custom, Some(&mut settings));
    } else {
        data.set_network_proxy_settings(NetworkProxyMode::Default, None);
    }
}

/// Serves `norva://` pages from memory, and only to documents already there.
fn serve(app: &Weak<App>, request: &URISchemeRequest) {
    let Some(app) = app.upgrade() else { return };
    let view = request.web_view();
    let internal = view
        .as_ref()
        .and_then(|v| v.uri())
        .is_some_and(|u| u.starts_with("norva:"));
    let uri = request.uri().unwrap_or_default();
    let name = uri.trim_start_matches("norva://").split(['/', '?', '#']).next().unwrap_or("");
    let html = if internal {
        let shields_off = app.shields_off();
        let js_off = app.js_off();
        let filter_status = app.filter_status.borrow().clone();
        pages::render(
            &pages::PageContext {
                db: &app.db,
                dark: app.dark(),
                private: view.is_some_and(|v| v.is_ephemeral()),
                shields_off: &shields_off,
                js_off: &js_off,
                filter_updating: app.filter_updating.get(),
                filter_status: filter_status.as_deref(),
            },
            name,
        )
    } else {
        String::new()
    };
    let bytes = glib::Bytes::from_owned(html.into_bytes());
    let length = bytes.len() as i64;
    request.finish(&gio::MemoryInputStream::from_bytes(&bytes), length, Some("text/html"));
}
