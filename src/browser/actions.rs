// ============================================================================
// NORVA: Native Open-source Rust-based Virtual Access
// File: src/browser/actions.rs
// Description: Handles messages from the isolated script world. The sending
//              tab's real URL decides what a message is allowed to do.
// ============================================================================

use std::rc::Rc;

use gtk::prelude::*;
use serde_json::Value;
use webkit2gtk::WebViewExt;

use super::window::{Cmd, Window};
use super::{app::HOME, vault_ui};
use crate::privacy::filter_lists;
use crate::util;

const MAX_MESSAGE: usize = 16 * 1024;
const SHIELD_KEYS: &[&str] = &[
    "adblock_enabled",
    "tracker_protection",
    "fingerprint_defense",
    "strip_tracking_params",
    "cosmetic_filtering",
    "auto_update_filters",
];

pub fn handle(window: &Rc<Window>, tab_id: u64, raw: &str) {
    if raw.len() > MAX_MESSAGE {
        return;
    }
    let Ok(message) = serde_json::from_str::<Value>(raw) else { return };
    let Some(tab) = window.tab(tab_id) else { return };
    let url = tab.url();
    let field = |name: &str| message.get(name).and_then(Value::as_str).unwrap_or("").to_string();
    let action = field("a");

    if util::is_web_url(&url) {
        // A web page may only report candidate blocked hosts and login submissions.
        match action.as_str() {
            "blocked" => blocked(window, tab_id, &url, &message),
            "login" => vault_ui::offer_save(window, &tab, &field("username"), field("password")),
            _ => {}
        }
        return;
    }
    if !url.starts_with("norva://") {
        return;
    }

    let app = &window.app;
    let db = &app.db;
    let id = field("id").parse::<i64>().ok();
    let mut redraw = true;
    match action.as_str() {
        "search" => {
            redraw = false;
            if window.active_id() == tab_id {
                window.go(&field("q"));
            }
        }
        "history-delete" => {
            if let Some(id) = id {
                let _ = db.history.delete_entry(id);
            }
        }
        "bookmark-delete" => {
            if let Some(id) = id {
                let _ = db.bookmarks.delete_bookmark(id);
            }
        }
        "bookmark-add" => {
            let target = app.router.resolve(&field("url")).into_url();
            if util::is_web_url(&target) {
                let title = field("title");
                let title = if title.is_empty() { target.clone() } else { title };
                let _ = db.bookmarks.add_bookmark(&target, &title, "", "Bookmarks");
            }
        }
        "download-remove" => {
            if let Some(id) = id {
                let _ = db.downloads.delete_download(id);
            }
        }
        "downloads-clear" => {
            let _ = db.downloads.clear_all();
        }
        "download-show" => {
            redraw = false;
            let found = db.downloads.get_recent(200).unwrap_or_default().into_iter().find(|d| Some(d.id) == id);
            if let Some(download) = found {
                window.show_folder(std::path::Path::new(&download.file_path));
            }
        }
        "permission-reset" => {
            let host = field("host");
            let _ = db.permissions.delete_domain(&host);
            app.set_pref(&format!("notify:{host}"), "");
        }
        "audit-clear" => {
            let _ = db.permissions.clear_audits();
        }
        "shields-on" => {
            redraw = false;
            let weak = Rc::downgrade(window);
            app.set_shields(&field("host"), true, move |_| {
                if let Some(tab) = weak.upgrade().and_then(|w| w.tab(tab_id)) {
                    tab.view.reload();
                }
            });
        }
        "shield-toggle" => {
            redraw = false;
            let key = field("key");
            let value = field("value");
            if SHIELD_KEYS.contains(&key.as_str()) && matches!(value.as_str(), "true" | "false") {
                app.set_shield_toggle(&key, value == "true");
                app.reload_internal_pages("shields");
            }
        }
        "shield-rule-add" => {
            redraw = false;
            add_shield_rule(window, &field("domain"), &field("action"));
        }
        "shield-rule-delete" => {
            redraw = false;
            let domain = field("domain");
            if !domain.is_empty() {
                let _ = db.shields.delete_custom_rule(&domain);
                let weak = Rc::downgrade(window);
                app.compile_filters(move |_| {
                    if let Some(w) = weak.upgrade() {
                        w.app.reload_internal_pages("shields");
                    }
                });
            }
        }
        "shields-clear-events" => {
            let _ = db.shields.clear_events();
        }
        "filter-toggle" => {
            redraw = false;
            let list_id = field("key");
            let value = field("value");
            if filter_lists::is_valid_list_id(&list_id) && matches!(value.as_str(), "true" | "false") {
                let _ = db.shields.set_filter_list_enabled(&list_id, value == "true");
                let weak = Rc::downgrade(window);
                app.compile_filters(move |_| {
                    if let Some(w) = weak.upgrade() {
                        w.app.reload_internal_pages("shields");
                    }
                });
            }
        }
        "filter-update" => {
            redraw = false;
            app.update_filter_lists(true);
        }
        "filter-add" => {
            redraw = false;
            add_filter_subscription(window, &field("name"), &field("url"), &field("category"));
        }
        "filter-import" => {
            redraw = false;
            import_filter_list(window);
        }
        "filter-delete" => {
            redraw = false;
            let list_id = field("list");
            if filter_lists::is_valid_list_id(&list_id)
                && db.shields.delete_filter_list(&list_id).unwrap_or(false)
            {
                filter_lists::remove_cached(&app.config.filter_dir, &list_id);
                let weak = Rc::downgrade(window);
                app.compile_filters(move |_| {
                    if let Some(w) = weak.upgrade() {
                        w.app.reload_internal_pages("shields");
                    }
                });
            }
        }
        "engine" => {
            let _ = db.settings.set_default_engine(&field("value"));
        }
        "engine-add" => add_engine(window, &field("name"), &field("template"), &field("bang")),
        "pref" => set_preference(window, &field("key"), &field("value")),
        "clear-data" => window.confirm_clear_data(),
        "bookmarks-import" => window.run(Cmd::ImportBookmarks),
        "bookmarks-export" => {
            redraw = false;
            window.run(Cmd::ExportBookmarks);
        }
        "js-on" => app.set_js(&field("host"), true),
        "proxy" => set_proxy(window, field("url").trim()),
        "default-browser" => {
            redraw = false;
            make_default(window);
        }
        "vault" => {
            redraw = false;
            window.run(Cmd::Passwords);
        }
        _ => redraw = false,
    }

    if redraw {
        for window in app.windows.borrow().clone() {
            window.reload_bookmarks();
            window.refresh();
        }
        if let Some(tab) = window.tab(tab_id)
            && tab.url() != HOME
        {
            tab.view.reload();
        }
    }
}

fn blocked(window: &Rc<Window>, tab_id: u64, url: &str, message: &Value) {
    let Some(tab) = window.tab(tab_id) else { return };
    let Some(hosts) = message.get("hosts").and_then(Value::as_array) else { return };
    let page = util::host_of(url).unwrap_or_default();
    let mut changed = false;
    for host in hosts.iter().filter_map(Value::as_str).take(50) {
        let host = host.to_ascii_lowercase();
        if tab.blocked.borrow().contains(&host) {
            continue;
        }
        if tab.blocked.borrow().len() >= 300 {
            break;
        }
        // Verify against the active matcher using the same precedence as WebKit rules
        // (`shields_off` / `custom_allows` > `custom_blocks` > `@@||page^$document` > third-party lists).
        let Some(category) = window.app.adblock.classify_for_page(&host, &page) else { continue };
        if tab.blocked.borrow_mut().insert(host.clone()) {
            changed = true;
            if !window.private {
                let _ = window.app.db.shields.record_block(category, &host, &page);
            }
        }
    }
    if changed && window.active_id() == tab_id {
        window.set_blocked_count(tab.blocked.borrow().len());
    }
}

fn add_shield_rule(window: &Rc<Window>, domain: &str, rule_action: &str) {
    let Some(norm) = filter_lists::normalize_domain(domain) else {
        window.confirm("Rule not added", "Enter a plain domain name such as ads.example.com.", "OK");
        return;
    };
    let action = if rule_action == "allow" { "allow" } else { "block" };
    if let Err(err) = window.app.db.shields.set_custom_rule(&norm, action) {
        window.confirm("Rule not added", &err.to_string(), "OK");
        return;
    }
    let weak = Rc::downgrade(window);
    window.app.compile_filters(move |_| {
        if let Some(w) = weak.upgrade() {
            w.app.reload_internal_pages("shields");
        }
    });
}

fn add_filter_subscription(window: &Rc<Window>, name: &str, url: &str, category: &str) {
    let name = name.trim();
    let url = url.trim();
    if name.is_empty() || !filter_lists::is_valid_subscription_url(url) {
        window.confirm(
            "Filter list not added",
            "Provide a name and a public https:// filter list URL.",
            "OK",
        );
        return;
    }
    let id = filter_lists::slug_id(name);
    let category = match category {
        "ad" | "tracker" | "annoyance" => category,
        _ => "ad",
    };
    if let Err(err) = window.app.db.shields.upsert_filter_list(&id, name, url, category, true) {
        window.confirm("Filter list not added", &err.to_string(), "OK");
        return;
    }
    window.app.update_filter_lists(true);
}

fn import_filter_list(window: &Rc<Window>) {
    let dialog = gtk::FileChooserNative::new(
        Some("Import filter list"),
        Some(&window.win),
        gtk::FileChooserAction::Open,
        Some("_Import"),
        Some("_Cancel"),
    );
    let filter = gtk::FileFilter::new();
    filter.set_name(Some("Filter lists (*.txt)"));
    filter.add_pattern("*.txt");
    filter.add_pattern("*.list");
    dialog.add_filter(filter);
    if dialog.run() != gtk::ResponseType::Accept {
        return;
    }
    let Some(path) = dialog.filename() else { return };
    let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or("Local list");
    let id = filter_lists::slug_id(stem);
    match filter_lists::import_local_file(&window.app.config.filter_dir, &id, &path) {
        Ok(rule_count) => {
            let _ = window.app.db.shields.upsert_filter_list(&id, stem, "local", "custom", true);
            let _ = window.app.db.shields.record_filter_success(&id, rule_count as i64, None, None);
            window.toast(&format!("Imported {rule_count} rules from {stem}"));
            let weak = Rc::downgrade(window);
            window.app.compile_filters(move |_| {
                if let Some(w) = weak.upgrade() {
                    w.app.reload_internal_pages("shields");
                }
            });
        }
        Err(err) => {
            window.confirm("Filter list not imported", &err, "OK");
        }
    }
}

fn add_engine(window: &Rc<Window>, name: &str, template: &str, bang: &str) {
    let name = name.trim();
    let bang = bang.trim().to_lowercase();
    let template = template.trim();
    let valid = !name.is_empty()
        && bang.len() > 1
        && bang.starts_with('!')
        && !bang.contains(' ')
        && template.starts_with("https://")
        && util::host_of(template).is_some();
    if !valid {
        window.confirm(
            "Engine not added",
            "A search engine needs a name, a bang such as !docs, and an https:// address containing {}.",
            "OK",
        );
        return;
    }
    let id = name.to_lowercase().replace(' ', "_");
    if let Err(err) = window.app.db.settings.add_custom_engine(&id, name, template, &bang, "Custom engine", false) {
        window.confirm("Engine not added", &err.to_string(), "OK");
    }
}

fn set_preference(window: &Rc<Window>, key: &str, value: &str) {
    let allowed = match key {
        "theme" => ["dark", "light", "system"].contains(&value),
        "restore_session" | "bookmarks_bar" | "vertical_tabs" | "https_only" | "fingerprint" | "clear_on_exit" => {
            ["true", "false"].contains(&value)
        }
        "memory_saver" => ["0", "5", "30", "120"].contains(&value),
        "zoom_default" => ["0.8", "0.9", "1", "1.1", "1.25", "1.5"].contains(&value),
        _ => false,
    };
    if !allowed {
        return;
    }
    let app = &window.app;
    app.set_pref(key, value);
    match key {
        "theme" => app.apply_theme(),
        "https_only" => app.refresh_managers(),
        "fingerprint" => app.set_shield_toggle("fingerprint_defense", value == "true"),
        "vertical_tabs" => app.windows.borrow().iter().for_each(|w| w.set_vertical(value == "true")),
        _ => {}
    }
}

/// Empty switches the proxy off; anything malformed is refused.
fn set_proxy(window: &Rc<Window>, proxy: &str) {
    if !proxy.is_empty() && !util::is_proxy_uri(proxy) {
        window.confirm("Proxy not changed", "Use an address such as socks5://127.0.0.1:9050.", "OK");
        return;
    }
    window.app.set_pref("proxy", proxy);
    window.app.apply_proxy();
    window.toast(if proxy.is_empty() { "Proxy off" } else { "Proxy on" });
}

/// Uses the desktop's own tool; needs the desktop entry that `install.sh` adds.
fn make_default(window: &Rc<Window>) {
    let done = std::process::Command::new("xdg-settings")
        .args(["set", "default-web-browser", "norva.desktop"])
        .status()
        .is_ok_and(|status| status.success());
    if done {
        window.toast("NORVA is now your default browser");
    } else {
        window.confirm("Not set as default", "Run install.sh first so the desktop knows about NORVA.", "OK");
    }
}
