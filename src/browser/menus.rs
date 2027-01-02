// ============================================================================
// NORVA: Native Open-source Rust-based Virtual Access
// File: src/browser/menus.rs
// Description: Toolbar popovers: main menu, site information, shields,
//              back/forward lists and downloads.
// ============================================================================

use std::rc::{Rc, Weak};

use gtk::glib;
use gtk::prelude::*;
use webkit2gtk::*;

use super::app::{Transfer, TransferState};
use super::widgets::*;
use super::window::{Cmd, Window};
use crate::ui::icons;
use crate::util;

impl Window {
    /// A menu row that closes its popover and runs `action`.
    fn row(
        self: &Rc<Self>,
        pop: &gtk::Popover,
        rows: &gtk::Box,
        (icon, label, hint): (&str, &str, &str),
        action: impl Fn(&Rc<Window>) + 'static,
    ) {
        let row = menu_row(icon, label, hint);
        let (weak, pop) = (Rc::downgrade(self), pop.clone());
        row.connect_clicked(move |_| {
            pop.popdown();
            if let Some(window) = weak.upgrade() {
                action(&window);
            }
        });
        rows.pack_start(&row, false, false, 0);
    }

    pub(super) fn history_menu(self: &Rc<Self>, anchor: &gtk::Button, backward: bool) {
        let Some(list) = self.active_tab().and_then(|t| t.view.back_forward_list()) else { return };
        let mut items = if backward { list.back_list_with_limit(12) } else { list.forward_list_with_limit(12) };
        if backward {
            items.reverse();
        }
        if items.is_empty() {
            return;
        }
        let pop = popover(anchor);
        let rows = vbox(1);
        for item in items {
            let title = item.title().filter(|t| !t.is_empty()).or_else(|| item.uri()).unwrap_or_default();
            self.row(&pop, &rows, ("", &title, ""), move |window| {
                if let Some(tab) = window.active_tab() {
                    tab.view.go_to_back_forward_list_item(&item);
                }
            });
        }
        pop.add(&rows);
        rows.show_all();
        pop.popup();
    }

    /// Connection, JavaScript and stored data for the current site.
    pub(super) fn site_popover(self: &Rc<Self>) {
        let Some(tab) = self.active_tab() else { return };
        let url = tab.url();
        let Some(host) = util::host_of(&url).filter(|_| util::is_web_url(&url)) else { return };
        let pop = popover(&self.lock);
        let rows = vbox(6);
        rows.set_size_request(290, -1);

        let heading = gtk::Label::new(Some(&host));
        class(&heading, "heading");
        heading.set_xalign(0.0);
        heading.set_ellipsize(gtk::pango::EllipsizeMode::End);
        rows.pack_start(&heading, false, false, 4);
        let secure = !tab.failed.get()
            && url.starts_with("https://")
            && tab.view.tls_info().is_some_and(|(_, e)| e.is_empty());
        let status = hbox(9);
        let (icon, text) = if secure {
            ("lock@good", "Connection is encrypted and the certificate is valid.")
        } else {
            ("warning@warn", "Connection is not encrypted. Don't enter anything sensitive.")
        };
        let image = icons::image(icon);
        image.set_valign(gtk::Align::Start);
        status.pack_start(&image, false, false, 0);
        status.pack_start(&wrapped_label(text), true, true, 0);
        rows.pack_start(&status, false, false, 0);
        rows.pack_start(&separator(), false, false, 2);

        let script = hbox(16);
        let name = gtk::Label::new(Some("JavaScript"));
        name.set_xalign(0.0);
        let switch = gtk::Switch::new();
        switch.set_active(!self.app.js_off().contains(&host));
        switch.set_valign(gtk::Align::Center);
        script.pack_start(&name, true, true, 6);
        script.pack_end(&switch, false, false, 6);
        rows.pack_start(&script, false, false, 0);
        let (weak, pop_ref, id, site) = (Rc::downgrade(self), pop.clone(), tab.id, host.clone());
        switch.connect_active_notify(move |switch| {
            pop_ref.popdown();
            if let Some(window) = weak.upgrade() {
                window.app.set_js(&site, switch.is_active());
                if let Some(tab) = window.tab(id) {
                    tab.view.reload();
                }
            }
        });

        let (site, id) = (host.clone(), tab.id);
        self.row(&pop, &rows, ("trash", "Delete this site's cookies and data", ""), move |window| {
            let weak = Rc::downgrade(window);
            window.app.clear_site_data(&site, window.private, move || {
                if let Some(window) = weak.upgrade() {
                    window.toast("Site data deleted");
                    if let Some(tab) = window.tab(id) {
                        tab.view.reload();
                    }
                }
            });
        });
        self.row(&pop, &rows, ("settings", "Permissions…", ""), |window| {
            window.run(Cmd::Page("norva://permissions"));
        });

        pop.add(&rows);
        rows.show_all();
        pop.popup();
    }

    pub(super) fn shield_popover(self: &Rc<Self>) {
        let Some(tab) = self.active_tab() else { return };
        let url = tab.url();
        let pop = popover(&self.shield);
        let rows = vbox(6);
        rows.set_size_request(290, -1);

        if let Some(host) = util::host_of(&url).filter(|_| util::is_web_url(&url)) {
            let on = !self.app.shields_off().contains(&host);
            let top = hbox(16);
            let name = gtk::Label::new(Some(&host));
            class(&name, "heading");
            name.set_xalign(0.0);
            name.set_ellipsize(gtk::pango::EllipsizeMode::End);
            let switch = gtk::Switch::new();
            switch.set_active(on);
            switch.set_valign(gtk::Align::Center);
            top.pack_start(&name, true, true, 6);
            top.pack_end(&switch, false, false, 6);
            rows.pack_start(&top, false, false, 2);

            let global_on = self.app.db.shields.is_enabled("adblock_enabled", true)
                || self.app.db.shields.is_enabled("tracker_protection", true);
            let count = tab.blocked.borrow().len();
            let text = if !global_on {
                "Ad blocking and tracker protection are turned off globally in Shields."
                    .to_string()
            } else if on {
                let noun = if count == 1 { "host" } else { "hosts" };
                format!("Shields are on. {count} unique tracker or ad {noun} blocked on this page.")
            } else {
                "Shields are off for this site.".to_string()
            };
            rows.pack_start(&wrapped_label(&text), false, false, 0);

            let (weak, pop_ref, id) = (Rc::downgrade(self), pop.clone(), tab.id);
            switch.connect_active_notify(move |switch| {
                pop_ref.popdown();
                if let Some(window) = weak.upgrade() {
                    let weak: Weak<Window> = weak.clone();
                    window.app.set_shields(&host, switch.is_active(), move |_| {
                        if let Some(tab) = weak.upgrade().and_then(|w| w.tab(id)) {
                            tab.view.reload();
                        }
                    });
                }
            });
        }

        self.row(&pop, &rows, ("shield", "Shields report", ""), |window| {
            window.run(Cmd::Page("norva://shields"));
        });
        pop.add(&rows);
        rows.show_all();
        pop.popup();
    }

    pub(super) fn main_menu(self: &Rc<Self>) {
        let pop = popover(&self.menu);
        let rows = vbox(1);
        rows.set_size_request(290, -1);

        let item = |icon: &str, label: &str, hint: &str, cmd: Cmd| {
            self.row(&pop, &rows, (icon, label, hint), move |window| window.run(cmd));
        };
        let line = || rows.pack_start(&separator(), false, false, 4);

        item("plus", "New tab", "Ctrl+T", Cmd::NewTab);
        item("window", "New window", "Ctrl+N", Cmd::NewWindow);
        item("private", "New private window", "Ctrl+Shift+N", Cmd::PrivateWindow);
        item("search", "Search tabs and commands", "Ctrl+Shift+A", Cmd::Switcher);
        line();
        item("history", "History", "Ctrl+H", Cmd::Page("norva://history"));
        item("download", "Downloads", "Ctrl+J", Cmd::Page("norva://downloads"));
        item("bookmark", "Bookmarks", "Ctrl+B", Cmd::Page("norva://bookmarks"));
        item("key", "Passwords", "", Cmd::Passwords);
        line();

        let zoom = hbox(2);
        let name = gtk::Label::new(Some("Zoom"));
        name.set_xalign(0.0);
        zoom.pack_start(&name, true, true, 10);
        let level = self.active_tab().map_or(1.0, |t| t.view.zoom_level());
        let percent = format!("{:.0}%", level * 100.0);
        for (label, cmd) in [("−", Cmd::ZoomOut), (percent.as_str(), Cmd::ZoomReset), ("+", Cmd::ZoomIn)] {
            let button = gtk::Button::with_label(label);
            let weak = Rc::downgrade(self);
            button.connect_clicked(move |button| {
                if let Some(window) = weak.upgrade() {
                    window.run(cmd);
                    if matches!(cmd, Cmd::ZoomReset)
                        && let Some(tab) = window.active_tab()
                    {
                        button.set_label(&format!("{:.0}%", tab.view.zoom_level() * 100.0));
                    }
                }
            });
            zoom.pack_start(&button, false, false, 0);
        }
        let fullscreen = icon_button("fullscreen", "Full screen (F11)");
        let (weak, pop_ref) = (Rc::downgrade(self), pop.clone());
        fullscreen.connect_clicked(move |_| {
            pop_ref.popdown();
            if let Some(window) = weak.upgrade() {
                window.run(Cmd::Fullscreen);
            }
        });
        zoom.pack_start(&fullscreen, false, false, 0);
        rows.pack_start(&zoom, false, false, 0);
        line();

        item("search", "Find in page", "Ctrl+F", Cmd::Find);
        item("reader", "Reader view", "", Cmd::Reader);
        item("camera", "Screenshot page", "Ctrl+Shift+S", Cmd::Screenshot);
        item("copy", "Copy clean link", "Ctrl+Shift+C", Cmd::CopyLink);
        item("print", "Print…", "Ctrl+P", Cmd::Print);
        item("save", "Save page…", "Ctrl+S", Cmd::SavePage);
        item("code", "Developer tools", "F12", Cmd::DevTools);
        line();
        item("panel", "Vertical tabs", "Ctrl+Shift+E", Cmd::VerticalTabs);
        item("trash", "Clear browsing data…", "Ctrl+Shift+Del", Cmd::ClearData);
        item("settings", "Settings", "Ctrl+,", Cmd::Page("norva://settings"));
        item("power", "Quit", "Ctrl+Q", Cmd::Quit);

        pop.add(&rows);
        rows.show_all();
        pop.popup();
    }

    // ---- downloads ---------------------------------------------------------------

    fn visible_transfers(&self) -> Vec<Rc<Transfer>> {
        let transfers = self.app.transfers.borrow();
        transfers.iter().filter(|t| !t.private || self.private).rev().take(8).cloned().collect()
    }

    /// Shows the toolbar button once there is something to show.
    pub fn downloads_changed(self: &Rc<Self>, started: bool) {
        let any = !self.visible_transfers().is_empty();
        self.downloads.set_visible(any);
        let open = self.downloads_popover.borrow().as_ref().is_some_and(|p| p.is_visible());
        if any && (started && self.win.is_active() || open) {
            // Wait for the button to be laid out before anchoring to it.
            let weak = Rc::downgrade(self);
            glib::idle_add_local_once(move || {
                if let Some(window) = weak.upgrade() {
                    window.show_downloads();
                }
            });
        }
    }

    pub(super) fn show_downloads(self: &Rc<Self>) {
        let previous = self.downloads_popover.borrow_mut().take();
        if let Some(previous) = previous {
            previous.popdown();
        }
        let pop = popover(&self.downloads);
        let rows = vbox(8);
        rows.set_size_request(330, -1);
        let mut bars = Vec::new();

        for transfer in self.visible_transfers() {
            let row = hbox(8);
            let info = vbox(3);
            let name = gtk::Label::new(Some(&transfer.name()));
            name.set_xalign(0.0);
            name.set_ellipsize(gtk::pango::EllipsizeMode::Middle);
            name.set_max_width_chars(34);
            info.pack_start(&name, false, false, 0);
            let state = transfer.state.get();
            if state == TransferState::Active {
                let bar = gtk::ProgressBar::new();
                bar.set_fraction(transfer.download.estimated_progress());
                info.pack_start(&bar, false, false, 0);
                bars.push((transfer.clone(), bar));
            } else {
                let text = if state == TransferState::Done {
                    util::human_size(transfer.download.received_data_length())
                } else {
                    "Failed".to_string()
                };
                let label = gtk::Label::new(Some(&text));
                class(&label, "dim");
                label.set_xalign(0.0);
                info.pack_start(&label, false, false, 0);
            }
            row.pack_start(&info, true, true, 4);

            let button = if state == TransferState::Active {
                icon_button("close", "Cancel")
            } else {
                // Opens the folder, never the file itself.
                icon_button("folder", "Show in folder")
            };
            let weak = Rc::downgrade(self);
            button.connect_clicked(move |_| {
                if transfer.state.get() == TransferState::Active {
                    transfer.download.cancel();
                } else if let Some(window) = weak.upgrade() {
                    window.show_folder(&transfer.path.borrow());
                }
            });
            row.pack_end(&button, false, false, 0);
            rows.pack_start(&row, false, false, 0);
        }

        self.row(&pop, &rows, ("download", "All downloads", "Ctrl+J"), |window| {
            window.run(Cmd::Page("norva://downloads"));
        });
        pop.add(&rows);
        rows.show_all();
        pop.popup();

        // Animate progress only while the popover is open.
        if !bars.is_empty() {
            let pop_ref = pop.downgrade();
            glib::timeout_add_local(std::time::Duration::from_millis(250), move || {
                if !pop_ref.upgrade().is_some_and(|p| p.is_visible()) {
                    return glib::ControlFlow::Break;
                }
                for (transfer, bar) in &bars {
                    bar.set_fraction(transfer.download.estimated_progress());
                }
                glib::ControlFlow::Continue
            });
        }
        *self.downloads_popover.borrow_mut() = Some(pop);
    }

    pub fn show_folder(&self, file: &std::path::Path) {
        if let Some(folder) = file.parent()
            && let Ok(uri) = glib::filename_to_uri(folder, None)
        {
            let _ = gtk::show_uri_on_window(Some(&self.win), &uri, gtk::current_event_time());
        }
    }
}
