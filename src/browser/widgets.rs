// ============================================================================
// NORVA: Native Open-source Rust-based Virtual Access
// File: src/browser/widgets.rs
// Description: Small GTK constructors shared by the chrome.
// ============================================================================

use gtk::prelude::*;

use crate::ui::icons;

pub fn class(widget: &impl IsA<gtk::Widget>, name: &str) {
    widget.style_context().add_class(name);
}

pub fn set_class(widget: &impl IsA<gtk::Widget>, name: &str, on: bool) {
    let style = widget.style_context();
    if on {
        style.add_class(name);
    } else {
        style.remove_class(name);
    }
}

pub fn hbox(spacing: i32) -> gtk::Box {
    gtk::Box::new(gtk::Orientation::Horizontal, spacing)
}

pub fn vbox(spacing: i32) -> gtk::Box {
    gtk::Box::new(gtk::Orientation::Vertical, spacing)
}

pub fn icon_button(name: &str, tooltip: &str) -> gtk::Button {
    let button = gtk::Button::new();
    button.set_image(Some(&icons::image(name)));
    button.set_always_show_image(true);
    button.set_tooltip_text(Some(tooltip));
    button.set_focus_on_click(false);
    button.set_valign(gtk::Align::Center);
    button
}

/// Swaps the icon of a button made by [`icon_button`].
pub fn set_icon(button: &gtk::Button, name: &str) {
    if let Some(image) = button.image().and_then(|i| i.downcast::<gtk::Image>().ok()) {
        icons::set(&image, name);
    }
}

/// A scroller that never shows bars, for strips that may overflow.
pub fn scroller(child: &impl IsA<gtk::Widget>) -> gtk::ScrolledWindow {
    let scroll = gtk::ScrolledWindow::new(gtk::Adjustment::NONE, gtk::Adjustment::NONE);
    scroll.set_policy(gtk::PolicyType::External, gtk::PolicyType::Never);
    scroll.set_propagate_natural_width(true);
    scroll.set_propagate_natural_height(true);
    scroll.add(child);
    scroll
}

/// A popover styled like the rest of the chrome.
pub fn popover(anchor: &impl IsA<gtk::Widget>) -> gtk::Popover {
    let popover = gtk::Popover::new(Some(anchor));
    class(&popover, "norva");
    popover
}

/// A flat menu row: icon, label and keyboard hint.
pub fn menu_row(icon: &str, label: &str, hint: &str) -> gtk::Button {
    let row = hbox(10);
    if !icon.is_empty() {
        row.pack_start(&icons::image(icon), false, false, 0);
    }
    let name = gtk::Label::new(Some(label));
    name.set_xalign(0.0);
    name.set_ellipsize(gtk::pango::EllipsizeMode::End);
    name.set_max_width_chars(44);
    row.pack_start(&name, true, true, 0);
    let keys = gtk::Label::new(Some(hint));
    class(&keys, "dim");
    row.pack_end(&keys, false, false, 0);
    let button = gtk::Button::new();
    button.add(&row);
    button
}

pub fn separator() -> gtk::Separator {
    gtk::Separator::new(gtk::Orientation::Horizontal)
}

pub fn wrapped_label(text: &str) -> gtk::Label {
    let label = gtk::Label::new(Some(text));
    label.set_line_wrap(true);
    label.set_max_width_chars(36);
    label.set_xalign(0.0);
    label
}
