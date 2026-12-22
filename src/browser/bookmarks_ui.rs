// ============================================================================
// NORVA: Native Open-source Rust-based Virtual Access
// File: src/browser/bookmarks_ui.rs
// Description: Bookmarks bar with folders, the edit popover, import and export.
// ============================================================================

use std::collections::BTreeMap;
use std::rc::Rc;

use gtk::prelude::*;
use gtk::{gdk, glib};

use super::widgets::*;
use super::window::Window;
use crate::bookmarks_io;
use crate::db::BookmarkEntry;
use crate::util;

/// Bookmarks in this folder sit directly on the bar.
const ROOT: &str = "Bookmarks";
const MAX_IMPORT: u64 = 8 * 1024 * 1024;

fn shorten(text: &str, limit: usize) -> String {
    let text = text.trim();
    if text.chars().count() <= limit {
        text.to_string()
    } else {
        format!("{}…", text.chars().take(limit).collect::<String>().trim_end())
    }
}

impl Window {
    /// Click opens here; middle or Ctrl+click opens in a background tab.
    fn link_button(self: &Rc<Self>, button: &gtk::Button, url: &str, pop: Option<gtk::Popover>) {
        button.set_tooltip_text(Some(url));
        button.set_focus_on_click(false);
        let (weak, url) = (Rc::downgrade(self), url.to_string());
        button.connect_button_release_event(move |_, event| {
            if let Some(window) = weak.upgrade() {
                let control = event.state().contains(gdk::ModifierType::CONTROL_MASK);
                match event.button() {
                    1 if !control => window.navigate(&url),
                    1 | 2 => {
                        window.open_tab(&url, false);
                    }
                    _ => return glib::Propagation::Proceed,
                }
                if let Some(pop) = &pop {
                    pop.popdown();
                }
            }
            glib::Propagation::Proceed
        });
    }

    fn folder_button(self: &Rc<Self>, name: &str, entries: Vec<BookmarkEntry>) -> gtk::Button {
        let button = menu_row("folder", &shorten(name, 20), "");
        button.set_focus_on_click(false);
        let weak = Rc::downgrade(self);
        button.connect_clicked(move |button| {
            let Some(window) = weak.upgrade() else { return };
            let pop = popover(button);
            let rows = vbox(1);
            for entry in &entries {
                let title = if entry.title.is_empty() { &entry.url } else { &entry.title };
                let row = menu_row("", &shorten(title, 44), "");
                window.link_button(&row, &entry.url, Some(pop.clone()));
                rows.pack_start(&row, false, false, 0);
            }
            let scroll = gtk::ScrolledWindow::new(gtk::Adjustment::NONE, gtk::Adjustment::NONE);
            scroll.set_policy(gtk::PolicyType::Never, gtk::PolicyType::Automatic);
            scroll.set_propagate_natural_height(true);
            scroll.set_propagate_natural_width(true);
            scroll.set_max_content_height(420);
            scroll.add(&rows);
            pop.add(&scroll);
            scroll.show_all();
            pop.popup();
        });
        button
    }

    pub fn reload_bookmarks(self: &Rc<Self>) {
        for child in self.bookmarks_box.children() {
            self.bookmarks_box.remove(&child);
        }
        let mut folders: BTreeMap<String, Vec<BookmarkEntry>> = BTreeMap::new();
        let mut loose = Vec::new();
        for entry in self.app.db.bookmarks.get_all().unwrap_or_default() {
            if !util::is_web_url(&entry.url) {
                continue;
            }
            if entry.folder.is_empty() || entry.folder == ROOT {
                loose.push(entry);
            } else {
                folders.entry(entry.folder.clone()).or_default().push(entry);
            }
        }
        for (name, entries) in folders {
            self.bookmarks_box.pack_start(&self.folder_button(&name, entries), false, false, 0);
        }
        for entry in loose.into_iter().take(40) {
            let title = if entry.title.trim().is_empty() { &entry.url } else { &entry.title };
            let button = gtk::Button::with_label(&shorten(title, 24));
            self.link_button(&button, &entry.url, None);
            self.bookmarks_box.pack_start(&button, false, false, 0);
        }
        let shown = self.chrome_visible.get() && self.app.flag("bookmarks_bar", true);
        self.bookmarks_box.show_all();
        if let Some(scroll) = self.bookmarks_bar.children().first() {
            scroll.show_all();
        }
        self.bookmarks_bar.set_visible(shown);
    }

    fn bookmarks_changed(&self) {
        self.each_window(|w| {
            w.reload_bookmarks();
            w.refresh();
        });
    }

    /// Ctrl+D and the star: add the page, then offer to rename, file or remove it.
    pub(super) fn bookmark_current(self: &Rc<Self>) {
        let Some(tab) = self.active_tab() else { return };
        let url = tab.url();
        if !util::is_web_url(&url) {
            return;
        }
        let bookmarks = &self.app.db.bookmarks;
        let find = || bookmarks.get_all().unwrap_or_default().into_iter().find(|b| b.url == url);
        let added = find().is_none();
        if added {
            let _ = bookmarks.add_bookmark(&url, &tab.title(), "", ROOT);
            self.bookmarks_changed();
        }
        let Some(entry) = find() else { return };

        let pop = popover(&self.star);
        let rows = vbox(7);
        rows.set_size_request(290, -1);
        let heading = gtk::Label::new(Some(if added { "Bookmark added" } else { "Edit bookmark" }));
        class(&heading, "heading");
        heading.set_xalign(0.0);
        rows.pack_start(&heading, false, false, 2);
        let name = gtk::Entry::new();
        name.set_placeholder_text(Some("Name"));
        name.set_text(&entry.title);
        let folder = gtk::Entry::new();
        folder.set_placeholder_text(Some("Folder"));
        folder.set_text(&entry.folder);
        rows.pack_start(&name, false, false, 0);
        rows.pack_start(&folder, false, false, 0);
        let buttons = hbox(6);
        let remove = gtk::Button::with_label("Remove");
        let done = gtk::Button::with_label("Done");
        class(&done, "suggested");
        buttons.pack_start(&remove, false, false, 0);
        buttons.pack_end(&done, false, false, 0);
        rows.pack_start(&buttons, false, false, 0);
        pop.add(&rows);

        let (weak, pop_ref, address) = (Rc::downgrade(self), pop.clone(), url.clone());
        let (name_ref, folder_ref) = (name.clone(), folder.clone());
        let save = Rc::new(move || {
            pop_ref.popdown();
            if let Some(window) = weak.upgrade() {
                let title = name_ref.text();
                let folder = folder_ref.text();
                let folder = if folder.trim().is_empty() { ROOT } else { folder.trim() };
                let _ = window.app.db.bookmarks.add_bookmark(&address, title.trim(), "", folder);
                window.bookmarks_changed();
            }
        });
        let apply = save.clone();
        done.connect_clicked(move |_| apply());
        for entry in [&name, &folder] {
            let apply = save.clone();
            entry.connect_activate(move |_| apply());
        }
        let (weak, pop_ref) = (Rc::downgrade(self), pop.clone());
        remove.connect_clicked(move |_| {
            pop_ref.popdown();
            if let Some(window) = weak.upgrade() {
                let _ = window.app.db.bookmarks.delete_by_url(&url);
                window.bookmarks_changed();
            }
        });

        rows.show_all();
        pop.popup();
        name.grab_focus();
    }

    fn file_dialog(&self, title: &str, action: gtk::FileChooserAction, button: &str) -> gtk::FileChooserNative {
        let dialog =
            gtk::FileChooserNative::new(Some(title), Some(&self.win), action, Some(button), Some("_Cancel"));
        let filter = gtk::FileFilter::new();
        filter.set_name(Some("Bookmarks (HTML)"));
        filter.add_pattern("*.html");
        filter.add_pattern("*.htm");
        dialog.add_filter(filter);
        dialog
    }

    /// Reads the bookmarks file every major browser can export.
    pub(super) fn import_bookmarks(self: &Rc<Self>) {
        let dialog = self.file_dialog("Import bookmarks", gtk::FileChooserAction::Open, "_Import");
        if dialog.run() != gtk::ResponseType::Accept {
            return;
        }
        let Some(path) = dialog.filename() else { return };
        let small = std::fs::metadata(&path).is_ok_and(|m| m.len() <= MAX_IMPORT);
        let Some(html) = small.then(|| std::fs::read_to_string(&path).ok()).flatten() else {
            self.confirm("Nothing imported", "That file could not be read, or is larger than 8 MB.", "OK");
            return;
        };
        let bookmarks = &self.app.db.bookmarks;
        let mut added = 0;
        for item in bookmarks_io::parse(&html) {
            let folder = if item.folder.is_empty() { ROOT } else { &item.folder };
            if !bookmarks.is_bookmarked(&item.url).unwrap_or(true)
                && bookmarks.add_bookmark(&item.url, &item.title, "", folder).is_ok()
            {
                added += 1;
            }
        }
        self.bookmarks_changed();
        self.toast(&format!("Imported {added} bookmarks"));
    }

    pub(super) fn export_bookmarks(self: &Rc<Self>) {
        let dialog = self.file_dialog("Export bookmarks", gtk::FileChooserAction::Save, "_Export");
        dialog.set_do_overwrite_confirmation(true);
        dialog.set_current_name("norva-bookmarks.html");
        if dialog.run() != gtk::ResponseType::Accept {
            return;
        }
        let Some(path) = dialog.filename() else { return };
        let entries = self.app.db.bookmarks.get_all().unwrap_or_default();
        match std::fs::write(&path, bookmarks_io::export(&entries)) {
            Ok(()) => self.toast(&format!("Exported {} bookmarks", entries.len())),
            Err(err) => {
                self.confirm("Bookmarks were not exported", &err.to_string(), "OK");
            }
        }
    }
}
