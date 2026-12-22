// ============================================================================
// NORVA: Native Open-source Rust-based Virtual Access
// File: src/browser/window.rs
// Description: A browser window: tab strip or sidebar, toolbar, address bar,
//              find bar, commands and keyboard shortcuts.
// ============================================================================

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::{Duration, Instant};

use gtk::prelude::*;
use gtk::{gdk, gio, glib, pango};
use webkit2gtk::PrintOperationExt as _;
use webkit2gtk::*;

use super::app::{App, HOME};
use super::omnibox::{Choice, Suggestions};
use super::tab::Tab;
use super::widgets::*;
use super::{scripts, vault_ui};
use crate::util;

/// Everything reachable from a menu, the command palette or the keyboard.
#[derive(Clone, Copy)]
pub enum Cmd {
    NewTab,
    NewWindow,
    PrivateWindow,
    CloseTab,
    ReopenTab,
    DuplicateTab,
    NextTab,
    PrevTab,
    SelectTab(usize),
    MoveTab(i32),
    Back,
    Forward,
    Reload,
    HardReload,
    Home,
    FocusAddress,
    Find,
    FindNext,
    FindPrev,
    Bookmark,
    Page(&'static str),
    BookmarksBar,
    VerticalTabs,
    Switcher,
    ZoomIn,
    ZoomOut,
    ZoomReset,
    Fullscreen,
    Print,
    SavePage,
    Screenshot,
    CopyLink,
    ViewSource,
    DevTools,
    Reader,
    Mute,
    Passwords,
    FillPassword,
    ImportBookmarks,
    ExportBookmarks,
    ClearData,
    Quit,
}

const SIDEBAR_WIDTH: i32 = 224;

pub struct Window {
    pub app: Rc<App>,
    pub private: bool,
    pub win: gtk::Window,
    header: gtk::HeaderBar,
    title_area: gtk::Box,
    page_title: gtk::Label,
    sidebar: gtk::Box,
    strip: gtk::ScrolledWindow,
    pinned_box: gtk::Box,
    tabs_box: gtk::Box,
    new_tab: gtk::Button,
    stack: gtk::Stack,
    toolbar: gtk::Box,
    back: gtk::Button,
    forward: gtk::Button,
    reload: gtk::Button,
    home: gtk::Button,
    pub(super) omni: gtk::Box,
    pub(super) lock: gtk::Button,
    pub entry: gtk::Entry,
    zoom_chip: gtk::Button,
    key: gtk::Button,
    pub(super) star: gtk::Button,
    pub(super) shield: gtk::Button,
    shield_count: gtk::Label,
    pub(super) downloads: gtk::Button,
    pub(super) menu: gtk::Button,
    pub(super) bookmarks_bar: gtk::Box,
    pub(super) bookmarks_box: gtk::Box,
    find_bar: gtk::Revealer,
    find_entry: gtk::Entry,
    find_count: gtk::Label,
    status: gtk::Label,
    pub tabs: RefCell<Vec<Rc<Tab>>>,
    active: Cell<u64>,
    fullscreen: Cell<bool>,
    pub(super) chrome_visible: Cell<bool>,
    vertical: Cell<bool>,
    sizing: Cell<bool>,
    toast_serial: Cell<u32>,
    pub suggestions: Suggestions,
    pub(super) downloads_popover: RefCell<Option<gtk::Popover>>,
}

impl Window {
    pub fn new(app: &Rc<App>, private: bool) -> Rc<Self> {
        let win = gtk::Window::new(gtk::WindowType::Toplevel);
        win.set_title("NORVA");
        win.set_default_size(1280, 840);
        win.set_icon_name(Some("norva"));
        class(&win, "norva");
        if private {
            class(&win, "private");
        }

        // Title bar: tabs live where the title would be.
        let header = gtk::HeaderBar::new();
        header.set_show_close_button(false);
        header.set_has_subtitle(false);
        let title_area = hbox(2);
        title_area.set_hexpand(true);
        class(&title_area, "tabs");
        let pinned_box = hbox(2);
        let tabs_box = hbox(2);
        let strip = scroller(&tabs_box);
        let new_tab = icon_button("plus", "New tab (Ctrl+T)");
        class(&new_tab, "new-tab");
        let page_title = gtk::Label::new(None);
        class(&page_title, "page-title");
        page_title.set_ellipsize(pango::EllipsizeMode::End);
        page_title.set_no_show_all(true);
        title_area.pack_start(&pinned_box, false, false, 0);
        title_area.pack_start(&strip, false, true, 0);
        title_area.pack_start(&new_tab, false, false, 0);
        title_area.pack_start(&page_title, true, true, 0);

        let controls = hbox(2);
        class(&controls, "window-controls");
        let minimize = icon_button("minimize", "Minimize");
        let maximize = icon_button("maximize", "Maximize");
        let close = icon_button("close", "Close window");
        class(&close, "close");
        controls.pack_start(&minimize, false, false, 0);
        controls.pack_start(&maximize, false, false, 0);
        controls.pack_start(&close, false, false, 0);
        header.pack_end(&controls);
        if private {
            let badge = gtk::Label::new(Some("Private"));
            class(&badge, "badge");
            badge.set_valign(gtk::Align::Center);
            header.pack_end(&badge);
        }
        header.set_custom_title(Some(&title_area));
        win.set_titlebar(Some(&header));

        // Toolbar
        let toolbar = hbox(2);
        class(&toolbar, "toolbar");
        let sidebar_toggle = icon_button("panel", "Vertical tabs (Ctrl+Shift+E)");
        let back = icon_button("back", "Back (Alt+Left)");
        let forward = icon_button("forward", "Forward (Alt+Right)");
        let reload = icon_button("reload", "Reload (Ctrl+R)");
        let home = icon_button("search", "Start page (Alt+Home)");

        let omni = hbox(2);
        class(&omni, "omnibox");
        let lock = icon_button("search", "Site information");
        let entry = gtk::Entry::new();
        entry.set_placeholder_text(Some("Search or enter address"));
        entry.set_input_purpose(gtk::InputPurpose::Url);
        let zoom_chip = gtk::Button::with_label("100%");
        zoom_chip.set_tooltip_text(Some("Reset zoom (Ctrl+0)"));
        zoom_chip.set_no_show_all(true);
        zoom_chip.set_valign(gtk::Align::Center);
        let key = icon_button("key", "Fill saved password (Ctrl+Shift+L)");
        key.set_no_show_all(true);
        let star = icon_button("star", "Bookmark this page (Ctrl+D)");
        omni.pack_start(&lock, false, false, 0);
        omni.pack_start(&entry, true, true, 0);
        omni.pack_start(&zoom_chip, false, false, 0);
        omni.pack_start(&key, false, false, 0);
        omni.pack_start(&star, false, false, 0);

        let shield = gtk::Button::new();
        shield.set_tooltip_text(Some("Shields"));
        shield.set_focus_on_click(false);
        shield.set_valign(gtk::Align::Center);
        let shield_row = hbox(3);
        let shield_count = gtk::Label::new(None);
        class(&shield_count, "count");
        shield_row.pack_start(&crate::ui::icons::image("shield"), false, false, 0);
        shield_row.pack_start(&shield_count, false, false, 0);
        shield.add(&shield_row);
        let downloads = icon_button("download", "Downloads");
        downloads.set_no_show_all(true);
        let menu = icon_button("menu", "Menu");

        toolbar.pack_start(&sidebar_toggle, false, false, 0);
        toolbar.pack_start(&back, false, false, 0);
        toolbar.pack_start(&forward, false, false, 0);
        toolbar.pack_start(&reload, false, false, 0);
        toolbar.pack_start(&omni, true, true, 0);
        toolbar.pack_start(&shield, false, false, 0);
        toolbar.pack_start(&downloads, false, false, 0);
        toolbar.pack_start(&menu, false, false, 0);

        // Bookmarks bar
        let bookmarks_box = hbox(2);
        let bookmarks_bar = hbox(0);
        class(&bookmarks_bar, "bookmarks");
        bookmarks_bar.pack_start(&scroller(&bookmarks_box), true, true, 0);
        bookmarks_bar.set_no_show_all(true);

        // Find bar
        let find_row = hbox(4);
        class(&find_row, "find");
        let find_entry = gtk::Entry::new();
        find_entry.set_placeholder_text(Some("Find in page"));
        find_entry.set_width_chars(32);
        let find_count = gtk::Label::new(None);
        let find_prev = icon_button("up", "Previous (Shift+Enter)");
        let find_next = icon_button("down", "Next (Enter)");
        let find_close = icon_button("close", "Close (Esc)");
        find_row.pack_start(&find_entry, false, false, 0);
        find_row.pack_start(&find_prev, false, false, 0);
        find_row.pack_start(&find_next, false, false, 0);
        find_row.pack_start(&find_count, false, false, 8);
        find_row.pack_end(&find_close, false, false, 0);
        let find_bar = gtk::Revealer::new();
        find_bar.add(&find_row);

        // Page area with the link-target status bubble.
        let stack = gtk::Stack::new();
        let overlay = gtk::Overlay::new();
        overlay.add(&stack);
        let status = gtk::Label::new(None);
        class(&status, "status");
        status.set_halign(gtk::Align::Start);
        status.set_valign(gtk::Align::End);
        status.set_ellipsize(pango::EllipsizeMode::Middle);
        status.set_max_width_chars(80);
        status.set_no_show_all(true);
        overlay.add_overlay(&status);
        overlay.set_overlay_pass_through(&status, true);

        let sidebar = vbox(0);
        class(&sidebar, "sidebar");
        sidebar.set_size_request(SIDEBAR_WIDTH, -1);
        sidebar.set_no_show_all(true);

        let body = hbox(0);
        body.pack_start(&sidebar, false, false, 0);
        body.pack_start(&overlay, true, true, 0);

        let root = vbox(0);
        root.pack_start(&toolbar, false, false, 0);
        root.pack_start(&bookmarks_bar, false, false, 0);
        let line = separator();
        class(&line, "separator");
        root.pack_start(&line, false, false, 0);
        root.pack_start(&find_bar, false, false, 0);
        root.pack_start(&body, true, true, 0);
        win.add(&root);

        let suggestions = Suggestions::new(&omni);

        let window = Rc::new(Self {
            app: app.clone(),
            private,
            win,
            header,
            title_area,
            page_title,
            sidebar,
            strip,
            pinned_box,
            tabs_box,
            new_tab,
            stack,
            toolbar,
            back,
            forward,
            reload,
            home,
            omni,
            lock,
            entry,
            zoom_chip,
            key,
            star,
            shield,
            shield_count,
            downloads,
            menu,
            bookmarks_bar,
            bookmarks_box,
            find_bar,
            find_entry,
            find_count,
            status,
            tabs: RefCell::new(Vec::new()),
            active: Cell::new(0),
            fullscreen: Cell::new(false),
            chrome_visible: Cell::new(true),
            vertical: Cell::new(false),
            sizing: Cell::new(false),
            toast_serial: Cell::new(0),
            suggestions,
            downloads_popover: RefCell::new(None),
        });

        window.connect_buttons(&[
            (&sidebar_toggle, Cmd::VerticalTabs),
            (&find_prev, Cmd::FindPrev),
            (&find_next, Cmd::FindNext),
        ]);
        window.connect_controls(&minimize, &maximize, &close, &find_close);
        window.connect_entry();
        window.connect_window();
        window.set_vertical(app.flag("vertical_tabs", false));
        window.reload_bookmarks();
        window.downloads_changed(false);
        app.windows.borrow_mut().push(window.clone());
        window
    }

    pub fn present(&self) {
        self.win.show_all();
        self.win.present();
        self.refresh();
    }

    pub fn destroy(&self) {
        // SAFETY: the window has been removed from the app and is not used again.
        unsafe { self.win.destroy() };
    }

    // ---- wiring ------------------------------------------------------------

    fn connect_buttons(self: &Rc<Self>, extra: &[(&gtk::Button, Cmd)]) {
        let fixed = [
            (&self.new_tab, Cmd::NewTab),
            (&self.back, Cmd::Back),
            (&self.forward, Cmd::Forward),
            (&self.home, Cmd::Home),
            (&self.zoom_chip, Cmd::ZoomReset),
            (&self.key, Cmd::FillPassword),
            (&self.star, Cmd::Bookmark),
        ];
        for &(button, cmd) in fixed.iter().chain(extra) {
            let weak = Rc::downgrade(self);
            button.connect_clicked(move |_| {
                if let Some(window) = weak.upgrade() {
                    window.run(cmd);
                }
            });
        }

        let weak = Rc::downgrade(self);
        self.reload.connect_clicked(move |_| {
            if let Some(window) = weak.upgrade()
                && let Some(tab) = window.active_tab()
            {
                if tab.view.is_loading() {
                    tab.view.stop_loading();
                } else {
                    window.run(Cmd::Reload);
                }
            }
        });

        // Right-click on Back/Forward lists where they lead.
        for (button, backward) in [(&self.back, true), (&self.forward, false)] {
            let weak = Rc::downgrade(self);
            button.connect_button_press_event(move |button, event| {
                if event.button() == 3
                    && let Some(window) = weak.upgrade()
                {
                    window.history_menu(button, backward);
                    return glib::Propagation::Stop;
                }
                glib::Propagation::Proceed
            });
        }

        type Open = fn(&Rc<Window>);
        for (button, open) in [
            (&self.lock, Self::site_popover as Open),
            (&self.shield, Self::shield_popover as Open),
            (&self.downloads, Self::show_downloads as Open),
            (&self.menu, Self::main_menu as Open),
        ] {
            let weak = Rc::downgrade(self);
            button.connect_clicked(move |_| {
                if let Some(window) = weak.upgrade() {
                    open(&window);
                }
            });
        }
    }

    fn connect_controls(
        self: &Rc<Self>,
        minimize: &gtk::Button,
        maximize: &gtk::Button,
        close: &gtk::Button,
        find_close: &gtk::Button,
    ) {
        let win = self.win.clone();
        minimize.connect_clicked(move |_| win.iconify());
        let win = self.win.clone();
        maximize.connect_clicked(move |_| {
            if win.is_maximized() {
                win.unmaximize();
            } else {
                win.maximize();
            }
        });
        let weak = Rc::downgrade(self);
        close.connect_clicked(move |_| {
            if let Some(window) = weak.upgrade() {
                let app = window.app.clone();
                glib::idle_add_local_once(move || app.close_window(&window));
            }
        });

        let weak = Rc::downgrade(self);
        find_close.connect_clicked(move |_| {
            if let Some(window) = weak.upgrade() {
                window.close_find();
            }
        });
        let weak = Rc::downgrade(self);
        self.find_entry.connect_changed(move |_| {
            if let Some(window) = weak.upgrade() {
                window.search_page();
            }
        });

        let weak = Rc::downgrade(self);
        self.title_area.connect_size_allocate(move |_, _| {
            if let Some(window) = weak.upgrade() {
                window.schedule_tab_sizing();
            }
        });
    }

    fn connect_entry(self: &Rc<Self>) {
        let weak = Rc::downgrade(self);
        self.entry.connect_activate(move |entry| {
            let Some(window) = weak.upgrade() else { return };
            let chosen = window.suggestions.take_selection();
            window.suggestions.hide();
            match chosen {
                Some(choice) => window.choose(choice),
                None => window.go(&entry.text()),
            }
        });

        let weak = Rc::downgrade(self);
        self.entry.connect_changed(move |_| {
            if let Some(window) = weak.upgrade() {
                window.suggestions.update(&window);
            }
        });

        let weak = Rc::downgrade(self);
        self.entry.connect_focus_in_event(move |entry, _| {
            if let Some(window) = weak.upgrade() {
                class(&window.omni, "focused");
                entry.set_attributes(&pango::AttrList::new());
                // Select after the click that gave focus has been processed.
                let entry = entry.clone();
                glib::idle_add_local_once(move || entry.select_region(0, -1));
            }
            glib::Propagation::Proceed
        });
        let weak = Rc::downgrade(self);
        self.entry.connect_focus_out_event(move |entry, _| {
            if let Some(window) = weak.upgrade() {
                window.omni.style_context().remove_class("focused");
                window.suggestions.hide();
                entry.select_region(0, 0);
                highlight_host(entry);
            }
            glib::Propagation::Proceed
        });

        // "Paste and Go" in the address bar's context menu.
        let weak = Rc::downgrade(self);
        self.entry.connect_populate_popup(move |_, popup| {
            let Some(menu) = popup.downcast_ref::<gtk::Menu>() else { return };
            let Some(text) = gtk::Clipboard::get(&gdk::SELECTION_CLIPBOARD).wait_for_text() else { return };
            let item = gtk::MenuItem::with_label("Paste and Go");
            let weak = weak.clone();
            item.connect_activate(move |_| {
                if let Some(window) = weak.upgrade() {
                    window.go(text.trim());
                }
            });
            item.show();
            menu.prepend(&item);
        });

        let weak = Rc::downgrade(self);
        self.suggestions.on_chosen(move |choice| {
            if let Some(window) = weak.upgrade() {
                window.choose(choice);
            }
        });
    }

    fn connect_window(self: &Rc<Self>) {
        let weak = Rc::downgrade(self);
        self.win.connect_delete_event(move |_, _| {
            if let Some(window) = weak.upgrade() {
                window.app.close_window(&window);
            }
            glib::Propagation::Stop
        });
        let weak = Rc::downgrade(self);
        self.win.connect_key_press_event(move |_, event| match weak.upgrade() {
            Some(window) => window.key_press(event),
            None => glib::Propagation::Proceed,
        });
    }

    fn key_press(self: &Rc<Self>, event: &gdk::EventKey) -> glib::Propagation {
        use gdk::keys::constants as key;
        let state = event.state();
        let ctrl = state.contains(gdk::ModifierType::CONTROL_MASK);
        let alt = state.contains(gdk::ModifierType::MOD1_MASK);
        let shift = state.contains(gdk::ModifierType::SHIFT_MASK);
        let value = event.keyval();
        let letter = value.to_unicode().map(|c| c.to_ascii_lowercase());

        // Address bar and find bar keys.
        if self.entry.has_focus() {
            if value == key::Down || value == key::Up {
                self.suggestions.move_selection(if value == key::Down { 1 } else { -1 });
                return glib::Propagation::Stop;
            }
            if value == key::Escape {
                self.suggestions.hide();
                if let Some(tab) = self.active_tab() {
                    tab.view.grab_focus();
                }
                self.refresh();
                return glib::Propagation::Stop;
            }
        }
        if self.find_entry.has_focus() && (value == key::Return || value == key::KP_Enter) {
            self.run(if shift { Cmd::FindPrev } else { Cmd::FindNext });
            return glib::Propagation::Stop;
        }

        let cmd = if value == key::Escape {
            if self.find_bar.reveals_child() {
                self.close_find();
                return glib::Propagation::Stop;
            }
            if self.fullscreen.get() {
                Some(Cmd::Fullscreen)
            } else {
                if let Some(tab) = self.active_tab()
                    && tab.view.is_loading()
                {
                    tab.view.stop_loading();
                }
                None
            }
        } else if value == key::F5 {
            Some(if ctrl || shift { Cmd::HardReload } else { Cmd::Reload })
        } else if value == key::F6 {
            Some(Cmd::FocusAddress)
        } else if value == key::F11 {
            Some(Cmd::Fullscreen)
        } else if value == key::F12 {
            Some(Cmd::DevTools)
        } else if alt && !ctrl {
            match value {
                key::Left => Some(Cmd::Back),
                key::Right => Some(Cmd::Forward),
                key::Home => Some(Cmd::Home),
                _ if letter == Some('d') => Some(Cmd::FocusAddress),
                _ => None,
            }
        } else if ctrl && !alt {
            match value {
                key::Tab | key::ISO_Left_Tab => Some(if shift { Cmd::PrevTab } else { Cmd::NextTab }),
                key::Page_Down if shift => Some(Cmd::MoveTab(1)),
                key::Page_Up if shift => Some(Cmd::MoveTab(-1)),
                key::Page_Down => Some(Cmd::NextTab),
                key::Page_Up => Some(Cmd::PrevTab),
                key::plus | key::equal | key::KP_Add => Some(Cmd::ZoomIn),
                key::minus | key::KP_Subtract => Some(Cmd::ZoomOut),
                key::KP_0 => Some(Cmd::ZoomReset),
                key::Delete if shift => Some(Cmd::ClearData),
                _ => match (letter, shift) {
                    (Some('t'), false) => Some(Cmd::NewTab),
                    (Some('t'), true) => Some(Cmd::ReopenTab),
                    (Some('n'), false) => Some(Cmd::NewWindow),
                    (Some('n'), true) => Some(Cmd::PrivateWindow),
                    (Some('w'), _) => Some(Cmd::CloseTab),
                    (Some('q'), _) => Some(Cmd::Quit),
                    (Some('r'), false) => Some(Cmd::Reload),
                    (Some('r'), true) => Some(Cmd::HardReload),
                    (Some('l'), false) => Some(Cmd::FocusAddress),
                    (Some('l'), true) => Some(Cmd::FillPassword),
                    (Some('f'), _) => Some(Cmd::Find),
                    (Some('g'), false) => Some(Cmd::FindNext),
                    (Some('g'), true) => Some(Cmd::FindPrev),
                    (Some('d'), _) => Some(Cmd::Bookmark),
                    (Some('h'), _) => Some(Cmd::Page("norva://history")),
                    (Some('j'), _) => Some(Cmd::Page("norva://downloads")),
                    (Some('b'), false) => Some(Cmd::Page("norva://bookmarks")),
                    (Some('o'), true) => Some(Cmd::Page("norva://bookmarks")),
                    (Some('b'), true) => Some(Cmd::BookmarksBar),
                    (Some(','), _) => Some(Cmd::Page("norva://settings")),
                    (Some('p'), false) => Some(Cmd::Print),
                    (Some('s'), false) => Some(Cmd::SavePage),
                    (Some('s'), true) => Some(Cmd::Screenshot),
                    (Some('c'), true) => Some(Cmd::CopyLink),
                    (Some('a'), true) => Some(Cmd::Switcher),
                    (Some('e'), true) => Some(Cmd::VerticalTabs),
                    (Some('u'), false) => Some(Cmd::ViewSource),
                    (Some('i'), true) => Some(Cmd::DevTools),
                    (Some('m'), false) => Some(Cmd::Mute),
                    (Some('0'), _) => Some(Cmd::ZoomReset),
                    (Some(c @ '1'..='9'), _) => Some(Cmd::SelectTab(c as usize - '1' as usize)),
                    _ => None,
                },
            }
        } else {
            None
        };

        match cmd {
            Some(cmd) => {
                self.run(cmd);
                glib::Propagation::Stop
            }
            None => glib::Propagation::Proceed,
        }
    }

    pub fn run(self: &Rc<Self>, cmd: Cmd) {
        let tab = self.active_tab();
        match cmd {
            Cmd::NewTab => {
                self.open_tab(HOME, true);
                self.focus_address();
            }
            Cmd::NewWindow => self.open_window(false, HOME),
            Cmd::PrivateWindow => self.open_window(true, HOME),
            Cmd::CloseTab => {
                if let Some(tab) = tab {
                    self.close_tab(tab.id);
                }
            }
            Cmd::ReopenTab => {
                let url = self.app.closed.borrow_mut().pop();
                if let Some(url) = url {
                    self.open_tab(&url, true);
                }
            }
            Cmd::DuplicateTab => {
                if let Some(tab) = tab {
                    self.open_tab(&tab.url(), true);
                }
            }
            Cmd::NextTab | Cmd::PrevTab => {
                let ids: Vec<u64> = self.ordered_tabs().iter().map(|t| t.id).collect();
                if let Some(at) = ids.iter().position(|id| *id == self.active.get()) {
                    let step = if matches!(cmd, Cmd::NextTab) { 1 } else { ids.len() - 1 };
                    self.activate(ids[(at + step) % ids.len()]);
                }
            }
            Cmd::SelectTab(index) => {
                let tabs = self.ordered_tabs();
                // Ctrl+9 always means the last tab.
                let chosen = if index == 8 { tabs.last() } else { tabs.get(index) };
                if let Some(chosen) = chosen {
                    self.activate(chosen.id);
                }
            }
            Cmd::MoveTab(step) => self.move_tab(step),
            Cmd::Back => {
                if let Some(tab) = tab {
                    tab.view.go_back();
                }
            }
            Cmd::Forward => {
                if let Some(tab) = tab {
                    tab.view.go_forward();
                }
            }
            Cmd::Reload => {
                if let Some(tab) = tab {
                    tab.view.reload();
                }
            }
            Cmd::HardReload => {
                if let Some(tab) = tab {
                    tab.view.reload_bypass_cache();
                }
            }
            Cmd::Home => self.navigate(HOME),
            Cmd::FocusAddress => self.focus_address(),
            Cmd::Find => {
                self.find_bar.set_reveal_child(true);
                self.find_entry.grab_focus();
                self.find_entry.select_region(0, -1);
                self.search_page();
            }
            Cmd::FindNext | Cmd::FindPrev => {
                if let Some(find) = tab.and_then(|t| t.view.find_controller()) {
                    if matches!(cmd, Cmd::FindNext) {
                        find.search_next();
                    } else {
                        find.search_previous();
                    }
                }
            }
            Cmd::Bookmark => self.bookmark_current(),
            Cmd::Page(url) => {
                // Reuse an empty tab, otherwise open a new one.
                if tab.is_some_and(|t| t.url().starts_with("norva://")) {
                    self.navigate(url);
                } else {
                    self.open_tab(url, true);
                }
            }
            Cmd::BookmarksBar => {
                let shown = self.app.flag("bookmarks_bar", true);
                self.app.set_pref("bookmarks_bar", if shown { "false" } else { "true" });
                self.each_window(|w| w.reload_bookmarks());
            }
            Cmd::VerticalTabs => {
                let vertical = !self.app.flag("vertical_tabs", false);
                self.app.set_pref("vertical_tabs", if vertical { "true" } else { "false" });
                self.each_window(|w| w.set_vertical(vertical));
            }
            Cmd::Switcher => self.switcher(),
            Cmd::ZoomIn => self.zoom(Some(0.1)),
            Cmd::ZoomOut => self.zoom(Some(-0.1)),
            Cmd::ZoomReset => self.zoom(None),
            Cmd::Fullscreen => {
                let on = !self.fullscreen.get();
                self.fullscreen.set(on);
                if on {
                    self.win.fullscreen();
                } else {
                    self.win.unfullscreen();
                }
                self.set_chrome_visible(!on);
            }
            Cmd::Print => {
                if let Some(tab) = tab {
                    PrintOperation::new(&tab.view).run_dialog(Some(&self.win));
                }
            }
            Cmd::SavePage => self.save_page(),
            Cmd::Screenshot => self.screenshot(),
            Cmd::CopyLink => self.copy_link(),
            Cmd::ViewSource => self.view_source(),
            Cmd::DevTools => {
                if let Some(inspector) = tab.and_then(|t| t.view.inspector()) {
                    inspector.show();
                }
            }
            Cmd::Reader => {
                if let Some(tab) = tab.filter(|t| util::is_web_url(&t.url())) {
                    tab.view.evaluate_javascript(
                        scripts::READER,
                        Some(scripts::WORLD),
                        None,
                        gio::Cancellable::NONE,
                        |_| {},
                    );
                }
            }
            Cmd::Mute => {
                if let Some(tab) = tab {
                    self.toggle_mute(tab.id);
                }
            }
            Cmd::Passwords => vault_ui::manager(self),
            Cmd::FillPassword => vault_ui::fill(self),
            Cmd::ImportBookmarks => self.import_bookmarks(),
            Cmd::ExportBookmarks => self.export_bookmarks(),
            Cmd::ClearData => self.confirm_clear_data(),
            Cmd::Quit => {
                let app = self.app.clone();
                glib::idle_add_local_once(move || app.quit());
            }
        }
    }

    // ---- tabs ----------------------------------------------------------------

    pub fn tab(&self, id: u64) -> Option<Rc<Tab>> {
        self.tabs.borrow().iter().find(|t| t.id == id).cloned()
    }

    pub fn active_tab(&self) -> Option<Rc<Tab>> {
        self.tab(self.active.get())
    }

    pub fn active_id(&self) -> u64 {
        self.active.get()
    }

    /// Tabs in on-screen order: pinned first.
    pub fn ordered_tabs(&self) -> Vec<Rc<Tab>> {
        let tabs = self.tabs.borrow().clone();
        let (mut pinned, rest): (Vec<_>, Vec<_>) = tabs.into_iter().partition(|t| t.pinned.get());
        pinned.extend(rest);
        pinned
    }

    /// Puts a chip into the box it belongs to, packed for the orientation.
    fn place_chip(&self, tab: &Tab) {
        if let Some(parent) = tab.chip.parent().and_then(|p| p.downcast::<gtk::Container>().ok()) {
            parent.remove(&tab.chip);
        }
        let pinned = tab.pinned.get();
        let into = if pinned { &self.pinned_box } else { &self.tabs_box };
        let grow = !pinned && !self.vertical.get();
        into.pack_start(&tab.chip, grow, true, 0);
    }

    fn adopt(&self, tab: &Rc<Tab>) {
        self.stack.add(&tab.page);
        self.tabs.borrow_mut().push(tab.clone());
        self.place_chip(tab);
        tab.refresh_chip();
        self.schedule_tab_sizing();
    }

    fn insert_tab(self: &Rc<Self>, tab: Rc<Tab>, activate: bool) -> Rc<Tab> {
        self.adopt(&tab);
        if activate || self.tabs.borrow().len() == 1 {
            self.activate(tab.id);
        }
        tab
    }

    pub fn open_tab(self: &Rc<Self>, url: &str, activate: bool) -> Rc<Tab> {
        let tab = Tab::new(self, None);
        tab.view.load_uri(url);
        self.insert_tab(tab, activate)
    }

    /// A tab for `window.open` or `target=_blank`; WebKit loads it.
    pub fn open_related_tab(self: &Rc<Self>, opener: &WebView) -> Rc<Tab> {
        let tab = Tab::new(self, Some(opener));
        // Opener and child share a web process, so neither may be put to sleep.
        tab.related.set(true);
        if let Some(parent) = self.tabs.borrow().iter().find(|t| &t.view == opener) {
            parent.related.set(true);
        }
        self.insert_tab(tab, true)
    }

    /// A restored tab that costs no web process until it is selected.
    pub fn open_lazy_tab(self: &Rc<Self>, url: &str, title: &str, pinned: bool) {
        let tab = Tab::new(self, None);
        *tab.lazy.borrow_mut() = Some((url.to_string(), title.to_string()));
        self.adopt(&tab);
        if pinned {
            self.set_pinned(tab.id, true);
        }
    }

    pub fn activate_last(&self) {
        let last = self.ordered_tabs().last().map(|t| t.id);
        if let Some(id) = last {
            self.activate(id);
        }
    }

    pub fn activate(&self, id: u64) {
        let Some(tab) = self.tab(id) else { return };
        let previous = self.active_tab();
        if previous.as_ref().is_none_or(|p| p.id != id) {
            self.close_find();
            if let Some(previous) = previous {
                previous.chip_box.style_context().remove_class("active");
                previous.last_used.set(Instant::now());
            }
        }
        self.active.set(id);
        class(&tab.chip_box, "active");
        self.stack.set_visible_child(&tab.page);
        tab.wake();
        self.status.hide();
        self.suggestions.hide();
        if !self.entry.has_focus() || tab.url() != HOME {
            tab.view.grab_focus();
        }
        self.refresh();

        // Keep the chip visible once it has a size.
        let (strip, chip, vertical) = (self.strip.clone(), tab.chip.clone(), self.vertical.get());
        glib::idle_add_local_once(move || {
            let area = chip.allocation();
            if !chip.is_visible() || area.width() <= 1 {
                return;
            }
            if let Some(parent) = chip.parent()
                && let Some((x, y)) = chip.translate_coordinates(&parent, 0, 0)
            {
                let (adjustment, start, size) = if vertical {
                    (strip.vadjustment(), y, area.height())
                } else {
                    (strip.hadjustment(), x, area.width())
                };
                adjustment.clamp_page(f64::from(start), f64::from(start + size));
            }
        });
    }

    pub fn close_tab(self: &Rc<Self>, id: u64) {
        let order: Vec<u64> = self.ordered_tabs().iter().map(|t| t.id).collect();
        let Some(tab) = self.tab(id) else { return };
        if order.len() == 1 {
            // Closing the last tab closes the window.
            let (app, window) = (self.app.clone(), self.clone());
            self.remember_closed(&tab);
            glib::idle_add_local_once(move || app.close_window(&window));
            return;
        }
        self.remember_closed(&tab);
        if self.active.get() == id
            && let Some(at) = order.iter().position(|other| *other == id)
        {
            self.activate(*order.get(at + 1).unwrap_or(&order[at.saturating_sub(1)]));
        }
        self.tabs.borrow_mut().retain(|t| t.id != id);
        if let Some(parent) = tab.chip.parent().and_then(|p| p.downcast::<gtk::Container>().ok()) {
            parent.remove(&tab.chip);
        }
        self.stack.remove(&tab.page);
        self.schedule_tab_sizing();
        // Let any signal handler that is still on the stack finish first.
        glib::idle_add_local_once(move || {
            // SAFETY: the tab has been removed from every container and list.
            unsafe {
                tab.view.destroy();
                tab.page.destroy();
            }
        });
        self.app.save_session();
    }

    fn remember_closed(&self, tab: &Tab) {
        let url = tab.url();
        if !self.private && util::is_web_url(&url) {
            let mut closed = self.app.closed.borrow_mut();
            closed.push(url);
            if closed.len() > 25 {
                closed.remove(0);
            }
        }
    }

    pub fn toggle_mute(&self, id: u64) {
        if let Some(tab) = self.tab(id) {
            tab.view.set_is_muted(!tab.view.is_muted());
        }
    }

    pub fn set_pinned(&self, id: u64, pinned: bool) {
        let Some(tab) = self.tab(id) else { return };
        if tab.pinned.replace(pinned) == pinned {
            return;
        }
        self.place_chip(&tab);
        tab.chip.set_size_request(-1, -1);
        tab.refresh_chip();
        // Keep list order equal to screen order.
        let ordered = self.ordered_tabs();
        *self.tabs.borrow_mut() = ordered;
        self.schedule_tab_sizing();
        self.app.save_session();
    }

    /// Moves the active tab one place within its group.
    fn move_tab(&self, step: i32) {
        let Some(tab) = self.active_tab() else { return };
        let Some(row) = tab.chip.parent().and_then(|p| p.downcast::<gtk::Box>().ok()) else { return };
        let chips = row.children();
        let Some(at) = chips.iter().position(|c| c == tab.chip.upcast_ref::<gtk::Widget>()) else { return };
        let target = (at as i32 + step).clamp(0, chips.len() as i32 - 1);
        row.reorder_child(&tab.chip, target);
        self.sync_order(&row);
        self.app.save_session();
    }

    /// Makes the tab list follow the chips of `row`.
    fn sync_order(&self, row: &gtk::Box) {
        let order = row.children();
        let mut tabs = self.tabs.borrow_mut();
        tabs.sort_by_key(|t| {
            (!t.pinned.get(), order.iter().position(|c| c == t.chip.upcast_ref::<gtk::Widget>()))
        });
    }

    /// Reorders a tab while it is dragged; `x`/`y` are screen coordinates.
    pub fn drag_tab(&self, id: u64, x: f64, y: f64) {
        let Some(tab) = self.tab(id) else { return };
        let Some(row) = tab.chip.parent().and_then(|p| p.downcast::<gtk::Box>().ok()) else { return };
        let Some(window) = row.window() else { return };
        let origin = window.origin();
        let vertical = self.vertical.get();
        let pointer = if vertical { y as i32 - origin.2 } else { x as i32 - origin.1 };
        let Some(top) = row.toplevel() else { return };
        for (index, sibling) in row.children().iter().enumerate() {
            let Some((sx, sy)) = sibling.translate_coordinates(&top, 0, 0) else { continue };
            let (start, size) =
                if vertical { (sy, sibling.allocated_height()) } else { (sx, sibling.allocated_width()) };
            if sibling != tab.chip.upcast_ref::<gtk::Widget>() && (start..start + size).contains(&pointer) {
                row.reorder_child(&tab.chip, index as i32);
                self.sync_order(&row);
                break;
            }
        }
    }

    /// Moves the tab strip between the title bar and a sidebar.
    pub fn set_vertical(&self, vertical: bool) {
        let changed = self.vertical.replace(vertical) != vertical;
        if changed {
            let (from, to) = if vertical {
                (&self.title_area, &self.sidebar)
            } else {
                (&self.sidebar, &self.title_area)
            };
            from.remove(&self.pinned_box);
            from.remove(&self.strip);
            from.remove(&self.new_tab);
            to.pack_start(&self.pinned_box, false, false, 0);
            to.pack_start(&self.strip, false, true, 0);
            to.pack_start(&self.new_tab, false, false, 0);
            if !vertical {
                // The page title stays after the strip.
                self.title_area.reorder_child(&self.page_title, -1);
            }
        }
        let orientation = if vertical { gtk::Orientation::Vertical } else { gtk::Orientation::Horizontal };
        self.pinned_box.set_orientation(orientation);
        self.tabs_box.set_orientation(orientation);
        let (h, v) = if vertical {
            (gtk::PolicyType::Never, gtk::PolicyType::External)
        } else {
            (gtk::PolicyType::External, gtk::PolicyType::Never)
        };
        self.strip.set_policy(h, v);
        for tab in self.tabs.borrow().iter() {
            tab.chip.set_size_request(-1, -1);
            self.place_chip(tab);
        }
        let ordered = self.ordered_tabs();
        for tab in &ordered {
            self.place_chip(tab);
        }
        self.page_title.set_visible(vertical);
        let shown = vertical && self.chrome_visible.get();
        self.sidebar.set_visible(shown);
        self.pinned_box.show();
        self.strip.show_all();
        self.new_tab.show();
        self.schedule_tab_sizing();
    }

    fn schedule_tab_sizing(&self) {
        if self.sizing.replace(true) {
            return;
        }
        let (app, win) = (Rc::downgrade(&self.app), self.win.clone());
        glib::idle_add_local_once(move || {
            let Some(app) = app.upgrade() else { return };
            let window = app.windows.borrow().iter().find(|w| w.win == win).cloned();
            if let Some(window) = window {
                window.sizing.set(false);
                window.size_tabs();
            }
        });
    }

    /// Gives unpinned tabs an equal share of the title bar, within limits.
    fn size_tabs(&self) {
        let tabs = self.tabs.borrow();
        let count = tabs.iter().filter(|t| !t.pinned.get()).count() as i32;
        if self.vertical.get() || count == 0 {
            return;
        }
        let used = self.pinned_box.allocated_width() + self.new_tab.allocated_width() + 16;
        let width = ((self.title_area.allocated_width() - used) / count - 2).clamp(76, 232);
        for tab in tabs.iter().filter(|t| !t.pinned.get()) {
            if tab.chip.size_request().0 != width {
                tab.chip.set_size_request(width, -1);
            }
        }
    }

    pub fn tab_menu(self: &Rc<Self>, id: u64, event: &gdk::EventButton) {
        let Some(tab) = self.tab(id) else { return };
        let menu = gtk::Menu::new();
        class(&menu, "norva-menu");
        let pinned = tab.pinned.get();
        let muted = tab.view.is_muted();
        let items: [(&str, fn(&Rc<Window>, u64)); 9] = [
            ("New Tab", |w, _| w.run(Cmd::NewTab)),
            ("Reload", |w, id| {
                if let Some(t) = w.tab(id) {
                    t.reload();
                }
            }),
            ("Duplicate", |w, id| {
                if let Some(t) = w.tab(id) {
                    w.open_tab(&t.url(), true);
                }
            }),
            (if pinned { "Unpin" } else { "Pin" }, |w, id| {
                if let Some(t) = w.tab(id) {
                    w.set_pinned(id, !t.pinned.get());
                }
            }),
            (if muted { "Unmute" } else { "Mute" }, |w, id| w.toggle_mute(id)),
            ("Close", |w, id| w.close_tab(id)),
            ("Close Other Tabs", |w, id| {
                let others: Vec<u64> =
                    w.ordered_tabs().iter().filter(|t| t.id != id && !t.pinned.get()).map(|t| t.id).collect();
                w.activate(id);
                others.into_iter().for_each(|other| w.close_tab(other));
            }),
            ("Close Tabs After This", |w, id| {
                let after: Vec<u64> = w
                    .ordered_tabs()
                    .iter()
                    .skip_while(|t| t.id != id)
                    .skip(1)
                    .filter(|t| !t.pinned.get())
                    .map(|t| t.id)
                    .collect();
                if after.contains(&w.active_id()) {
                    w.activate(id);
                }
                after.into_iter().for_each(|other| w.close_tab(other));
            }),
            ("Reopen Closed Tab", |w, _| w.run(Cmd::ReopenTab)),
        ];
        for (label, action) in items {
            let item = gtk::MenuItem::with_label(label);
            let weak = Rc::downgrade(self);
            item.connect_activate(move |_| {
                if let Some(window) = weak.upgrade() {
                    action(&window, id);
                }
            });
            menu.append(&item);
        }
        menu.set_attach_widget(Some(&tab.chip));
        menu.show_all();
        menu.popup_at_pointer(Some(event));
    }

    pub fn open_window(&self, private: bool, url: &str) {
        let window = Window::new(&self.app, private || self.app.config.secure_mode);
        window.open_tab(url, true);
        window.present();
        window.focus_address();
    }

    pub(super) fn each_window(&self, body: impl Fn(&Rc<Window>)) {
        let windows = self.app.windows.borrow().clone();
        windows.iter().for_each(body);
    }

    // ---- navigation and toolbar ----------------------------------------------

    /// Acts on an address bar suggestion.
    fn choose(self: &Rc<Self>, choice: Choice) {
        match choice {
            Choice::Url(url) => self.navigate(&url),
            Choice::Tab(id) => {
                // The blank tab the user typed in has served its purpose.
                let blank = self.active_tab().filter(|t| t.id != id && t.url() == HOME);
                self.activate(id);
                if let Some(blank) = blank {
                    self.close_tab(blank.id);
                }
            }
        }
    }

    /// Loads a resolved URL in the current tab.
    pub fn navigate(&self, url: &str) {
        let Some(tab) = self.active_tab() else { return };
        let clean = crate::privacy::adblocker::strip_tracking(url);
        if clean.is_some() && !self.private {
            let _ = self.app.adblock.evaluate_url(url);
        }
        tab.lazy.borrow_mut().take();
        tab.view.load_uri(clean.as_deref().unwrap_or(url));
        tab.view.grab_focus();
    }

    /// Resolves what the user typed, then navigates.
    pub fn go(&self, input: &str) {
        let input = input.trim();
        if input.is_empty() {
            return;
        }
        // The address bar never runs script or inline documents.
        let lowered = input.to_ascii_lowercase();
        let url = if lowered.starts_with("javascript:") || lowered.starts_with("data:") {
            let engine = self.app.db.settings.get_default_engine();
            crate::search::engine::expand_search_template(&engine.query_template, input)
        } else if lowered.starts_with("about:") || lowered.starts_with("file://") {
            input.to_string()
        } else {
            self.app.router.resolve(input).into_url()
        };
        self.navigate(&url);
    }

    pub fn focus_address(&self) {
        self.entry.grab_focus();
        self.entry.select_region(0, -1);
    }

    /// Called whenever something about `tab` changes.
    pub fn tab_changed(&self, tab: &Tab) {
        tab.refresh_chip();
        if tab.id == self.active.get() {
            self.refresh();
        }
    }

    /// Brings the toolbar in line with the active tab.
    pub fn refresh(&self) {
        let Some(tab) = self.active_tab() else { return };
        let url = tab.url();
        let view = &tab.view;

        self.back.set_sensitive(view.can_go_back());
        self.forward.set_sensitive(view.can_go_forward());
        let loading = view.is_loading();
        set_icon(&self.reload, if loading { "close" } else { "reload" });
        self.reload.set_tooltip_text(Some(if loading { "Stop (Esc)" } else { "Reload (Ctrl+R)" }));
        self.entry.set_progress_fraction(if loading { view.estimated_load_progress().max(0.08) } else { 0.0 });

        // Never leave a stale address showing once a page has committed.
        let shown = if url == HOME { String::new() } else { url.clone() };
        let editing = self.entry.has_focus() && self.suggestions.is_visible();
        if !editing && self.entry.text() != shown {
            self.suggestions.quietly(|| self.entry.set_text(&shown));
            if !self.entry.has_focus() {
                highlight_host(&self.entry);
            }
        }

        let failed = tab.failed.get();
        let insecure_tls = failed || view.tls_info().is_some_and(|(_, errors)| !errors.is_empty());
        let blank = url.is_empty() || url == "about:blank";
        let (name, tip, warn) = if blank || url.starts_with("norva://") {
            ("search", "NORVA page", false)
        } else if url.starts_with("https://") && !insecure_tls {
            ("lock", "Connection is secure", false)
        } else if url.starts_with("file://") {
            ("file", "Local file", false)
        } else {
            ("warning@warn", "Not secure", true)
        };
        set_icon(&self.lock, name);
        self.lock.set_tooltip_text(Some(tip));
        self.lock.set_label(if warn && util::is_web_url(&url) { "Not secure" } else { "" });
        set_class(&self.lock, "warn", warn);

        let bookmarked = self.app.db.bookmarks.is_bookmarked(&url).unwrap_or(false);
        set_icon(&self.star, if bookmarked { "star-filled@accent" } else { "star" });
        self.star.set_sensitive(util::is_web_url(&url));

        let zoom = view.zoom_level();
        self.zoom_chip.set_label(&format!("{:.0}%", zoom * 100.0));
        self.zoom_chip.set_visible((zoom - 1.0).abs() > 0.01);
        self.key.set_visible(!failed && vault_ui::has_login(&self.app, &url));
        self.set_blocked_count(tab.blocked.borrow().len());

        let title = tab.title();
        let suffix = if self.private { "NORVA (Private)" } else { "NORVA" };
        self.win.set_title(&format!("{title} — {suffix}"));
        self.page_title.set_text(&title);
    }

    pub fn set_blocked_count(&self, count: usize) {
        self.shield_count.set_text(&if count == 0 { String::new() } else { count.to_string() });
        self.shield_count.set_visible(count > 0);
    }

    pub fn set_status(&self, text: Option<&str>) {
        match text {
            Some(text) => {
                self.status.set_text(text);
                self.status.show();
            }
            None => self.status.hide(),
        }
    }

    /// A short confirmation in the corner of the page.
    pub fn toast(self: &Rc<Self>, text: &str) {
        self.set_status(Some(text));
        let serial = self.toast_serial.get().wrapping_add(1);
        self.toast_serial.set(serial);
        let weak = Rc::downgrade(self);
        glib::timeout_add_local_once(Duration::from_millis(2500), move || {
            if let Some(window) = weak.upgrade()
                && window.toast_serial.get() == serial
            {
                window.status.hide();
            }
        });
    }

    pub fn set_chrome_visible(&self, visible: bool) {
        // Page-initiated fullscreen must not undo the user's F11.
        let visible = visible && !self.fullscreen.get();
        self.chrome_visible.set(visible);
        self.header.set_visible(visible);
        self.toolbar.set_visible(visible);
        self.sidebar.set_visible(visible && self.vertical.get());
        self.bookmarks_bar.set_visible(visible && self.app.flag("bookmarks_bar", true));
    }

    fn zoom(&self, step: Option<f64>) {
        let Some(tab) = self.active_tab() else { return };
        let level = match step {
            Some(step) => ((tab.view.zoom_level() + step) * 10.0).round() / 10.0,
            None => self.app.default_zoom(),
        }
        .clamp(0.3, 4.0);
        tab.view.set_zoom_level(level);
        if !self.private
            && let Some(host) = util::host_of(&tab.url())
        {
            self.app.set_pref(&format!("zoom:{host}"), &level.to_string());
        }
        self.refresh();
    }

    /// Ctrl+scroll zooming.
    pub fn zoom_step(&self, inwards: bool) {
        self.zoom(Some(if inwards { 0.1 } else { -0.1 }));
    }

    // ---- find ------------------------------------------------------------------

    fn search_page(&self) {
        let Some(find) = self.active_tab().and_then(|t| t.view.find_controller()) else { return };
        let text = self.find_entry.text();
        if text.is_empty() {
            find.search_finish();
            self.find_count.set_text("");
            return;
        }
        let options = (FindOptions::CASE_INSENSITIVE | FindOptions::WRAP_AROUND).bits();
        find.count_matches(&text, options, 1000);
        find.search(&text, options, 1000);
    }

    pub fn set_match_count(&self, count: u32) {
        let text = match count {
            0 => "No matches".to_string(),
            1 => "1 match".to_string(),
            n => format!("{n} matches"),
        };
        self.find_count.set_text(&text);
    }

    fn close_find(&self) {
        if !self.find_bar.reveals_child() {
            return;
        }
        self.find_bar.set_reveal_child(false);
        if let Some(tab) = self.active_tab() {
            if let Some(find) = tab.view.find_controller() {
                find.search_finish();
            }
            tab.view.grab_focus();
        }
    }

    // ---- dialogs -------------------------------------------------------------

    pub fn confirm(&self, question: &str, detail: &str, action: &str) -> bool {
        let dialog = gtk::MessageDialog::new(
            Some(&self.win),
            gtk::DialogFlags::MODAL,
            gtk::MessageType::Question,
            gtk::ButtonsType::None,
            question,
        );
        class(&dialog, "norva");
        dialog.set_secondary_text(Some(detail));
        dialog.add_button("Cancel", gtk::ResponseType::Cancel);
        dialog.add_button(action, gtk::ResponseType::Accept);
        let answer = dialog.run() == gtk::ResponseType::Accept;
        // SAFETY: a dialog we own and no longer use.
        unsafe { dialog.destroy() };
        answer
    }

    pub fn confirm_clear_data(&self) {
        if self.confirm(
            "Clear browsing data?",
            "History, cookies, cache, site storage, the download list and privacy logs will be deleted. \
             You will be signed out of websites. Bookmarks, passwords and settings are kept.",
            "Clear",
        ) {
            self.app.clear_data(|| {});
        }
    }
}

/// Dims everything around the host name, so look-alike addresses stand out.
fn highlight_host(entry: &gtk::Entry) {
    let text = entry.text();
    let attributes = pango::AttrList::new();
    if let Some(scheme) = text.find("://").filter(|_| util::is_web_url(&text)) {
        let start = scheme + 3;
        let end = text[start..].find(['/', '?', '#']).map_or(text.len(), |i| start + i);
        for (from, to) in [(0, start), (end, text.len())] {
            let mut dim = pango::AttrInt::new_foreground_alpha(32_000);
            dim.set_start_index(from as u32);
            dim.set_end_index(to as u32);
            attributes.insert(dim);
        }
    }
    entry.set_attributes(&attributes);
}
