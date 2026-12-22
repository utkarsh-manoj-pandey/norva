// ============================================================================
// NORVA: Native Open-source Rust-based Virtual Access
// File: src/browser/omnibox.rs
// Description: Address bar suggestions, from open tabs, local history and
//              bookmarks only. Keystrokes never leave the machine.
// ============================================================================

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use gtk::prelude::*;

use super::widgets::popover;
use super::window::Window;
use crate::ui::icons;
use crate::util;

/// What picking a row does.
#[derive(Clone)]
pub enum Choice {
    Url(String),
    Tab(u64),
}

pub struct Suggestions {
    pop: gtk::Popover,
    list: gtk::ListBox,
    anchor: gtk::Box,
    choices: Rc<RefCell<Vec<Choice>>>,
    muted: Cell<bool>,
}

impl Suggestions {
    pub fn new(anchor: &gtk::Box) -> Self {
        let pop = popover(anchor);
        pop.set_modal(false);
        pop.set_position(gtk::PositionType::Bottom);
        pop.set_can_focus(false);
        let list = gtk::ListBox::new();
        list.set_can_focus(false);
        pop.add(&list);
        list.show();
        Self { pop, list, anchor: anchor.clone(), choices: Rc::default(), muted: Cell::new(false) }
    }

    /// Changes the entry text without opening suggestions.
    pub fn quietly(&self, body: impl FnOnce()) {
        self.muted.set(true);
        body();
        self.muted.set(false);
        self.hide();
    }

    pub fn on_chosen(&self, chosen: impl Fn(Choice) + 'static) {
        let (choices, pop) = (self.choices.clone(), self.pop.clone());
        self.list.connect_row_activated(move |_, row| {
            let choice = choices.borrow().get(row.index() as usize).cloned();
            pop.popdown();
            if let Some(choice) = choice {
                chosen(choice);
            }
        });
    }

    pub fn is_visible(&self) -> bool {
        self.pop.is_visible()
    }

    pub fn hide(&self) {
        self.list.unselect_all();
        self.pop.hide();
    }

    pub fn update(&self, window: &Window) {
        if self.muted.get() || !window.entry.has_focus() {
            return;
        }
        let text = window.entry.text();
        let query = text.trim();
        if query.is_empty() || query.starts_with("norva://") {
            return self.hide();
        }

        for row in self.list.children() {
            self.list.remove(&row);
        }
        let mut choices = Vec::new();

        // The first row is always what Enter would do.
        let db = &window.app.db;
        let target = window.app.router.resolve(query).into_url();
        let is_search = crate::search::SearchEngine::detect_search(&target).is_some();
        let first = if is_search {
            format!("Search with {}", db.settings.get_default_engine().name)
        } else {
            "Go to address".to_string()
        };
        self.add_row(if is_search { "search" } else { "globe" }, query, &first);
        choices.push(Choice::Url(target));

        // Already open somewhere in this window.
        let needle = query.to_lowercase();
        let active = window.active_id();
        for tab in window
            .ordered_tabs()
            .into_iter()
            .filter(|t| t.id != active && util::is_web_url(&t.url()))
            .filter(|t| t.url().to_lowercase().contains(&needle) || t.title().to_lowercase().contains(&needle))
            .take(2)
        {
            self.add_row("window", &tab.title(), "Switch to tab");
            choices.push(Choice::Tab(tab.id));
        }

        let mut found: Vec<(&str, String, String)> = db
            .bookmarks
            .search(query)
            .unwrap_or_default()
            .into_iter()
            .map(|b| ("star", b.url, b.title))
            .take(3)
            .collect();
        if !window.private {
            for entry in db.history.search(query, 20).unwrap_or_default() {
                if found.len() >= 7 {
                    break;
                }
                if !found.iter().any(|(_, url, _)| *url == entry.url) {
                    found.push(("history", entry.url, entry.title));
                }
            }
        }
        for (icon, url, title) in found.into_iter().filter(|(_, url, _)| util::is_web_url(url)) {
            let shown = url.trim_start_matches("https://").trim_start_matches("www.");
            self.add_row(icon, if title.is_empty() { shown } else { &title }, shown);
            choices.push(Choice::Url(url));
        }

        *self.choices.borrow_mut() = choices;
        self.list.show_all();
        self.pop.set_size_request(self.anchor.allocated_width(), -1);
        self.pop.show();
    }

    fn add_row(&self, icon: &str, title: &str, detail: &str) {
        let row = gtk::ListBoxRow::new();
        row.set_can_focus(false);
        let line = gtk::Box::new(gtk::Orientation::Horizontal, 11);
        line.pack_start(&icons::image(icon), false, false, 0);
        for (text, dim) in [(title, false), (detail, true)] {
            let label = gtk::Label::new(Some(text));
            label.set_ellipsize(gtk::pango::EllipsizeMode::End);
            label.set_max_width_chars(if dim { 60 } else { 46 });
            label.set_xalign(0.0);
            if dim {
                label.style_context().add_class("dim");
            }
            line.pack_start(&label, false, false, 0);
        }
        row.add(&line);
        self.list.add(&row);
    }

    pub fn move_selection(&self, step: i32) {
        if !self.pop.is_visible() {
            return;
        }
        let count = self.choices.borrow().len() as i32;
        if count == 0 {
            return;
        }
        let next = match self.list.selected_row() {
            Some(row) => (row.index() + step).rem_euclid(count),
            None if step > 0 => 0,
            None => count - 1,
        };
        self.list.select_row(self.list.row_at_index(next).as_ref());
    }

    /// The highlighted suggestion, if the user picked one with the arrows.
    pub fn take_selection(&self) -> Option<Choice> {
        if !self.pop.is_visible() {
            return None;
        }
        let row = self.list.selected_row()?;
        self.choices.borrow().get(row.index() as usize).cloned()
    }
}
