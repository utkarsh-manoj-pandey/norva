// ============================================================================
// NORVA: Native Open-source Rust-based Virtual Access
// File: src/browser/tools.rs
// Description: Page actions: save, screenshot, copy link and view source.
// ============================================================================

use std::rc::Rc;

use gtk::prelude::*;
use gtk::{cairo, gdk, gio};
use webkit2gtk::*;

use super::tab::Tab;
use super::window::Window;
use crate::privacy::adblocker;
use crate::util;

/// Writes a snapshot as PNG without ever replacing a file.
fn write_png(surface: cairo::Surface, title: &str) -> Option<std::path::PathBuf> {
    let image = cairo::ImageSurface::try_from(surface).ok()?;
    let pixbuf = gdk::pixbuf_get_from_surface(&image, 0, 0, image.width(), image.height())?;
    let dir = dirs::download_dir().or_else(dirs::home_dir)?;
    std::fs::create_dir_all(&dir).ok()?;
    let path = util::unique_path(&dir, &util::safe_filename(&format!("{title} screenshot.png")));
    pixbuf.savev(&path, "png", &[]).ok()?;
    Some(path)
}

impl Window {
    pub(super) fn save_page(&self) {
        let Some(tab) = self.active_tab() else { return };
        let dialog = gtk::FileChooserNative::new(
            Some("Save page"),
            Some(&self.win),
            gtk::FileChooserAction::Save,
            Some("_Save"),
            Some("_Cancel"),
        );
        dialog.set_do_overwrite_confirmation(true);
        dialog.set_current_name(&format!("{}.mhtml", util::safe_filename(&tab.title())));
        if dialog.run() == gtk::ResponseType::Accept
            && let Some(path) = dialog.filename()
        {
            tab.view.save_to_file(&gio::File::for_path(path), SaveMode::Mhtml, gio::Cancellable::NONE, |result| {
                if let Err(err) = result {
                    eprintln!("norva: could not save page: {err}");
                }
            });
        }
    }

    /// Saves the whole page, not only the visible part, to Downloads.
    pub(super) fn screenshot(self: &Rc<Self>) {
        let Some(tab) = self.active_tab() else { return };
        let (weak, title) = (Rc::downgrade(self), tab.title());
        tab.view.snapshot(
            SnapshotRegion::FullDocument,
            SnapshotOptions::NONE,
            gio::Cancellable::NONE,
            move |result| {
                let Some(window) = weak.upgrade() else { return };
                match result.ok().and_then(|surface| write_png(surface, &title)) {
                    Some(path) => {
                        let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
                        window.toast(&format!("Saved {name} to Downloads"));
                    }
                    None => window.toast("This page is too large to capture"),
                }
            },
        );
    }

    /// Copies the address without its click-tracking parameters.
    pub(super) fn copy_link(self: &Rc<Self>) {
        let Some(url) = self.active_tab().map(|t| t.url()).filter(|u| util::is_web_url(u)) else { return };
        let clean = adblocker::strip_tracking(&url).unwrap_or(url);
        gtk::Clipboard::get(&gdk::SELECTION_CLIPBOARD).set_text(&clean);
        self.toast("Link copied");
    }

    pub(super) fn view_source(self: &Rc<Self>) {
        let Some(resource) = self.active_tab().and_then(|t| t.view.main_resource()) else { return };
        let weak = Rc::downgrade(self);
        WebResourceExt::data(&resource, gio::Cancellable::NONE, move |result| {
            if let (Some(window), Ok(bytes)) = (weak.upgrade(), result) {
                let tab: Rc<Tab> = window.open_tab("about:blank", true);
                tab.view.load_plain_text(&String::from_utf8_lossy(&bytes));
            }
        });
    }
}
