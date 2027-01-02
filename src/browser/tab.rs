// ============================================================================
// NORVA: Native Open-source Rust-based Virtual Access
// File: src/browser/tab.rs
// Description: One tab: its sandboxed web view, chip, prompts and policies.
// ============================================================================

use std::cell::{Cell, RefCell};
use std::collections::HashSet;
use std::rc::{Rc, Weak};
use std::time::Instant;

use gtk::prelude::*;
use gtk::{gdk, gio, glib};
use webkit2gtk::*;

use super::widgets::{class, icon_button, set_class, set_icon};
use super::window::Window;
use crate::db::permissions_db::PermissionPolicy;
use crate::privacy::{Sensor, adblocker};
use crate::search::SearchEngine;
use crate::ui::{icons, pages};
use crate::util;

const PERSIST: &str = "persist";

pub struct Tab {
    pub id: u64,
    pub view: WebView,
    /// Prompt bars stacked above the view.
    bars: gtk::Box,
    pub page: gtk::Box,
    pub chip: gtk::EventBox,
    pub chip_box: gtk::Box,
    icon: gtk::Image,
    spinner: gtk::Spinner,
    label: gtk::Label,
    audio: gtk::Button,
    close: gtk::Button,
    pub pinned: Cell<bool>,
    /// A restored page that has not been loaded yet: `(url, title)`.
    pub lazy: RefCell<Option<(String, String)>>,
    /// The view shows one of our error pages rather than the site.
    pub failed: Cell<bool>,
    failing: Cell<bool>,
    /// Whether this tab has ever shown a page.
    committed: Cell<bool>,
    /// Blocked resources seen on the current page.
    pub blocked: RefCell<HashSet<String>>,
    /// When the tab last stopped being the visible one.
    pub last_used: Cell<Instant>,
    /// The web process was stopped to save memory.
    sleeping: Cell<bool>,
    /// Shares a web process with the tab that opened it, or that it opened.
    pub related: Cell<bool>,
}

/// Whether the page holds input that unloading it would lose.
const UNSAVED_INPUT: &str = r#"
[...document.querySelectorAll('input:not([type=hidden]):not([type=submit]):not([type=button]),textarea')]
  .some(e => e.type === 'checkbox' || e.type === 'radio' ? e.checked !== e.defaultChecked : e.value !== e.defaultValue)
  || !!document.querySelector('[contenteditable]:not([contenteditable=false])')
"#;

impl Tab {
    /// Builds the tab. `related` is the opener, for script-opened windows.
    pub fn new(window: &Rc<Window>, related: Option<&WebView>) -> Rc<Self> {
        let app = &window.app;
        let manager = app.new_manager();
        let builder = WebView::builder().user_content_manager(&manager).settings(&app.web_settings);
        let view = match related {
            Some(parent) => builder.related_view(parent).build(),
            None => builder.web_context(&app.web_context(window.private)).build(),
        };
        view.set_hexpand(true);
        view.set_vexpand(true);

        let bars = gtk::Box::new(gtk::Orientation::Vertical, 0);
        let page = gtk::Box::new(gtk::Orientation::Vertical, 0);
        page.pack_start(&bars, false, false, 0);
        page.pack_start(&view, true, true, 0);
        page.show_all();

        let chip = gtk::EventBox::new();
        chip.add_events(gdk::EventMask::BUTTON1_MOTION_MASK);
        let chip_box = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        class(&chip_box, "tab");
        let icon = icons::image("globe");
        let spinner = gtk::Spinner::new();
        spinner.set_no_show_all(true);
        let label = gtk::Label::new(Some("New Tab"));
        label.set_ellipsize(gtk::pango::EllipsizeMode::End);
        label.set_width_chars(1);
        label.set_max_width_chars(22);
        label.set_xalign(0.0);
        let audio = icon_button("sound", "Mute tab");
        audio.set_no_show_all(true);
        let close = icon_button("close", "Close tab (Ctrl+W)");

        chip_box.pack_start(&icon, false, false, 0);
        chip_box.pack_start(&spinner, false, false, 0);
        chip_box.pack_start(&label, true, true, 0);
        chip_box.pack_start(&audio, false, false, 0);
        chip_box.pack_start(&close, false, false, 0);
        chip.add(&chip_box);
        chip.show_all();
        // Their visibility follows tab state, which `show_all` must not undo.
        icon.set_no_show_all(true);
        label.set_no_show_all(true);
        close.set_no_show_all(true);

        let tab = Rc::new(Self {
            id: app.next_id(),
            view,
            bars,
            page,
            chip,
            chip_box,
            icon,
            spinner,
            label,
            audio,
            close,
            pinned: Cell::new(false),
            lazy: RefCell::new(None),
            failed: Cell::new(false),
            failing: Cell::new(false),
            committed: Cell::new(false),
            blocked: RefCell::new(HashSet::new()),
            last_used: Cell::new(Instant::now()),
            sleeping: Cell::new(false),
            related: Cell::new(false),
        });
        wire_chip(window, &tab);
        wire_view(window, &tab);
        wire_policies(window, &tab);

        let (weak, id) = (Rc::downgrade(window), tab.id);
        manager.connect_script_message_received(Some(super::scripts::WORLD), move |_, result| {
            use javascriptcore::ValueExt;
            if let (Some(window), Some(value)) = (weak.upgrade(), result.js_value()) {
                super::actions::handle(&window, id, &value.to_str());
            }
        });
        tab
    }

    pub fn url(&self) -> String {
        if let Some((url, _)) = self.lazy.borrow().as_ref() {
            return url.clone();
        }
        self.view.uri().map(Into::into).unwrap_or_default()
    }

    pub fn title(&self) -> String {
        if let Some((_, title)) = self.lazy.borrow().as_ref() {
            return title.clone();
        }
        match self.view.title() {
            Some(t) if !t.is_empty() => t.into(),
            _ => {
                let url = self.url();
                if url.is_empty() || url == super::app::HOME { "New Tab".into() } else { url }
            }
        }
    }

    /// Replaces the view with an error page that keeps the failing address.
    fn show_error(&self, dark: bool, heading: &str, detail: &str, uri: &str) {
        self.failing.set(true);
        self.view.load_alternate_html(&pages::error_page(dark, heading, detail, uri), uri, None);
    }

    /// Loads a restored or sleeping page when it is shown.
    pub fn wake(&self) {
        let lazy = self.lazy.borrow_mut().take();
        if self.sleeping.replace(false) {
            self.chip_box.style_context().remove_class("asleep");
            // Reloading keeps the back/forward history.
            self.view.reload();
        } else if let Some((url, _)) = lazy {
            self.view.load_uri(&url);
        }
    }

    /// Reloads the page, waking the tab first if needed.
    pub fn reload(&self) {
        if self.sleeping.get() {
            self.wake();
        } else {
            self.view.reload();
        }
    }

    /// Whether unloading now would interrupt or lose something.
    fn may_sleep(&self) -> bool {
        !self.sleeping.get()
            && self.lazy.borrow().is_none()
            && !self.related.get()
            && !self.pinned.get()
            && !self.failed.get()
            && !self.view.is_loading()
            && !self.view.is_playing_audio()
            && self.view.camera_capture_state() == MediaCaptureState::None
            && self.view.microphone_capture_state() == MediaCaptureState::None
            && self.bars.children().is_empty()
            && util::is_web_url(&self.url())
    }

    /// Stops the web process of an idle background tab.
    pub fn sleep(self: &Rc<Self>, window: &Rc<Window>) {
        if !self.may_sleep() {
            return;
        }
        let (tab, window) = (Rc::downgrade(self), Rc::downgrade(window));
        self.view.evaluate_javascript(
            UNSAVED_INPUT,
            Some(super::scripts::WORLD),
            None,
            gio::Cancellable::NONE,
            move |result| {
                use javascriptcore::ValueExt;
                // If the page cannot be inspected, leave it alone.
                if result.map_or(true, |value| value.to_boolean()) {
                    return;
                }
                if let (Some(tab), Some(window)) = (tab.upgrade(), window.upgrade())
                    && window.active_id() != tab.id
                    && tab.may_sleep()
                {
                    *tab.lazy.borrow_mut() = Some((tab.url(), tab.title()));
                    tab.sleeping.set(true);
                    tab.view.terminate_web_process();
                    class(&tab.chip_box, "asleep");
                }
            },
        );
    }

    /// Syncs the chip with the page.
    pub fn refresh_chip(&self) {
        let title = self.title();
        self.label.set_text(&title);
        self.chip.set_tooltip_text(Some(&title));

        let loading = self.view.is_loading();
        self.icon.set_visible(!loading);
        self.spinner.set_visible(loading);
        if loading {
            self.spinner.start();
        } else {
            self.spinner.stop();
        }

        let pinned = self.pinned.get();
        self.label.set_visible(!pinned);
        self.close.set_visible(!pinned);
        set_class(&self.chip_box, "pinned", pinned);

        let muted = self.view.is_muted();
        self.audio.set_visible(muted || self.view.is_playing_audio());
        set_icon(&self.audio, if muted { "muted" } else { "sound" });
        self.audio.set_tooltip_text(Some(if muted { "Unmute tab" } else { "Mute tab" }));
    }

    fn refresh_favicon(&self) {
        let scale = self.icon.scale_factor().max(1);
        let scaled = self.view.favicon().and_then(|surface| {
            let source = gtk::cairo::ImageSurface::try_from(surface).ok()?;
            let size = 16 * scale;
            let target = gtk::cairo::ImageSurface::create(gtk::cairo::Format::ARgb32, size, size).ok()?;
            let cr = gtk::cairo::Context::new(&target).ok()?;
            cr.scale(
                f64::from(size) / f64::from(source.width().max(1)),
                f64::from(size) / f64::from(source.height().max(1)),
            );
            cr.set_source_surface(&source, 0.0, 0.0).ok()?;
            cr.paint().ok()?;
            target.set_device_scale(f64::from(scale), f64::from(scale));
            Some(target)
        });
        match scaled {
            Some(surface) => {
                // A site icon must survive theme repaints.
                self.icon.set_widget_name("favicon");
                self.icon.set_from_surface(Some(&surface));
            }
            None => icons::set(&self.icon, "globe"),
        }
    }

    /// Shows a prompt bar. `answer` receives the chosen button (or `None` if the
    /// bar went away unanswered) and the checkbox state.
    pub fn ask(
        &self,
        text: &str,
        buttons: &[&str],
        check: Option<&str>,
        persist: bool,
        answer: impl FnOnce(Option<usize>, bool) + 'static,
    ) -> gtk::Box {
        let bar = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        bar.style_context().add_class("bar");
        bar.set_widget_name(&if persist { PERSIST.to_string() } else { self.url() });

        let label = gtk::Label::new(Some(text));
        label.set_line_wrap(true);
        label.set_xalign(0.0);
        bar.pack_start(&label, true, true, 0);
        let check = check.map(|c| {
            let toggle = gtk::CheckButton::with_label(c);
            bar.pack_start(&toggle, false, false, 0);
            toggle
        });

        let answer: Rc<RefCell<Option<Box<dyn FnOnce(Option<usize>, bool)>>>> =
            Rc::new(RefCell::new(Some(Box::new(answer))));
        for (index, name) in buttons.iter().enumerate() {
            let button = gtk::Button::with_label(name);
            if index == buttons.len() - 1 {
                button.style_context().add_class("suggested");
            }
            let (answer, bar_ref, check) = (answer.clone(), bar.downgrade(), check.clone());
            button.connect_clicked(move |_| {
                let ticked = check.as_ref().is_some_and(|c| c.is_active());
                let callback = answer.borrow_mut().take();
                if let Some(callback) = callback {
                    callback(Some(index), ticked);
                }
                if let Some(bar) = bar_ref.upgrade() {
                    // SAFETY: the bar is detached from any further use.
                    unsafe { bar.destroy() };
                }
            });
            bar.pack_start(&button, false, false, 0);
        }
        bar.connect_destroy(move |_| {
            let callback = answer.borrow_mut().take();
            if let Some(callback) = callback {
                callback(None, false);
            }
        });
        self.bars.pack_start(&bar, false, false, 0);
        bar.show_all();
        bar
    }

    /// Removes prompts raised by a page we have left.
    fn drop_stale_bars(&self) {
        let url = self.url();
        for bar in self.bars.children() {
            let name = bar.widget_name();
            if name != PERSIST && name != url {
                // SAFETY: the bar is detached from any further use.
                unsafe { bar.destroy() };
            }
        }
    }
}

/// Runs `body` with the window and tab, if both still exist.
fn with(window: &Weak<Window>, id: u64, body: impl FnOnce(&Rc<Window>, Rc<Tab>)) {
    if let Some(window) = window.upgrade()
        && let Some(tab) = window.tab(id)
    {
        body(&window, tab);
    }
}

fn wire_chip(window: &Rc<Window>, tab: &Rc<Tab>) {
    let id = tab.id;
    let weak = Rc::downgrade(window);
    tab.chip.connect_button_press_event(move |_, event| {
        with(&weak, id, |window, _| match event.button() {
            1 => window.activate(id),
            2 => window.close_tab(id),
            3 => window.tab_menu(id, event),
            _ => {}
        });
        glib::Propagation::Stop
    });
    let weak = Rc::downgrade(window);
    tab.chip.connect_motion_notify_event(move |_, event| {
        let (x, y) = event.root();
        with(&weak, id, |window, _| window.drag_tab(id, x, y));
        glib::Propagation::Proceed
    });
    let weak = Rc::downgrade(window);
    tab.close.connect_clicked(move |_| with(&weak, id, |window, _| window.close_tab(id)));
    let weak = Rc::downgrade(window);
    tab.audio.connect_clicked(move |_| with(&weak, id, |window, _| window.toggle_mute(id)));
}

fn wire_view(window: &Rc<Window>, tab: &Rc<Tab>) {
    let id = tab.id;
    let view = &tab.view;

    macro_rules! on_change {
        ($($signal:ident),*) => {$({
            let weak = Rc::downgrade(window);
            view.$signal(move |_| with(&weak, id, |window, tab| window.tab_changed(&tab)));
        })*};
    }
    on_change!(
        connect_uri_notify,
        connect_estimated_load_progress_notify,
        connect_is_loading_notify,
        connect_is_playing_audio_notify,
        connect_is_muted_notify
    );

    let weak = Rc::downgrade(window);
    view.connect_title_notify(move |view| {
        with(&weak, id, |window, tab| {
            window.tab_changed(&tab);
            if !window.private
                && !tab.failed.get()
                && !tab.failing.get()
                && let (Some(url), Some(title)) = (view.uri(), view.title())
                && !title.is_empty()
            {
                let _ = window.app.db.history.update_title(&url, &title);
            }
        })
    });

    let weak = Rc::downgrade(window);
    view.connect_favicon_notify(move |_| with(&weak, id, |_, tab| tab.refresh_favicon()));

    let weak = Rc::downgrade(window);
    view.connect_load_changed(move |view, event| {
        with(&weak, id, |window, tab| match event {
            LoadEvent::Started | LoadEvent::Redirected => {
                tab.blocked.borrow_mut().clear();
                apply_javascript_rule(window, view);
            }
            LoadEvent::Committed => {
                tab.committed.set(true);
                tab.failed.set(tab.failing.take());
                tab.drop_stale_bars();
                window.set_status(None);
                let host = view.uri().and_then(|u| util::host_of(&u)).unwrap_or_default();
                apply_javascript_rule(window, view);
                let fallback = window.app.default_zoom().to_string();
                let zoom: f64 = window.app.pref(&format!("zoom:{host}"), &fallback).parse().unwrap_or(1.0);
                view.set_zoom_level(zoom.clamp(0.3, 4.0));
                window.tab_changed(&tab);
            }
            LoadEvent::Finished => {
                record_visit(window, &tab);
                window.tab_changed(&tab);
                window.app.save_session();
            }
            _ => {}
        })
    });

    let weak = Rc::downgrade(window);
    view.connect_load_failed(move |_, _, uri, error| {
        // Cancelled loads and loads turned into downloads are not failures.
        if error.matches(NetworkError::Cancelled)
            || error.matches(PolicyError::FrameLoadInterruptedByPolicyChange)
        {
            if error.matches(PolicyError::FrameLoadInterruptedByPolicyChange) {
                discard_if_empty(&weak, id);
            }
            return false;
        }
        with(&weak, id, |window, tab| {
            if window.app.bad_certs.borrow().contains(&origin(uri)) {
                return certificate_error(window, &tab, uri);
            }
            tab.show_error(window.app.dark(), "This page can't be reached", &error.to_string(), uri);
            offer_http(window, &tab, uri);
        });
        true
    });

    // Certificate problems are never bypassable.
    let weak = Rc::downgrade(window);
    view.connect_load_failed_with_tls_errors(move |_, uri, _, _| {
        with(&weak, id, |window, tab| {
            window.app.bad_certs.borrow_mut().insert(origin(uri));
            certificate_error(window, &tab, uri);
        });
        true
    });

    let weak = Rc::downgrade(window);
    view.connect_web_process_terminated(move |_, _| {
        with(&weak, id, |window, tab| {
            if tab.sleeping.get() {
                return;
            }
            tab.show_error(window.app.dark(), "This tab crashed", "Reload to try again.", &tab.url());
        })
    });

    let weak = Rc::downgrade(window);
    view.connect_close(move |_| with(&weak, id, |window, _| window.close_tab(id)));

    let weak = Rc::downgrade(window);
    view.connect_mouse_target_changed(move |_, hit, _| {
        with(&weak, id, |window, _| window.set_status(hit.link_uri().as_deref()))
    });

    let weak = Rc::downgrade(window);
    view.connect_enter_fullscreen(move |_| {
        with(&weak, id, |window, _| window.set_chrome_visible(false));
        false
    });
    let weak = Rc::downgrade(window);
    view.connect_leave_fullscreen(move |_| {
        with(&weak, id, |window, _| window.set_chrome_visible(true));
        false
    });

    // The mouse's side buttons go back and forward.
    view.connect_button_press_event(|view, event| match event.button() {
        8 => {
            view.go_back();
            glib::Propagation::Stop
        }
        9 => {
            view.go_forward();
            glib::Propagation::Stop
        }
        _ => glib::Propagation::Proceed,
    });

    let weak = Rc::downgrade(window);
    view.connect_scroll_event(move |_, event| {
        if !event.state().contains(gdk::ModifierType::CONTROL_MASK) {
            return glib::Propagation::Proceed;
        }
        let delta = match event.direction() {
            gdk::ScrollDirection::Up => -1.0,
            gdk::ScrollDirection::Down => 1.0,
            gdk::ScrollDirection::Smooth => event.delta().1,
            _ => 0.0,
        };
        // Touchpads send many tiny steps.
        if delta.abs() >= 0.5 {
            with(&weak, id, |window, _| window.zoom_step(delta < 0.0));
        }
        glib::Propagation::Stop
    });

    if let Some(find) = view.find_controller() {
        let weak = Rc::downgrade(window);
        find.connect_counted_matches(move |_, count| {
            with(&weak, id, |window, _| window.set_match_count(count))
        });
    }

    let weak = Rc::downgrade(window);
    view.connect_context_menu(move |view, menu, _, hit| {
        let mut position = 0;
        let mut add = |label: &str, action: Box<dyn Fn(&Rc<Window>)>| {
            let item = gio::SimpleAction::new("norva", None);
            let weak = weak.clone();
            item.connect_activate(move |_, _| with(&weak, id, |window, _| action(window)));
            menu.insert(&ContextMenuItem::from_gaction(&item, label, None), position);
            position += 1;
        };
        if hit.context_is_link()
            && let Some(link) = hit.link_uri()
            && util::is_web_url(&link)
        {
            let url = link.to_string();
            add("Open Link in New Tab", Box::new(move |window| drop(window.open_tab(&url, false))));
            let url = link.to_string();
            add("Open Link in Private Window", Box::new(move |window| window.open_window(true, &url)));
            let url = adblocker::strip_tracking(&link).unwrap_or_else(|| link.to_string());
            add(
                "Copy Clean Link",
                Box::new(move |_| gtk::Clipboard::get(&gdk::SELECTION_CLIPBOARD).set_text(&url)),
            );
        }
        if hit.context_is_image()
            && let Some(image) = hit.image_uri()
            && util::is_web_url(&image)
        {
            let url = image.to_string();
            add("Open Image in New Tab", Box::new(move |window| drop(window.open_tab(&url, false))));
        }
        if hit.context_is_selection() {
            let view = view.clone();
            add("Search the Web for Selection", Box::new(move |window| search_selection(window, &view)));
        }
        false
    });
}

/// Opens a new tab searching for the selected text with the default engine.
fn search_selection(window: &Rc<Window>, view: &WebView) {
    let weak = Rc::downgrade(window);
    view.evaluate_javascript(
        "String(window.getSelection()).slice(0, 500)",
        Some(super::scripts::WORLD),
        None,
        gio::Cancellable::NONE,
        move |result| {
            use javascriptcore::ValueExt;
            let text = result.map(|v| v.to_str().trim().to_string()).unwrap_or_default();
            if let Some(window) = weak.upgrade()
                && !text.is_empty()
            {
                let engine = window.app.db.settings.get_default_engine();
                let url = crate::search::engine::expand_search_template(&engine.query_template, &text);
                window.open_tab(&url, true);
            }
        },
    );
}

fn apply_javascript_rule(window: &Rc<Window>, view: &WebView) {
    let host = view.uri().and_then(|u| util::host_of(&u)).unwrap_or_default();
    let off = window.app.js_off().contains(&host);
    let settings = if off { &window.app.web_settings_nojs } else { &window.app.web_settings };
    if WebViewExt::settings(view).as_ref() != Some(settings) {
        view.set_settings(settings);
    }
}

fn origin(uri: &str) -> String {
    url::Url::parse(uri).map(|u| u.origin().ascii_serialization()).unwrap_or_default()
}

fn certificate_error(window: &Rc<Window>, tab: &Tab, uri: &str) {
    tab.show_error(
        window.app.dark(),
        "Your connection is not private",
        "The server's security certificate is not valid, so NORVA stopped before sending anything.",
        uri,
    );
}

/// A tab opened only to start a download has nothing to show.
fn discard_if_empty(window: &Weak<Window>, id: u64) {
    let window = window.clone();
    glib::idle_add_local_once(move || {
        with(&window, id, |window, tab| {
            if tab.committed.get() {
                return;
            }
            if window.tabs.borrow().len() > 1 {
                window.close_tab(id);
            } else {
                tab.view.load_uri(super::app::HOME);
            }
        })
    });
}

fn record_visit(window: &Rc<Window>, tab: &Tab) {
    let url = tab.url();
    if window.private || tab.failed.get() || tab.failing.get() || !util::is_web_url(&url) {
        return;
    }
    let title = tab.title();
    let search = SearchEngine::detect_search(&url);
    let (query, engine) = match &search {
        Some((q, e)) => (Some(q.as_str()), Some(e.as_str())),
        None => (None, None),
    };
    let _ = window.app.db.history.record_visit(&url, &title, query, engine);
}

/// After a failed HTTPS load, lets the user knowingly fall back to HTTP.
fn offer_http(window: &Rc<Window>, tab: &Rc<Tab>, uri: &str) {
    let Some(rest) = uri.strip_prefix("https://") else { return };
    let Some(host) = util::host_of(uri) else { return };
    if !window.app.flag("https_only", true) || util::is_local_host(&host) {
        return;
    }
    let plain = format!("http://{rest}");
    let (weak, id) = (Rc::downgrade(window), tab.id);
    let text = format!("A secure connection to {host} failed. Over HTTP, anyone on the network can read or change the page.");
    let bar = tab.ask(&text, &["Continue over HTTP"], None, false, move |choice, _| {
        if choice.is_none() {
            return;
        }
        let again = weak.clone();
        with(&weak, id, move |window, _| {
            window.app.allow_insecure(&host, move |_| with(&again, id, |_, tab| tab.view.load_uri(&plain)));
        });
    });
    // It belongs to the failing address, which the error page is about to commit.
    bar.set_widget_name(uri);
}

fn wire_policies(window: &Rc<Window>, tab: &Rc<Tab>) {
    let id = tab.id;

    let weak = Rc::downgrade(window);
    tab.view.connect_decide_policy(move |_, decision, kind| {
        match kind {
            PolicyDecisionType::NavigationAction => {
                let Some(action) = decision
                    .downcast_ref::<NavigationPolicyDecision>()
                    .and_then(|d| d.navigation_action())
                else {
                    return false;
                };
                let Some(uri) = action.request().and_then(|r| r.uri()) else { return false };
                let gesture = action.is_user_gesture();
                let clicked = action.navigation_type() == NavigationType::LinkClicked;
                let scheme = uri.split(':').next().unwrap_or("").to_lowercase();

                if !matches!(scheme.as_str(), "http" | "https" | "norva" | "about" | "blob" | "data" | "file") {
                    decision.ignore();
                    if gesture {
                        with(&weak, id, |_, tab| open_external(&tab, &uri));
                    }
                    return true;
                }
                let control = action.modifiers() & gdk::ModifierType::CONTROL_MASK.bits() != 0;
                if clicked && (control || action.mouse_button() == 2) && util::is_web_url(&uri) {
                    decision.ignore();
                    with(&weak, id, |window, _| {
                        let target = if !window.private {
                            match window.app.adblock.strip_url(&uri) {
                                Some(clean) => {
                                    let _ = window.app.adblock.evaluate_url(&uri);
                                    clean
                                }
                                None => uri.to_string(),
                            }
                        } else {
                            window.app.adblock.strip_url(&uri).unwrap_or_else(|| uri.to_string())
                        };
                        window.open_tab(&target, false);
                    });
                    return true;
                }
                if clicked {
                    let stripped = {
                        weak.upgrade().and_then(|w| {
                            let clean = w.app.adblock.strip_url(&uri)?;
                            if !w.private {
                                let _ = w.app.adblock.evaluate_url(&uri);
                            }
                            Some(clean)
                        })
                    };
                    if let Some(clean) = stripped {
                        decision.ignore();
                        with(&weak, id, |_, tab| tab.view.load_uri(&clean));
                        return true;
                    }
                }
                false
            }
            PolicyDecisionType::Response => {
                if let Some(response) = decision.downcast_ref::<ResponsePolicyDecision>()
                    && !response.is_mime_type_supported()
                {
                    decision.download();
                    return true;
                }
                false
            }
            _ => false,
        }
    });

    // Reached only for user gestures: WebKit blocks unsolicited pop-ups.
    let weak = Rc::downgrade(window);
    tab.view.connect_create(move |view, action| {
        let window = weak.upgrade()?;
        let uri = action.clone().request().and_then(|r| r.uri()).unwrap_or_default();
        if util::is_web_url(&uri)
            && let Some(host) = util::host_of(&uri)
        {
            let page = view.uri().and_then(|u| util::host_of(&u)).unwrap_or_default();
            if let Some(category) = window.app.adblock.classify_for_page(&host, &page) {
                if !window.private {
                    let _ = window.app.db.shields.record_block(category, &host, &page);
                }
                return None;
            }
        }
        Some(window.open_related_tab(view).view.clone().upcast())
    });

    let weak = Rc::downgrade(window);
    tab.view.connect_permission_request(move |_, request| {
        match weak.upgrade().and_then(|w| w.tab(id).map(|t| (w, t))) {
            Some((window, tab)) => permission(&window, &tab, request),
            None => request.deny(),
        }
        true
    });
}

fn open_external(tab: &Rc<Tab>, uri: &str) {
    let scheme = uri.split(':').next().unwrap_or("").to_string();
    let target = uri.to_string();
    tab.ask(&format!("Open this {scheme}: link in another application?"), &["Cancel", "Open"], None, false, move |choice, _| {
        if choice == Some(1) {
            let _ = gtk::show_uri_on_window(None::<&gtk::Window>, &target, gtk::current_event_time());
        }
    });
}

/// Zero-trust device access: a stored rule, or an explicit answer.
fn permission(window: &Rc<Window>, tab: &Rc<Tab>, request: &PermissionRequest) {
    let url = tab.url();
    let Some(host) = util::host_of(&url).filter(|_| util::is_secure_origin(&url)) else {
        return request.deny();
    };

    let mut sensors = Vec::new();
    if let Some(media) = request.downcast_ref::<UserMediaPermissionRequest>() {
        if media.is_for_video_device() {
            sensors.push(Sensor::Camera);
        }
        if media.is_for_audio_device() {
            sensors.push(Sensor::Microphone);
        }
    } else if request.is::<GeolocationPermissionRequest>() {
        sensors.push(Sensor::Location);
    } else if request.is::<NotificationPermissionRequest>() {
        return notification_permission(window, tab, host, request.clone());
    }
    if sensors.is_empty() {
        return request.deny();
    }

    let permissions = window.app.permissions.clone();
    let private = window.private;
    match permissions.decide(&host, &sensors) {
        PermissionPolicy::Allow => {
            request.allow();
            if !private {
                permissions.audit(&host, &sensors, true);
            }
        }
        PermissionPolicy::Block => {
            request.deny();
            if !private {
                permissions.audit(&host, &sensors, false);
            }
        }
        PermissionPolicy::Ask => {
            let names: Vec<&str> = sensors.iter().map(|s| s.label()).collect();
            let text = format!("{host} wants to use your {}.", names.join(" and "));
            let request = request.clone();
            let remember = (!private).then_some("Remember for this site");
            tab.ask(&text, &["Block", "Allow"], remember, false, move |choice, remembered| {
                let allow = choice == Some(1);
                if allow {
                    request.allow();
                } else {
                    request.deny();
                }
                if !private {
                    if remembered && choice.is_some() {
                        permissions.remember(&host, &sensors, allow);
                    }
                    permissions.audit(&host, &sensors, allow);
                }
            });
        }
    }
}

fn notification_permission(window: &Rc<Window>, tab: &Rc<Tab>, host: String, request: PermissionRequest) {
    let key = format!("notify:{host}");
    match window.app.pref(&key, "").as_str() {
        "allow" if !window.private => request.allow(),
        "" if !window.private => {
            let app = window.app.clone();
            let text = format!("{host} wants to send you notifications.");
            tab.ask(&text, &["Block", "Allow"], None, false, move |choice, _| {
                if choice == Some(1) {
                    request.allow();
                } else {
                    request.deny();
                }
                if let Some(index) = choice {
                    app.set_pref(&key, if index == 1 { "allow" } else { "block" });
                }
            });
        }
        _ => request.deny(),
    }
}
