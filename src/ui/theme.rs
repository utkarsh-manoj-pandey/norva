// ============================================================================
// NORVA: Native Open-source Rust-based Virtual Access
// File: src/ui/theme.rs
// Description: GTK styling for the browser chrome, dark and light.
// ============================================================================

use gtk::prelude::*;

/// Above the user's `gtk.css`, so desktop colour schemes cannot bleed into
/// the browser chrome.
const PRIORITY: u32 = gtk::STYLE_PROVIDER_PRIORITY_USER + 100;

/// Whether the desktop itself is configured for dark applications.
fn system_prefers_dark() -> bool {
    std::env::var("GTK_THEME").map(|t| t.to_lowercase().contains("dark")).unwrap_or_else(|_| {
        gtk::Settings::default()
            .and_then(|s| s.gtk_theme_name())
            .is_some_and(|t| t.to_lowercase().contains("dark"))
    })
}

/// Resolves the `theme` preference (`dark`, `light` or `system`).
pub fn is_dark(preference: &str) -> bool {
    match preference {
        "light" => false,
        "system" => system_prefers_dark(),
        _ => true,
    }
}

/// The complete stylesheet for one theme.
pub fn stylesheet(dark: bool) -> String {
    // bg: title bar, surface: toolbar and active tab, field: inputs.
    let colors = if dark {
        ["#101117", "#1c1d26", "#111219", "#eaebf3", "#9295a8", "#2b2d3a", "#8d8ff8", "#ffffff", "#22163a"]
    } else {
        ["#e2e4ec", "#fbfbfd", "#eceef3", "#1b1d27", "#62667a", "#d8dae4", "#4f51d8", "#000000", "#e6dafd"]
    };
    let names = ["bg", "surface", "field", "fg", "muted", "line", "accent", "strong", "private"];
    let mut css: String = names
        .iter()
        .zip(colors)
        .map(|(name, color)| format!("@define-color n_{name} {color};\n"))
        .collect();
    css.push_str(CSS);
    css
}

/// Loads (or reloads) the chrome stylesheet into `provider`.
pub fn apply(provider: &gtk::CssProvider, dark: bool) {
    if let Err(err) = provider.load_from_data(stylesheet(dark).as_bytes()) {
        eprintln!("norva: theme CSS error: {err}");
    }
    super::icons::set_dark(dark);
    if let Some(settings) = gtk::Settings::default() {
        // WebKit derives `prefers-color-scheme` from this.
        settings.set_gtk_application_prefer_dark_theme(dark);
    }
}

/// Registers a provider for the default screen.
pub fn install() -> gtk::CssProvider {
    let provider = gtk::CssProvider::new();
    if let Some(screen) = gtk::gdk::Screen::default() {
        gtk::StyleContext::add_provider_for_screen(&screen, &provider, PRIORITY);
    }
    provider
}

const CSS: &str = r#"
window.norva, dialog.norva { background-color: @n_surface; color: @n_fg; font-size: 13px; }
.norva * { text-shadow: none; -gtk-icon-shadow: none; }
.norva label { color: inherit; }
window.norva decoration {
  border: none; border-radius: 0; margin: 4px; box-shadow: 0 2px 10px rgba(0, 0, 0, 0.45);
  background: none;
}
window.norva.maximized decoration, window.norva.fullscreen decoration { margin: 0; box-shadow: none; }

.norva button {
  background: none; background-image: none; border: none; box-shadow: none; outline: none;
  color: @n_fg; border-radius: 9px; min-height: 30px; min-width: 30px; padding: 1px 6px;
  transition: background-color 120ms ease;
}
.norva button:hover { background-color: alpha(@n_strong, 0.09); }
.norva button:active, .norva button:checked { background-color: alpha(@n_strong, 0.15); }
.norva button:focus { box-shadow: 0 0 0 1px alpha(@n_accent, 0.55); }
.norva button:disabled { background: none; }
.norva button:disabled image { opacity: 0.32; }

.norva tooltip, .norva tooltip.background { border-radius: 8px; }

/* Title bar and tabs */
.norva headerbar {
  background: @n_bg; background-image: none; border: none; box-shadow: none; border-radius: 0;
  min-height: 42px; padding: 0 6px;
}
.norva .tabs { margin-top: 7px; }
.norva .tab {
  background-color: transparent; border-radius: 11px 11px 0 0; padding: 0 5px 0 11px;
  min-height: 35px; color: @n_muted; transition: background-color 120ms ease;
}
.norva .tab:hover { background-color: alpha(@n_strong, 0.07); }
.norva .tab.active { background-color: @n_surface; color: @n_fg; }
.norva .tab.asleep { opacity: 0.55; }
.norva .tab label { font-size: 12px; }
.norva .tab button { min-height: 20px; min-width: 20px; padding: 0; border-radius: 6px; }
.norva .tab.pinned { padding: 0 11px; }
.norva .new-tab { margin: 7px 2px 3px 4px; border-radius: 16px; }
.norva .window-controls button { min-height: 26px; min-width: 26px; border-radius: 13px; margin: 0 1px; }
.norva .window-controls button.close:hover { background-color: #e5484d; }
.norva .page-title { font-weight: bold; color: @n_muted; font-size: 12px; }

window.norva.private headerbar, window.norva.private .sidebar { background-color: @n_private; }
.norva .badge {
  background-color: alpha(@n_accent, 0.2); color: @n_accent; border-radius: 11px;
  padding: 3px 11px; font-size: 11px; font-weight: bold; margin: 0 8px;
}

/* Vertical tabs */
.norva .sidebar { background-color: @n_bg; border-right: 1px solid @n_line; padding: 6px; }
.norva .sidebar .tabs { margin-top: 0; }
.norva .sidebar .tab { border-radius: 9px; min-height: 34px; margin-bottom: 2px; padding: 0 5px 0 10px; }
.norva .sidebar .new-tab { margin: 4px 0 0 0; border-radius: 9px; }

/* Toolbar and address bar */
.norva .toolbar { background-color: @n_surface; padding: 6px 8px; }
.norva .omnibox {
  background-color: @n_field; border: 1px solid transparent; border-radius: 19px;
  padding: 1px 4px; margin: 0 8px; transition: border-color 120ms ease;
}
.norva .omnibox:hover { border-color: @n_line; }
.norva .omnibox.focused { border-color: @n_accent; box-shadow: 0 0 0 2px alpha(@n_accent, 0.22); }
.norva .omnibox entry {
  background: none; border: none; box-shadow: none; outline: none; color: @n_fg;
  caret-color: @n_accent; min-height: 32px; padding: 0 6px;
}
.norva .omnibox entry selection, .norva entry selection { background-color: alpha(@n_accent, 0.4); color: @n_fg; }
.norva .omnibox entry progress {
  background: none; border: none; border-bottom: 2px solid @n_accent; box-shadow: none; margin: 0 4px;
}
.norva .omnibox button { min-height: 28px; min-width: 28px; border-radius: 14px; }
.norva .warn, .norva .warn label { color: #e5a00d; }
.norva .count { font-size: 11px; font-weight: bold; color: @n_accent; }

.norva .bookmarks { background-color: @n_surface; padding: 0 9px 5px 9px; }
.norva .bookmarks button { font-size: 12px; min-height: 25px; color: @n_muted; padding: 1px 9px; }
.norva .bookmarks button:hover { color: @n_fg; }
.norva .separator { background-color: @n_line; min-height: 1px; }

.norva .bar { background-color: alpha(@n_accent, 0.14); padding: 7px 14px; }
.norva .bar button { border: 1px solid @n_line; background-color: @n_surface; padding: 2px 14px; }
.norva .bar button.suggested, .norva button.suggested {
  background-color: @n_accent; border-color: @n_accent; color: #fff;
}
.norva .bar checkbutton { color: @n_fg; }
.norva .find { background-color: @n_surface; padding: 5px 10px; }
.norva entry {
  background-color: @n_field; background-image: none; color: @n_fg; caret-color: @n_accent;
  border: 1px solid @n_line; border-radius: 9px; box-shadow: none; min-height: 30px; padding: 0 9px;
}
.norva entry:focus { border-color: @n_accent; }
.norva .omnibox entry:focus { border: none; }
.norva .status {
  background-color: @n_surface; color: @n_muted; border: 1px solid @n_line;
  border-radius: 0 9px 0 0; padding: 3px 11px; font-size: 11px;
}

/* Popovers and menus */
.norva popover, popover.norva {
  background-color: @n_surface; color: @n_fg; padding: 7px; border-radius: 14px; border: 1px solid @n_line;
  box-shadow: 0 2px 8px rgba(0, 0, 0, 0.3);
}
popover.norva button { padding: 4px 10px; }
popover.norva list, popover.norva row { background: none; color: @n_fg; }
popover.norva row { border-radius: 9px; padding: 7px 10px; }
popover.norva row:selected, popover.norva row:hover { background-color: alpha(@n_accent, 0.18); color: @n_fg; }
popover.norva .dim, dialog.norva .dim { color: @n_muted; font-size: 11px; }
popover.norva .heading { font-weight: bold; }
popover.norva separator { background-color: @n_line; min-height: 1px; }
popover.norva progressbar trough { min-height: 4px; background-color: @n_line; border: none; }
popover.norva progressbar progress { min-height: 4px; background-color: @n_accent; border: none; }
popover.norva switch { background-color: @n_line; border-color: @n_line; }
popover.norva switch:checked { background-color: @n_accent; }

menu.norva-menu {
  background-color: #1c1d26; color: #eaebf3; border: 1px solid #2b2d3a; border-radius: 10px; padding: 5px;
}
menu.norva-menu menuitem { border-radius: 7px; padding: 5px 12px; }
menu.norva-menu menuitem:hover { background-color: rgba(141, 143, 248, 0.25); }
menu.norva-menu menuitem label { color: #eaebf3; }

/* Dialogs */
dialog.norva button { border: 1px solid @n_line; padding: 3px 14px; }
dialog.norva headerbar { min-height: 38px; }
dialog.norva .title { color: @n_fg; }
"#;
