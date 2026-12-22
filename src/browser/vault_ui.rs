// ============================================================================
// NORVA: Native Open-source Rust-based Virtual Access
// File: src/browser/vault_ui.rs
// Description: Native password dialogs, autofill and save prompts. Secrets are
//              never rendered into a web view except to fill the matching site.
// ============================================================================

use std::rc::Rc;
use std::time::Duration;

use gtk::prelude::*;
use gtk::{gdk, gio, glib};
use webkit2gtk::WebViewExt;

use super::app::App;
use super::scripts;
use super::tab::Tab;
use super::window::Window;
use crate::db::passwords_db::PasswordEntry;
use crate::util;
use crate::vault::Vault;

const IDLE_LOCK: Duration = Duration::from_secs(600);
const CLIPBOARD_TTL: Duration = Duration::from_secs(30);

/// Saved domains may have been typed as `www.example.com` or a full URL.
fn normalize(domain: &str) -> String {
    let lowered = domain.trim().to_lowercase();
    let host = util::host_of(&lowered).unwrap_or_else(|| lowered.split('/').next().unwrap_or("").to_string());
    host.strip_prefix("www.").unwrap_or(&host).to_string()
}

/// Credentials whose host is exactly the page's host (ignoring `www.`).
fn logins_for(app: &App, url: &str) -> Vec<PasswordEntry> {
    let Some(host) = util::host_of(url).filter(|_| util::is_secure_origin(url)) else { return Vec::new() };
    let host = normalize(&host);
    let mut all = app.db.passwords.get_all().unwrap_or_default();
    all.retain(|e| normalize(&e.domain) == host);
    all
}

pub fn has_login(app: &App, url: &str) -> bool {
    !logins_for(app, url).is_empty()
}

fn dialog(window: &Window, title: &str, action: &str) -> (gtk::Dialog, gtk::Box) {
    let dialog = gtk::Dialog::with_buttons(
        Some(title),
        Some(&window.win),
        gtk::DialogFlags::MODAL,
        &[("Cancel", gtk::ResponseType::Cancel), (action, gtk::ResponseType::Accept)],
    );
    dialog.style_context().add_class("norva");
    dialog.set_default_response(gtk::ResponseType::Accept);
    let content = dialog.content_area();
    content.set_spacing(8);
    content.set_border_width(14);
    (dialog, content)
}

fn field(content: &gtk::Box, hint: &str, secret: bool) -> gtk::Entry {
    let entry = gtk::Entry::new();
    entry.set_placeholder_text(Some(hint));
    entry.set_activates_default(true);
    entry.set_width_chars(36);
    if secret {
        entry.set_visibility(false);
        entry.set_input_purpose(gtk::InputPurpose::Password);
    }
    content.pack_start(&entry, false, false, 0);
    entry
}

fn note(content: &gtk::Box, text: &str) {
    let label = gtk::Label::new(Some(text));
    label.set_line_wrap(true);
    label.set_max_width_chars(42);
    label.set_xalign(0.0);
    content.pack_start(&label, false, false, 0);
}

fn close(dialog: gtk::Dialog) {
    // SAFETY: a dialog we own and no longer use.
    unsafe { dialog.destroy() };
}

fn arm_idle_lock(app: &Rc<App>) {
    let weak = Rc::downgrade(app);
    glib::timeout_add_local_once(IDLE_LOCK, move || {
        if let Some(app) = weak.upgrade() {
            app.vault.borrow_mut().take();
        }
    });
}

/// Makes sure the vault is open, asking for (or creating) the master password.
fn unlock(window: &Window) -> bool {
    let app = &window.app;
    if app.vault.borrow().is_some() {
        return true;
    }
    let meta = app.db.passwords.vault_meta();
    let creating = meta.is_none();
    let (title, action) = if creating { ("Create master password", "Create") } else { ("Unlock passwords", "Unlock") };
    let (ask, content) = dialog(window, title, action);
    if creating {
        note(
            &content,
            "This password encrypts your saved logins. It is not stored anywhere and cannot be recovered.",
        );
    }
    let first = field(&content, "Master password", true);
    let second = creating.then(|| field(&content, "Repeat master password", true));
    let error = gtk::Label::new(None);
    error.style_context().add_class("warn");
    content.pack_start(&error, false, false, 0);
    ask.show_all();

    let mut unlocked = false;
    while ask.run() == gtk::ResponseType::Accept {
        let password = first.text().to_string();
        match &meta {
            Some((salt, verifier)) => match Vault::open(&password, salt, verifier) {
                Some(vault) => {
                    *app.vault.borrow_mut() = Some(vault);
                    unlocked = true;
                }
                None => error.set_text("Wrong password."),
            },
            None => {
                if password.chars().count() < 8 {
                    error.set_text("Use at least 8 characters.");
                } else if second.as_ref().is_some_and(|s| s.text() != password) {
                    error.set_text("The passwords don't match.");
                } else if let Err(message) = create_vault(app, &password) {
                    error.set_text(&message);
                } else {
                    unlocked = true;
                }
            }
        }
        if unlocked {
            arm_idle_lock(app);
            break;
        }
    }
    close(ask);
    unlocked
}

/// Creates the vault and encrypts any logins saved by earlier versions.
fn create_vault(app: &App, password: &str) -> Result<(), String> {
    let (vault, salt, verifier) = Vault::create(password).ok_or("Could not derive a key.")?;
    let existing = app.db.passwords.get_all().map_err(|e| e.to_string())?;
    let mut sealed = Vec::new();
    for entry in existing {
        let context = Vault::context(&entry.domain, &entry.username);
        let secret = vault.seal(&entry.password, &context).ok_or("Encryption failed.")?;
        let notes = match &entry.notes {
            Some(n) => Some(vault.seal(n, &context).ok_or("Encryption failed.")?),
            None => None,
        };
        sealed.push((entry.id, secret, notes));
    }
    app.db.passwords.init_vault(&salt, &verifier, &sealed).map_err(|e| e.to_string())?;
    *app.vault.borrow_mut() = Some(vault);
    Ok(())
}

fn reveal(app: &App, entry: &PasswordEntry) -> Option<String> {
    let context = Vault::context(&entry.domain, &entry.username);
    app.vault.borrow().as_ref()?.open_field(&entry.password, &context)
}

fn store(app: &App, domain: &str, username: &str, password: &str) -> bool {
    let sealed = app.vault.borrow().as_ref().and_then(|v| v.seal(password, &Vault::context(domain, username)));
    sealed.is_some_and(|secret| app.db.passwords.save_credential(domain, username, &secret, None).is_ok())
}

/// Copies a secret and removes it from the clipboard shortly afterwards.
fn copy_secret(text: String) {
    let clipboard = gtk::Clipboard::get(&gdk::SELECTION_CLIPBOARD);
    clipboard.set_text(&text);
    glib::timeout_add_local_once(CLIPBOARD_TTL, move || {
        if clipboard.wait_for_text().is_some_and(|current| current == text) {
            clipboard.set_text("");
        }
    });
}

/// Fills the current page after an explicit user action.
pub fn fill(window: &Rc<Window>) {
    let Some(tab) = window.active_tab().filter(|t| !t.failed.get()) else { return };
    let url = tab.url();
    let logins = logins_for(&window.app, &url);
    if logins.is_empty() || !unlock(window) {
        return;
    }
    let chosen = if logins.len() == 1 {
        Some(0)
    } else {
        let (ask, content) = dialog(window, "Choose a login", "Fill");
        let combo = gtk::ComboBoxText::new();
        logins.iter().for_each(|l| combo.append_text(&l.username));
        combo.set_active(Some(0));
        content.pack_start(&combo, false, false, 0);
        ask.show_all();
        let choice = (ask.run() == gtk::ResponseType::Accept).then(|| combo.active()).flatten();
        close(ask);
        choice.map(|i| i as usize)
    };
    let Some(entry) = chosen.and_then(|i| logins.get(i)) else { return };
    // The page may have navigated while a dialog was open.
    let now = tab.url();
    let (Some(host), true) = (util::host_of(&now), util::host_of(&now) == util::host_of(&url)) else { return };
    if !util::is_secure_origin(&now) {
        return;
    }
    if let Some(password) = reveal(&window.app, entry) {
        tab.view.evaluate_javascript(
            &scripts::fill_login(&host, &entry.username, &password),
            Some(scripts::WORLD),
            None,
            gio::Cancellable::NONE,
            |_| {},
        );
    }
}

/// Asks whether to keep a login the user just submitted.
pub fn offer_save(window: &Rc<Window>, tab: &Rc<Tab>, username: &str, password: String) {
    let url = tab.url();
    let Some(host) = util::host_of(&url).filter(|_| util::is_secure_origin(&url)) else { return };
    let app = &window.app;
    let never = format!("nosave:{host}");
    if window.private || password.is_empty() || app.flag(&never, false) {
        return;
    }
    let known = logins_for(app, &url).into_iter().find(|e| e.username == username);
    if let Some(known) = &known
        && reveal(app, known).is_some_and(|saved| saved == password)
    {
        return;
    }
    let verb = if known.is_some() { "Update" } else { "Save" };
    let who = if username.is_empty() { String::new() } else { format!(" for {username}") };
    let domain = known.map_or_else(|| host.clone(), |e| e.domain);
    let username = username.to_string();
    let (weak, app) = (Rc::downgrade(window), app.clone());
    tab.ask(
        &format!("{verb} password{who} on {host}?"),
        &["Never", "Not now", verb],
        None,
        true,
        move |choice, _| match choice {
            Some(0) => app.set_pref(&never, "true"),
            Some(2) => {
                // Run after the click returns: unlocking shows a dialog.
                glib::idle_add_local_once(move || {
                    if let Some(window) = weak.upgrade()
                        && unlock(&window)
                    {
                        store(&window.app, &domain, &username, &password);
                        window.refresh();
                    }
                });
            }
            _ => {}
        },
    );
}

/// The password manager window.
pub fn manager(window: &Rc<Window>) {
    if !unlock(window) {
        return;
    }
    let app = window.app.clone();
    loop {
        let (view, content) = dialog(window, "Passwords", "Add login…");
        view.add_button("Lock", gtk::ResponseType::Reject);
        view.set_default_size(520, 420);
        let list = gtk::Box::new(gtk::Orientation::Vertical, 6);
        let entries = app.db.passwords.get_all().unwrap_or_default();
        if entries.is_empty() {
            note(&list, "No saved logins yet. NORVA offers to save one when you sign in to a site.");
        }
        for entry in entries {
            let row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
            let label = gtk::Label::new(Some(&format!("{} — {}", entry.domain, entry.username)));
            label.set_xalign(0.0);
            label.set_ellipsize(gtk::pango::EllipsizeMode::End);
            row.pack_start(&label, true, true, 0);

            let copy = gtk::Button::with_label("Copy password");
            let (app_ref, item) = (app.clone(), entry.clone());
            copy.connect_clicked(move |button| {
                if let Some(secret) = reveal(&app_ref, &item) {
                    copy_secret(secret);
                    button.set_label("Copied · clears in 30s");
                }
            });
            row.pack_start(&copy, false, false, 0);

            let delete = gtk::Button::with_label("Delete");
            let (app_ref, id, row_ref) = (app.clone(), entry.id, row.downgrade());
            delete.connect_clicked(move |button| {
                // A second click confirms.
                if button.label().as_deref() != Some("Confirm delete") {
                    return button.set_label("Confirm delete");
                }
                let _ = app_ref.db.passwords.delete(id);
                if let Some(row) = row_ref.upgrade() {
                    row.hide();
                }
            });
            row.pack_start(&delete, false, false, 0);
            list.pack_start(&row, false, false, 0);
        }
        let scroll = gtk::ScrolledWindow::new(gtk::Adjustment::NONE, gtk::Adjustment::NONE);
        scroll.add(&list);
        content.pack_start(&scroll, true, true, 0);
        view.show_all();
        let response = view.run();
        close(view);

        match response {
            gtk::ResponseType::Accept => add_login(window),
            gtk::ResponseType::Reject => {
                app.vault.borrow_mut().take();
                break;
            }
            _ => break,
        }
        // Read first: a borrow held across `unlock` would panic when it stores the vault.
        let locked = app.vault.borrow().is_none();
        if locked && !unlock(window) {
            break;
        }
    }
    window.refresh();
}

fn add_login(window: &Rc<Window>) {
    let (ask, content) = dialog(window, "Add login", "Save");
    let domain = field(&content, "Website, e.g. example.com", false);
    let username = field(&content, "Username", false);
    let password = field(&content, "Password", true);
    ask.show_all();
    if ask.run() == gtk::ResponseType::Accept {
        let host = normalize(&domain.text());
        if !host.is_empty() && !password.text().is_empty() {
            store(&window.app, &host, &username.text(), &password.text());
        }
    }
    close(ask);
}
