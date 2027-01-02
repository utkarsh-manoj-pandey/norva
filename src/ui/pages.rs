// ============================================================================
// NORVA: Native Open-source Rust-based Virtual Access
// File: src/ui/pages.rs
// Description: Internal `norva://` pages.
//
// Security model: pages carry no scripts and forbid them by CSP. Interaction
// goes through `data-a` attributes read by a bridge that the browser injects
// into an isolated script world web content cannot reach. Every dynamic value
// is escaped.
// ============================================================================

use super::icons;
use crate::util;
use crate::db::DatabaseManager;
use crate::util::{esc, host_of, is_web_url};

const CSS: &str = r#"
:root{color-scheme:dark;--bg:#14151c;--card:#1d1e28;--line:#2b2d3a;--fg:#eaebf3;--muted:#9295a8;--accent:#8d8ff8;--soft:rgba(141,143,248,.16);--danger:#fb7185}
[data-theme=light]{color-scheme:light;--bg:#f6f7fb;--card:#fff;--line:#e0e2ec;--fg:#1b1d27;--muted:#62667a;--accent:#4f51d8;--soft:rgba(79,81,216,.11);--danger:#e11d48}
*{box-sizing:border-box;margin:0;padding:0}
body{font:14px/1.55 system-ui,-apple-system,'Segoe UI',sans-serif;background:var(--bg);color:var(--fg);min-height:100vh}
a{color:inherit;text-decoration:none}
svg{flex:none}
.shell{display:flex;min-height:100vh}
nav{width:216px;flex:none;padding:26px 12px;border-right:1px solid var(--line);position:sticky;top:0;height:100vh}
nav .brand{font-size:13px;letter-spacing:.32em;font-weight:600;color:var(--muted);padding:0 12px 18px}
nav a{display:flex;align-items:center;gap:12px;padding:8px 12px;border-radius:10px;color:var(--muted);margin-bottom:2px}
nav a:hover{background:var(--card);color:var(--fg)}
nav a.on{background:var(--soft);color:var(--accent);font-weight:600}
main{flex:1;min-width:0;max-width:880px;margin:0 auto;padding:34px 28px 56px}
h1{font-size:24px;font-weight:650;letter-spacing:-.01em;margin-bottom:20px}
h2{font-size:12px;font-weight:600;text-transform:uppercase;letter-spacing:.09em;color:var(--muted);margin:30px 0 9px}
.card{background:var(--card);border:1px solid var(--line);border-radius:14px;overflow:hidden}
.row{display:flex;align-items:center;gap:12px;padding:11px 17px;border-bottom:1px solid var(--line)}
.row:last-child{border-bottom:0}
.row[hidden]{display:none}
a.grow:hover span:first-child{color:var(--accent)}
.grow{flex:1;min-width:0}
.grow>*{display:block;overflow:hidden;white-space:nowrap;text-overflow:ellipsis}
.sub{color:var(--muted);font-size:12px}
button,select,input{font:inherit;color:inherit;background:var(--card);border:1px solid var(--line);border-radius:10px;padding:7px 14px}
select{min-width:130px}
button{cursor:pointer}
button:hover{border-color:var(--accent)}
button.primary{background:var(--accent);border-color:var(--accent);color:#fff}
button.danger{color:var(--danger)}
input:focus,select:focus,button:focus-visible{outline:2px solid var(--accent);outline-offset:-1px}
input[type=checkbox]{appearance:none;-webkit-appearance:none;width:38px;height:22px;padding:0;border-radius:11px;background:var(--line);border:0;position:relative;cursor:pointer;flex:none}
input[type=checkbox]::after{content:'';position:absolute;top:3px;left:3px;width:16px;height:16px;border-radius:8px;background:#fff;transition:transform .15s}
input[type=checkbox]:checked{background:var(--accent)}
input[type=checkbox]:checked::after{transform:translateX(16px)}
.tools{display:flex;gap:8px;margin-bottom:14px;flex-wrap:wrap}
.tools input{flex:1;min-width:180px}
.empty{padding:34px;text-align:center;color:var(--muted)}
.hero{display:flex;flex-direction:column;align-items:center;text-align:center;padding:12vh 24px 40px;width:100%}
.hero h1{font-size:38px;font-weight:600;letter-spacing:-.02em;margin-bottom:4px}
.hero .date{color:var(--muted);margin-bottom:30px}
.search{width:100%;max-width:620px}
.search input{width:100%;font-size:16px;padding:15px 24px;border-radius:30px;box-shadow:0 6px 26px rgba(0,0,0,.14)}
.tiles{display:grid;grid-template-columns:repeat(4,128px);gap:12px;justify-content:center;margin:34px 0 26px}
.tile{display:flex;flex-direction:column;align-items:center;gap:10px;padding:16px 8px 12px;border-radius:16px;font-size:12px;min-width:0;border:1px solid transparent}
.tile:hover{background:var(--card);border-color:var(--line)}
.tile span{max-width:108px;overflow:hidden;white-space:nowrap;text-overflow:ellipsis}
.tile b{width:48px;height:48px;border-radius:15px;display:grid;place-items:center;font-size:20px;color:#fff;background:#6366f1}
.tile b.c1{background:#0d9488}.tile b.c2{background:#c2410c}.tile b.c3{background:#be185d}.tile b.c4{background:#1d4ed8}
.stats{display:flex;gap:12px;flex-wrap:wrap;justify-content:center}
.stat{display:flex;align-items:center;gap:12px;background:var(--card);border:1px solid var(--line);border-radius:14px;padding:12px 20px;text-align:left}
.stat strong{display:block;font-size:20px;line-height:1.2}
.stat svg{color:var(--accent)}
.note{max-width:520px;color:var(--muted);margin-bottom:26px}
@media(max-width:720px){nav{width:58px;padding:16px 6px}nav .brand,nav a span{display:none}.tiles{grid-template-columns:repeat(2,128px)}}
"#;

/// Everything a page needs besides the databases.
pub struct PageContext<'a> {
    pub db: &'a DatabaseManager,
    pub dark: bool,
    pub private: bool,
    /// Hosts where the user switched shields off.
    pub shields_off: &'a [String],
    /// Hosts where the user switched JavaScript off.
    pub js_off: &'a [String],
    /// Whether filter list downloads are currently in flight.
    pub filter_updating: bool,
    /// Last filter list update status message.
    pub filter_status: Option<&'a str>,
}

impl PageContext<'_> {
    pub fn pref(&self, key: &str, default: &str) -> String {
        self.db.settings.get_preference(key).ok().flatten().unwrap_or_else(|| default.to_string())
    }
}

/// `(page, label, icon)`.
const NAV: &[(&str, &str, &str)] = &[
    ("newtab", "Start", "search"),
    ("history", "History", "history"),
    ("bookmarks", "Bookmarks", "bookmark"),
    ("downloads", "Downloads", "download"),
    ("passwords", "Passwords", "key"),
    ("shields", "Shields", "shield"),
    ("permissions", "Permissions", "lock"),
    ("settings", "Settings", "settings"),
];

/// Wraps `body` (trusted markup, values already escaped) in the page shell.
/// Pages with a sidebar name the `active` entry.
fn document(dark: bool, title: &str, active: Option<&str>, body: &str) -> String {
    let content = match active {
        Some(active) => {
            let links: String = NAV
                .iter()
                .map(|(id, label, icon)| {
                    let class = if *id == active { " class=\"on\"" } else { "" };
                    let icon = icons::svg(icon, "currentColor", 17);
                    format!("<a href=\"norva://{id}\"{class} title=\"{label}\">{icon}<span>{label}</span></a>")
                })
                .collect();
            format!("<div class=\"shell\"><nav><div class=\"brand\">NORVA</div>{links}</nav><main>{body}</main></div>")
        }
        None => body.to_string(),
    };
    format!(
        "<!DOCTYPE html><html lang=\"en\" data-theme=\"{theme}\"><head><meta charset=\"utf-8\">\
         <meta name=\"viewport\" content=\"width=device-width,initial-scale=1\">\
         <meta http-equiv=\"Content-Security-Policy\" content=\"default-src 'none'; style-src 'unsafe-inline'\">\
         <title>{title}</title><style>{CSS}</style></head><body>{content}</body></html>",
        theme = if dark { "dark" } else { "light" },
        title = esc(title),
    )
}

/// Shown in place of a page that failed to load.
pub fn error_page(dark: bool, heading: &str, detail: &str, retry_url: &str) -> String {
    let retry = if is_web_url(retry_url) {
        format!("<p style=\"margin-top:20px\"><a href=\"{}\"><button>Try again</button></a></p>", esc(retry_url))
    } else {
        String::new()
    };
    let body = format!(
        "<div class=\"hero\">{}<h2>{}</h2><p>{}</p><p class=\"sub\">{}</p>{retry}</div>",
        icons::svg("warning", "#e5a00d", 46),
        esc(heading),
        esc(detail),
        esc(retry_url),
    );
    document(dark, heading, None, &body)
}

/// Renders `norva://<name>`.
pub fn render(ctx: &PageContext, name: &str) -> String {
    let (active, title, body) = match name {
        "history" => ("history", "History", history(ctx)),
        "bookmarks" => ("bookmarks", "Bookmarks", bookmarks(ctx)),
        "downloads" => ("downloads", "Downloads", downloads(ctx)),
        "passwords" => ("passwords", "Passwords", passwords()),
        "shields" => ("shields", "Shields", shields(ctx)),
        "permissions" => ("permissions", "Permissions", permissions(ctx)),
        "settings" | "cookies" => ("settings", "Settings", settings(ctx)),
        _ => ("newtab", "New Tab", newtab(ctx)),
    };
    // The start page stays clean: no navigation bar.
    let nav = (active != "newtab").then_some(active);
    document(ctx.dark, title, nav, &body)
}

fn tile(url: &str, title: &str) -> String {
    let host = host_of(url).unwrap_or_default();
    let host = host.strip_prefix("www.").unwrap_or(&host);
    let label = if title.is_empty() { host } else { title };
    // IP addresses start with a digit; the page title says more.
    let numeric = host.parse::<std::net::IpAddr>().is_ok();
    let source = if numeric { label } else { host };
    let initial = source.chars().find(|c| c.is_alphanumeric()).unwrap_or('•').to_uppercase().to_string();
    let color = host.bytes().map(usize::from).sum::<usize>() % 5;
    format!(
        "<a class=\"tile\" href=\"{}\" title=\"{}\"><b class=\"c{color}\">{}</b><span>{}</span></a>",
        esc(url),
        esc(url),
        esc(&initial),
        esc(label),
    )
}

fn newtab(ctx: &PageContext) -> String {
    let engine = ctx.db.settings.get_default_engine();
    let mut tiles: Vec<(String, String)> = Vec::new();
    if !ctx.private {
        // One tile per site.
        let mut hosts = std::collections::HashSet::new();
        tiles = ctx.db.history.top_sites(60).unwrap_or_default();
        tiles.retain(|(url, _)| host_of(url).is_some_and(|h| hosts.insert(h)));
        tiles.truncate(8);
    }
    if tiles.is_empty() {
        tiles = ctx
            .db
            .bookmarks
            .get_all()
            .unwrap_or_default()
            .into_iter()
            .map(|b| (b.url, b.title))
            .take(8)
            .collect();
    }
    let tiles: String = tiles.iter().filter(|(u, _)| is_web_url(u)).map(|(u, t)| tile(u, t)).collect();
    let (greeting, note) = if ctx.private {
        (
            "Private window",
            "<p class=\"note\">History, cookies and site data are discarded when you close it. \
             Downloads and bookmarks you save are kept.</p>"
                .to_string(),
        )
    } else {
        let stats = ctx.db.shields.get_stats().unwrap_or_default();
        let card = |icon: &str, n: u64, label: &str| {
            format!(
                "<a class=\"stat\" href=\"norva://shields\">{}<div><strong>{n}</strong><span class=\"sub\">{label}</span></div></a>",
                icons::svg(icon, "currentColor", 22),
            )
        };
        let blocked = stats.total_all_time.saturating_sub(stats.total_params_stripped) as u64;
        let greeting = match chrono::Timelike::hour(&chrono::Local::now()) {
            5..=11 => "Good morning",
            12..=17 => "Good afternoon",
            _ => "Good evening",
        };
        (
            greeting,
            format!(
                "<div class=\"stats\">{}{}</div>",
                card("shield", blocked, "trackers and ads blocked"),
                card("copy", stats.total_params_stripped as u64, "tracking parameters removed"),
            ),
        )
    };
    format!(
        "<div class=\"hero\"><h1>{greeting}</h1><p class=\"date\">{}</p><form class=\"search\" data-a=\"search\">\
         <input name=\"q\" autocomplete=\"off\" placeholder=\"Search {} or enter address\"></form>\
         <div class=\"tiles\">{tiles}</div>{note}</div>",
        chrono::Local::now().format("%A, %-d %B"),
        esc(&engine.name),
    )
}

/// A filterable list of link rows with a delete button each.
fn list(rows: String, empty: &str) -> String {
    if rows.is_empty() {
        format!("<div class=\"card empty\">{}</div>", esc(empty))
    } else {
        format!("<div class=\"card\">{rows}</div>")
    }
}

fn link_row(url: &str, title: &str, sub: &str, action: &str, id: i64) -> String {
    let title = if title.is_empty() { url } else { title };
    let href = if is_web_url(url) || url.starts_with("norva://") {
        format!(" href=\"{}\"", esc(url))
    } else {
        String::new()
    };
    format!(
        "<div class=\"row\" data-row><a class=\"grow\"{href}><span>{}</span><span class=\"sub\">{}</span></a>\
         <button data-a=\"{action}\" data-id=\"{id}\" title=\"Remove\">✕</button></div>",
        esc(title),
        esc(sub),
    )
}

fn history(ctx: &PageContext) -> String {
    let rows: String = ctx
        .db
        .history
        .get_recent(500)
        .unwrap_or_default()
        .iter()
        .map(|e| {
            let day = util::local_time(&e.visit_time);
            link_row(&e.url, &e.title, &format!("{day} · {}", e.url), "history-delete", e.id)
        })
        .collect();
    format!(
        "<h1>History</h1><div class=\"tools\"><input data-filter placeholder=\"Filter history\">\
         <button data-a=\"clear-data\">Clear browsing data…</button></div>{}",
        list(rows, "Nothing here yet.")
    )
}

fn bookmarks(ctx: &PageContext) -> String {
    let rows: String = ctx
        .db
        .bookmarks
        .get_all()
        .unwrap_or_default()
        .iter()
        .map(|b| {
            let sub = if b.folder.is_empty() || b.folder == "Bookmarks" {
                b.url.clone()
            } else {
                format!("{} · {}", b.folder, b.url)
            };
            link_row(&b.url, &b.title, &sub, "bookmark-delete", b.id)
        })
        .collect();
    format!(
        "<h1>Bookmarks</h1><form class=\"tools\" data-a=\"bookmark-add\">\
         <input name=\"url\" placeholder=\"https://…\" required><input name=\"title\" placeholder=\"Title\">\
         <button>Add</button></form><div class=\"tools\"><input data-filter placeholder=\"Filter bookmarks\">\
         <button data-a=\"bookmarks-import\">Import…</button><button data-a=\"bookmarks-export\">Export…</button></div>{}",
        list(rows, "Press Ctrl+D on any page to bookmark it.")
    )
}

fn downloads(ctx: &PageContext) -> String {
    let rows: String = ctx
        .db
        .downloads
        .get_recent(200)
        .unwrap_or_default()
        .iter()
        .map(|d| {
            let size = crate::util::human_size(d.file_size_bytes.max(0) as u64);
            format!(
                "<div class=\"row\" data-row><div class=\"grow\"><span>{}</span><span class=\"sub\">{} · {} · {}</span></div>\
                 <button data-a=\"download-show\" data-id=\"{id}\">Show in folder</button>\
                 <button data-a=\"download-remove\" data-id=\"{id}\" title=\"Remove from list\">✕</button></div>",
                esc(&d.filename),
                esc(&d.status),
                size,
                esc(&d.url),
                id = d.id,
            )
        })
        .collect();
    format!(
        "<h1>Downloads</h1><div class=\"tools\"><input data-filter placeholder=\"Filter downloads\">\
         <button data-a=\"downloads-clear\">Clear list</button></div>{}",
        list(rows, "No downloads yet.")
    )
}

fn passwords() -> String {
    // Secrets are only ever shown in a native window, never in a web view.
    "<h1>Passwords</h1><div class=\"card empty\"><p>Saved passwords are encrypted with your master password \
     and open in a separate window.</p><p style=\"margin-top:16px\"><button data-a=\"vault\">Open password manager</button></p></div>"
        .to_string()
}

fn shield_toggle(ctx: &PageContext, key: &str, default: bool, label: &str, help: &str) -> String {
    let checked = if ctx.db.shields.is_enabled(key, default) { " checked" } else { "" };
    format!(
        "<label class=\"row\"><div class=\"grow\"><span>{label}</span><span class=\"sub\">{help}</span></div>\
         <input type=\"checkbox\" name=\"{key}\" data-change=\"shield-toggle\"{checked}></label>"
    )
}

fn shields(ctx: &PageContext) -> String {
    let stats = ctx.db.shields.get_stats().unwrap_or_default();
    let saved = util::human_size((stats.estimated_bandwidth_saved_kb.max(0) as u64) * 1024);

    let switches = format!(
        "{}{}{}{}{}{}",
        shield_toggle(ctx, "adblock_enabled", true, "Ad blocking", "Block advertising and cryptominer domains and ad lists"),
        shield_toggle(ctx, "tracker_protection", true, "Tracker protection", "Block analytics, telemetry and fingerprinting domains"),
        shield_toggle(ctx, "cosmetic_filtering", true, "Cosmetic filtering", "Hide ad containers and enabled annoyance banners"),
        shield_toggle(ctx, "strip_tracking_params", true, "Strip tracking parameters", "Remove fbclid, gclid, utm_* and other click tokens (28 total)"),
        shield_toggle(ctx, "fingerprint_defense", true, "Fingerprint defense", "Add per-session canvas read-back noise and send Global Privacy Control"),
        shield_toggle(ctx, "auto_update_filters", false, "Auto-update filter lists daily", "Opt-in HTTPS refresh for enabled lists (off by default)"),
    );

    let lists_html: String = ctx
        .db
        .shields
        .get_filter_lists()
        .unwrap_or_default()
        .iter()
        .map(|l| {
            let checked = if l.enabled { " checked" } else { "" };
            let updated = l
                .last_updated
                .as_deref()
                .map(util::local_time)
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| "Built-in baseline only — click Update now".to_string());
            let rules_label = if l.rule_count > 0 {
                format!("{} rules · ", l.rule_count)
            } else {
                String::new()
            };
            let err_label = l
                .last_error
                .as_deref()
                .map(|e| format!(" · error: {}", esc(e)))
                .unwrap_or_default();
            let remove = if l.url == "local" || l.id.starts_with("custom-") {
                format!(
                    "<button data-a=\"filter-delete\" data-list=\"{}\" title=\"Remove list\">✕</button>",
                    esc(&l.id)
                )
            } else {
                String::new()
            };
            format!(
                "<div class=\"row\"><div class=\"grow\"><span>{}</span>\
                 <span class=\"sub\">{} · {rules_label}{}{err_label}</span></div>\
                 <input type=\"checkbox\" name=\"{}\" data-change=\"filter-toggle\"{checked}>{remove}</div>",
                esc(&l.name),
                esc(&l.category),
                esc(&updated),
                esc(&l.id),
            )
        })
        .collect();

    let status_note = ctx
        .filter_status
        .map(|s| format!("<p class=\"sub\" style=\"margin-bottom:10px\">{}</p>", esc(s)))
        .unwrap_or_default();
    let update_label = if ctx.filter_updating { "Updating…" } else { "Update now" };
    let update_disabled = if ctx.filter_updating { " disabled" } else { "" };

    let custom_rules: String = ctx
        .db
        .shields
        .get_custom_rules()
        .unwrap_or_default()
        .iter()
        .map(|(domain, action)| {
            format!(
                "<div class=\"row\"><div class=\"grow\"><span>{d}</span><span class=\"sub\">{}</span></div>\
                 <button data-a=\"shield-rule-delete\" data-domain=\"{d}\">Remove</button></div>",
                esc(action),
                d = esc(domain),
            )
        })
        .collect();

    let off: String = ctx
        .shields_off
        .iter()
        .map(|h| {
            format!(
                "<div class=\"row\"><div class=\"grow\"><span>{h}</span></div>\
                 <button data-a=\"shields-on\" data-host=\"{h}\">Turn shields on</button></div>",
                h = esc(h)
            )
        })
        .collect();
    let scripts: String = ctx
        .js_off
        .iter()
        .map(|h| {
            format!(
                "<div class=\"row\"><div class=\"grow\"><span>{h}</span></div>\
                 <button data-a=\"js-on\" data-host=\"{h}\">Allow JavaScript</button></div>",
                h = esc(h)
            )
        })
        .collect();
    let log: String = ctx
        .db
        .shields
        .get_recent_blocks(100)
        .unwrap_or_default()
        .iter()
        .map(|e| {
            format!(
                "<div class=\"row\"><div class=\"grow\"><span>{}</span><span class=\"sub\">{} · on {}</span></div></div>",
                esc(&e.blocked_domain),
                esc(e.category.as_str()),
                esc(&e.page_domain),
            )
        })
        .collect();
    format!(
        "<h1>Shields</h1><div class=\"card\">\
         <div class=\"row\"><div class=\"grow\">Ads blocked</div>{}</div>\
         <div class=\"row\"><div class=\"grow\">Trackers blocked</div>{}</div>\
         <div class=\"row\"><div class=\"grow\">Fingerprinting scripts blocked</div>{}</div>\
         <div class=\"row\"><div class=\"grow\">Cryptominers blocked</div>{}</div>\
         <div class=\"row\"><div class=\"grow\">Tracking parameters removed</div>{}</div>\
         <div class=\"row\"><div class=\"grow\">Estimated bandwidth saved</div>{saved}</div></div>\
         <h2>Protection</h2><div class=\"card\">{switches}</div>\
         <h2>Filter lists</h2>\
         <div class=\"tools\">\
         <button class=\"primary\" data-a=\"filter-update\"{update_disabled}>{update_label}</button>\
         <button data-a=\"filter-import\">Import local list…</button></div>\
         {status_note}{}\
         <form class=\"tools\" data-a=\"filter-add\" style=\"margin-top:10px\">\
         <input name=\"name\" placeholder=\"List name\" required>\
         <input name=\"url\" placeholder=\"https://example.com/list.txt\" required>\
         <select name=\"category\"><option value=\"ad\">Ads</option><option value=\"tracker\">Trackers</option><option value=\"annoyance\">Annoyances</option></select>\
         <button>Add list</button></form>\
         <h2>Custom domain rules</h2>\
         <form class=\"tools\" data-a=\"shield-rule-add\">\
         <input name=\"domain\" placeholder=\"domain.example\" required>\
         <select name=\"action\"><option value=\"block\">Block</option><option value=\"allow\">Allow</option></select>\
         <button>Add rule</button></form>{}\
         <h2>Sites with shields off</h2>{}<h2>Sites with JavaScript off</h2>{}\
         <h2>Recently blocked</h2><div class=\"tools\"><button data-a=\"shields-clear-events\">Clear log</button></div>{}",
        stats.total_ads_blocked,
        stats.total_trackers_blocked,
        stats.total_fingerprinters_blocked,
        stats.total_cryptominers_blocked,
        stats.total_params_stripped,
        list(lists_html, "No filter lists configured."),
        list(custom_rules, "No custom domain rules yet."),
        list(off, "Shields are on everywhere."),
        list(scripts, "JavaScript is on everywhere. Switch it off per site from the address bar's lock icon."),
        list(log, "Nothing blocked yet."),
    )
}

fn permissions(ctx: &PageContext) -> String {
    let rules: String = ctx
        .db
        .permissions
        .get_all_permissions()
        .unwrap_or_default()
        .iter()
        .map(|p| {
            format!(
                "<div class=\"row\"><div class=\"grow\"><span>{d}</span><span class=\"sub\">camera: {} · microphone: {} · location: {}</span></div>\
                 <button data-a=\"permission-reset\" data-host=\"{d}\">Reset</button></div>",
                p.camera.as_str(),
                p.microphone.as_str(),
                p.location.as_str(),
                d = esc(&p.domain),
            )
        })
        .collect();
    let audit: String = ctx
        .db
        .permissions
        .get_recent_audits(100)
        .unwrap_or_default()
        .iter()
        .map(|a| {
            format!(
                "<div class=\"row\"><div class=\"grow\"><span>{}</span><span class=\"sub\">{} · {} · {}</span></div></div>",
                esc(&a.domain),
                esc(&a.permission_type),
                esc(&a.decision),
                util::local_time(&a.timestamp),
            )
        })
        .collect();
    format!(
        "<h1>Permissions</h1><p class=\"sub\">Sites get no access to your devices until you allow it.</p>\
         <h2>Remembered sites</h2>{}<h2>Recent requests</h2><div class=\"tools\">\
         <button data-a=\"audit-clear\">Clear log</button></div>{}",
        list(rules, "No remembered sites."),
        list(audit, "No requests yet."),
    )
}

fn toggle(ctx: &PageContext, key: &str, default: &str, label: &str, help: &str) -> String {
    let checked = if ctx.pref(key, default) == "true" { " checked" } else { "" };
    format!(
        "<label class=\"row\"><div class=\"grow\"><span>{label}</span><span class=\"sub\">{help}</span></div>\
         <input type=\"checkbox\" name=\"{key}\" data-change=\"pref\"{checked}></label>"
    )
}

/// A labelled drop-down bound to a preference.
fn choice(ctx: &PageContext, key: &str, default: &str, label: &str, help: &str, options: &[(&str, &str)]) -> String {
    let current = ctx.pref(key, default);
    let options: String = options
        .iter()
        .map(|(value, name)| {
            let selected = if *value == current { " selected" } else { "" };
            format!("<option value=\"{value}\"{selected}>{name}</option>")
        })
        .collect();
    format!(
        "<label class=\"row\"><div class=\"grow\"><span>{label}</span><span class=\"sub\">{help}</span></div>\
         <select name=\"{key}\" data-change=\"pref\">{options}</select></label>"
    )
}

fn settings(ctx: &PageContext) -> String {
    let engines = ctx.db.settings.get_all_search_engines().unwrap_or_default();
    let options: String = engines
        .iter()
        .map(|e| {
            let selected = if e.is_default { " selected" } else { "" };
            format!("<option value=\"{}\"{selected}>{} ({})</option>", esc(&e.id), esc(&e.name), esc(&e.bang))
        })
        .collect();
    let theme = choice(ctx, "theme", "dark", "Theme", "Applies to NORVA and to sites that follow it",
        &[("dark", "Dark"), ("light", "Light"), ("system", "System")]);
    let zoom = choice(ctx, "zoom_default", "1", "Default zoom", "Sites you zoom yourself keep their own level",
        &[("0.8", "80%"), ("0.9", "90%"), ("1", "100%"), ("1.1", "110%"), ("1.25", "125%"), ("1.5", "150%")]);
    let saver = choice(ctx, "memory_saver", "30", "Memory saver", "Unload idle background tabs; they reload when opened",
        &[("0", "Off"), ("5", "After 5 minutes"), ("30", "After 30 minutes"), ("120", "After 2 hours")]);
    format!(
        "<h1>Settings</h1>\
         <h2>Appearance</h2><div class=\"card\">{theme}{vertical}{bar}{zoom}</div>\
         <h2>Startup and performance</h2><div class=\"card\">{restore}{saver}\
         <div class=\"row\"><div class=\"grow\"><span>Default browser</span><span class=\"sub\">Open links from other apps in NORVA</span></div>\
         <button data-a=\"default-browser\">Make default</button></div></div>\
         <h2>Search</h2><div class=\"card\">\
         <label class=\"row\"><div class=\"grow\">Default search engine</div><select data-change=\"engine\">{options}</select></label></div>\
         <form class=\"tools\" data-a=\"engine-add\" style=\"margin-top:10px\">\
         <input name=\"name\" placeholder=\"Name\" required><input name=\"template\" placeholder=\"https://example.com/?q={{}}\" required>\
         <input name=\"bang\" placeholder=\"!bang\" required><button>Add engine</button></form>\
         <h2>Privacy and security</h2><div class=\"card\">{https}{fingerprint}{clear_exit}\
         <div class=\"row\"><div class=\"grow\"><span>Browsing data</span><span class=\"sub\">History, cookies, cache and site storage</span></div>\
         <button class=\"danger\" data-a=\"clear-data\">Clear…</button></div></div>\
         <h2>Proxy</h2><form class=\"tools\" data-a=\"proxy\"><input name=\"url\" value=\"{proxy}\" \
         placeholder=\"socks5://127.0.0.1:9050  (empty = system default)\"><button class=\"primary\">Apply</button></form>\
         <p class=\"sub\">Point this at a running Tor client to browse through Tor. A proxy alone does not make you anonymous.</p>\
         <p class=\"sub\" style=\"margin-top:24px\">NORVA {version} · no telemetry</p>",
        vertical = toggle(ctx, "vertical_tabs", "false", "Vertical tabs", "Ctrl+Shift+E"),
        restore = toggle(ctx, "restore_session", "false", "Reopen tabs on startup", "Pinned tabs are always reopened"),
        bar = toggle(ctx, "bookmarks_bar", "true", "Show bookmarks bar", "Ctrl+Shift+B"),
        https = toggle(ctx, "https_only", "true", "HTTPS-only", "Upgrade every connection; ask before using HTTP"),
        fingerprint = {
            let checked = if ctx.db.shields.is_enabled("fingerprint_defense", true) { " checked" } else { "" };
            format!(
                "<label class=\"row\"><div class=\"grow\"><span>Resist fingerprinting</span>\
                 <span class=\"sub\">Adds noise to canvas reads and sends Global Privacy Control</span></div>\
                 <input type=\"checkbox\" name=\"fingerprint\" data-change=\"pref\"{checked}></label>"
            )
        },
        clear_exit = toggle(ctx, "clear_on_exit", "false", "Clear browsing data on quit", "Forget history, cookies and cache every time"),
        proxy = esc(&ctx.pref("proxy", "")),
        version = env!("CARGO_PKG_VERSION"),
    )
}
