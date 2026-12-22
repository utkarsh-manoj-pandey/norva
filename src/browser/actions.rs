// ============================================================================
// NORVA: Native Open-source Rust-based Virtual Access
// File: src/browser/actions.rs
// Description: Handles messages from the isolated script world. The sending
//              tab's real URL decides what a message is allowed to do.
// ============================================================================

use std::rc::Rc;

use serde_json::Value;
use webkit2gtk::WebViewExt;

use super::window::{Cmd, Window};
use super::{app::HOME, vault_ui};
use crate::privacy::adblocker;
use crate::util;

const MAX_MESSAGE: usize = 16 * 1024;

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
        // A web page may only report blocked elements and login submissions.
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
    for host in hosts.iter().filter_map(Value::as_str).take(50) {
        // Verify the claim against our own list before counting it.
        let Some(category) = adblocker::category_of(host) else { continue };
        let seen = tab.blocked.borrow().len();
        if seen >= 200 {
            break;
        }
        tab.blocked.borrow_mut().insert(format!("{host}#{seen}"));
        if !window.private {
            let _ = window.app.db.shields.record_block(category, host, &page);
        }
    }
    if window.active_id() == tab_id {
        window.set_blocked_count(tab.blocked.borrow().len());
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
        "https_only" | "fingerprint" => app.refresh_managers(),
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
