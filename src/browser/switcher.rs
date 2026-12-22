// ============================================================================
// NORVA: Native Open-source Rust-based Virtual Access
// File: src/browser/switcher.rs
// Description: Search across open tabs, recently closed pages and commands.
// ============================================================================

use std::rc::{Rc, Weak};

use gtk::prelude::*;
use gtk::{gdk, glib};

use super::widgets::*;
use super::window::{Cmd, Window};
use crate::ui::icons;

enum Target {
    Tab(Weak<Window>, u64),
    Closed(String),
    Command(Cmd),
}

struct Item {
    icon: &'static str,
    title: String,
    detail: String,
    target: Target,
}

const COMMANDS: &[(&str, &str, &str, Cmd)] = &[
    ("plus", "New tab", "Ctrl+T", Cmd::NewTab),
    ("private", "New private window", "Ctrl+Shift+N", Cmd::PrivateWindow),
    ("copy", "Duplicate tab", "", Cmd::DuplicateTab),
    ("panel", "Toggle vertical tabs", "Ctrl+Shift+E", Cmd::VerticalTabs),
    ("bookmark", "Toggle bookmarks bar", "Ctrl+Shift+B", Cmd::BookmarksBar),
    ("reader", "Reader view", "", Cmd::Reader),
    ("camera", "Screenshot page", "Ctrl+Shift+S", Cmd::Screenshot),
    ("copy", "Copy clean link", "Ctrl+Shift+C", Cmd::CopyLink),
    ("code", "View page source", "Ctrl+U", Cmd::ViewSource),
    ("history", "History", "Ctrl+H", Cmd::Page("norva://history")),
    ("bookmark", "Bookmarks", "Ctrl+B", Cmd::Page("norva://bookmarks")),
    ("download", "Downloads", "Ctrl+J", Cmd::Page("norva://downloads")),
    ("shield", "Shields report", "", Cmd::Page("norva://shields")),
    ("settings", "Settings", "Ctrl+,", Cmd::Page("norva://settings")),
    ("key", "Passwords", "", Cmd::Passwords),
    ("upload", "Import bookmarks…", "", Cmd::ImportBookmarks),
    ("download", "Export bookmarks…", "", Cmd::ExportBookmarks),
    ("trash", "Clear browsing data…", "", Cmd::ClearData),
];

impl Window {
    fn switcher_items(self: &Rc<Self>) -> Vec<Item> {
        let mut items = Vec::new();
        let windows = self.app.windows.borrow().clone();
        // Private tabs are listed only inside private windows, and vice versa.
        for window in windows.iter().filter(|w| w.private == self.private) {
            for tab in window.ordered_tabs() {
                items.push(Item {
                    icon: "globe",
                    title: tab.title(),
                    detail: tab.url(),
                    target: Target::Tab(Rc::downgrade(window), tab.id),
                });
            }
        }
        if !self.private {
            for url in self.app.closed.borrow().iter().rev().take(5) {
                items.push(Item {
                    icon: "reopen",
                    title: url.clone(),
                    detail: "Recently closed".into(),
                    target: Target::Closed(url.clone()),
                });
            }
        }
        for &(icon, title, keys, cmd) in COMMANDS {
            items.push(Item { icon, title: title.into(), detail: keys.into(), target: Target::Command(cmd) });
        }
        items
    }

    pub(super) fn switcher(self: &Rc<Self>) {
        let pop = popover(&self.omni);
        pop.set_position(gtk::PositionType::Bottom);
        let content = vbox(6);
        content.set_size_request(560, -1);
        let search = gtk::Entry::new();
        search.set_placeholder_text(Some("Search tabs and commands"));
        let list = gtk::ListBox::new();
        list.set_selection_mode(gtk::SelectionMode::Browse);
        let scroll = gtk::ScrolledWindow::new(gtk::Adjustment::NONE, gtk::Adjustment::NONE);
        scroll.set_policy(gtk::PolicyType::Never, gtk::PolicyType::Automatic);
        scroll.set_min_content_height(380);
        scroll.add(&list);
        content.pack_start(&search, false, false, 0);
        content.pack_start(&scroll, true, true, 0);
        pop.add(&content);

        let items = Rc::new(self.switcher_items());
        let mut keys = Vec::new();
        for item in items.iter() {
            let line = hbox(10);
            line.pack_start(&icons::image(item.icon), false, false, 0);
            let title = gtk::Label::new(Some(&item.title));
            title.set_xalign(0.0);
            title.set_ellipsize(gtk::pango::EllipsizeMode::End);
            title.set_max_width_chars(46);
            line.pack_start(&title, true, true, 0);
            let detail = gtk::Label::new(Some(&item.detail));
            class(&detail, "dim");
            detail.set_ellipsize(gtk::pango::EllipsizeMode::End);
            detail.set_max_width_chars(30);
            line.pack_end(&detail, false, false, 0);
            list.add(&line);
            keys.push(format!("{} {}", item.title, item.detail).to_lowercase());
        }

        let keys = Rc::new(keys);
        let (entry, matching) = (search.clone(), keys.clone());
        let matches = move |index: i32| {
            let query = entry.text().to_lowercase();
            matching.get(index as usize).is_some_and(|k| query.split_whitespace().all(|word| k.contains(word)))
        };
        let matches = Rc::new(matches);
        let filter = matches.clone();
        list.set_filter_func(Some(Box::new(move |row| filter(row.index()))));

        let first = {
            let (list, matches, count) = (list.clone(), matches.clone(), keys.len() as i32);
            move || {
                let row = (0..count).find(|i| matches(*i)).and_then(|i| list.row_at_index(i));
                list.select_row(row.as_ref());
            }
        };
        first();
        let filtered = list.clone();
        search.connect_changed(move |_| {
            filtered.invalidate_filter();
            first();
        });

        let (weak, pop_ref, chosen) = (Rc::downgrade(self), pop.clone(), items.clone());
        list.connect_row_activated(move |_, row| {
            pop_ref.popdown();
            let (Some(window), Some(item)) = (weak.upgrade(), chosen.get(row.index() as usize)) else { return };
            match &item.target {
                Target::Tab(owner, id) => {
                    if let Some(owner) = owner.upgrade() {
                        owner.activate(*id);
                        owner.win.present();
                    }
                }
                Target::Closed(url) => {
                    let mut closed = window.app.closed.borrow_mut();
                    if let Some(at) = closed.iter().rposition(|u| u == url) {
                        closed.remove(at);
                    }
                    drop(closed);
                    window.open_tab(url, true);
                }
                Target::Command(cmd) => {
                    // Let the popover release focus first.
                    let cmd = *cmd;
                    glib::idle_add_local_once(move || window.run(cmd));
                }
            }
        });

        let (rows, matches, count) = (list.clone(), matches.clone(), keys.len() as i32);
        search.connect_key_press_event(move |_, event| {
            let step = match event.keyval() {
                gdk::keys::constants::Down => 1,
                gdk::keys::constants::Up => -1,
                _ => return glib::Propagation::Proceed,
            };
            let visible: Vec<i32> = (0..count).filter(|i| matches(*i)).collect();
            let at = rows.selected_row().and_then(|r| visible.iter().position(|i| *i == r.index()));
            if !visible.is_empty() {
                let next = at.map_or(0, |a| (a as i32 + step).rem_euclid(visible.len() as i32));
                let row = rows.row_at_index(visible[next as usize]);
                rows.select_row(row.as_ref());
                if let Some(row) = row
                    && let Some(adjustment) = rows.adjustment()
                {
                    let area = row.allocation();
                    adjustment.clamp_page(f64::from(area.y()), f64::from(area.y() + area.height()));
                }
            }
            glib::Propagation::Stop
        });
        let rows = list.clone();
        search.connect_activate(move |_| {
            if let Some(row) = rows.selected_row() {
                rows.emit_by_name::<()>("row-activated", &[&row]);
            }
        });

        content.show_all();
        pop.popup();
        search.grab_focus();
    }
}
