// ============================================================================
// NORVA: Native Open-source Rust-based Virtual Access
// File: src/ui/icons.rs
// Description: The icon set, embedded in the binary as tiny SVG paths so the
//              chrome looks the same under every desktop icon theme.
//              The chrome draws them itself: handing SVG to GDK would start a
//              sandboxed decoder process on some systems and stall startup.
// ============================================================================

use std::cell::{Cell, RefCell};
use std::collections::HashMap;

use gtk::cairo;
use gtk::prelude::*;

thread_local! {
    static DARK: Cell<bool> = const { Cell::new(true) };
    /// Rendered once per (name, theme, scale); the toolbar redraws often.
    static CACHE: RefCell<HashMap<(String, bool, i32), cairo::ImageSurface>> = RefCell::default();
}

const TAG: &str = "nv-icon:";

/// Shapes on a 24x24 grid, drawn as 1.9px strokes.
fn shapes(name: &str) -> &'static str {
    match name {
        "back" => r#"<path d="M19 12H5M11 6l-6 6 6 6"/>"#,
        "forward" => r#"<path d="M5 12h14M13 6l6 6-6 6"/>"#,
        "reload" => r#"<path d="M20 11a8 8 0 1 0-1.5 5.5M20 4v6h-6"/>"#,
        "close" => r#"<path d="M6 6l12 12M18 6L6 18"/>"#,
        "plus" => r#"<path d="M12 5v14M5 12h14"/>"#,
        "up" => r#"<path d="M6 15l6-6 6 6"/>"#,
        "down" => r#"<path d="M6 9l6 6 6-6"/>"#,
        "lock" => r#"<rect x="5" y="11" width="14" height="10" rx="2"/><path d="M8 11V7a4 4 0 0 1 8 0v4"/>"#,
        "warning" => r#"<path d="M12 4L2.5 20h19L12 4zM12 10v5M12 17.5v.1"/>"#,
        "info" => r#"<circle cx="12" cy="12" r="9"/><path d="M12 11v6M12 7.5v.1"/>"#,
        "search" => r#"<circle cx="11" cy="11" r="7"/><path d="M20 20l-4-4"/>"#,
        "star" | "star-filled" => {
            r#"<path d="M12 3.5l2.6 5.3 5.9.9-4.3 4.1 1 5.8-5.2-2.7-5.2 2.7 1-5.8-4.3-4.1 5.9-.9z"/>"#
        }
        "shield" => r#"<path d="M12 3l8 3v6c0 4.8-3.4 8-8 9-4.6-1-8-4.2-8-9V6z"/>"#,
        "download" => r#"<path d="M12 4v11M7 11l5 5 5-5M5 20h14"/>"#,
        "upload" => r#"<path d="M12 16V5M7 9l5-5 5 5M5 20h14"/>"#,
        "menu" => r#"<path d="M5 7h14M5 12h14M5 17h14"/>"#,
        "key" => r#"<circle cx="8" cy="15" r="4"/><path d="M11 12l8-8M16 7l3 3"/>"#,
        "sound" => r#"<path d="M11 5L6 9H3v6h3l5 4zM15.5 9a4 4 0 0 1 0 6M18.5 6a8 8 0 0 1 0 12"/>"#,
        "muted" => r#"<path d="M11 5L6 9H3v6h3l5 4zM16 9.5l5 5M21 9.5l-5 5"/>"#,
        "globe" => r#"<circle cx="12" cy="12" r="9"/><path d="M3 12h18M12 3c3 3.5 3 14.500 0 18M12 3c-3 3.500-3 14.500 0 18"/>"#,
        "panel" => r#"<rect x="3" y="4" width="18" height="16" rx="2"/><path d="M9 4v16"/>"#,
        "folder" => r#"<path d="M3 7a2 2 0 0 1 2-2h4l2 3h8a2 2 0 0 1 2 2v7a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2z"/>"#,
        "history" => r#"<path d="M4 8a9 9 0 1 1-1 4M3 4v5h5M12 8v4l3 2"/>"#,
        "bookmark" => r#"<path d="M6 4h12v17l-6-4-6 4z"/>"#,
        "settings" => r#"<path d="M4 7h9M17 7h3M4 17h3M11 17h9"/><circle cx="15" cy="7" r="2.500"/><circle cx="9" cy="17" r="2.500"/>"#,
        "private" => r#"<path d="M4 4l16 16M9.500 5.500A10 10 0 0 1 21 12a12 12 0 0 1-2 3M6 7a13 13 0 0 0-3 5c2 4 5.500 6 9 6 1.500 0 3-.400 4-1"/>"#,
        "window" => r#"<rect x="3" y="5" width="18" height="14" rx="2"/><path d="M3 9h18"/>"#,
        "reopen" => r#"<path d="M9 7L4 12l5 5M4 12h10a6 6 0 0 1 6 6"/>"#,
        "print" => r#"<path d="M7 9V4h10v5M7 17H4v-7h16v7h-3M7 14h10v6H7z"/>"#,
        "save" => r#"<path d="M5 4h11l4 4v12H5zM8 4v5h7M8 20v-6h8v6"/>"#,
        "code" => r#"<path d="M8 7l-5 5 5 5M16 7l5 5-5 5"/>"#,
        "reader" => r#"<path d="M3 5h6a3 3 0 0 1 3 3v12a3 3 0 0 0-3-2H3zM21 5h-6a3 3 0 0 0-3 3v12a3 3 0 0 1 3-2h6z"/>"#,
        "camera" => r#"<path d="M4 8h3l2-3h6l2 3h3v11H4z"/><circle cx="12" cy="13" r="3.500"/>"#,
        "copy" => r#"<rect x="9" y="9" width="11" height="11" rx="2"/><path d="M5 15V5a1 1 0 0 1 1-1h9"/>"#,
        "trash" => r#"<path d="M5 7h14M9 7V4h6v3M7 7l1 13h8l1-13"/>"#,
        "moon" => r#"<path d="M20 14.500A8 8 0 0 1 9.500 4a8 8 0 1 0 10.500 10.500z"/>"#,
        "power" => r#"<path d="M12 4v8M7.500 7a7 7 0 1 0 9 0"/>"#,
        "fullscreen" => r#"<path d="M4 9V4h5M15 4h5v5M20 15v5h-5M9 20H4v-5"/>"#,
        "minimize" => r#"<path d="M6 12h12"/>"#,
        "maximize" => r#"<rect x="6" y="6" width="12" height="12" rx="2"/>"#,
        _ => r#"<path d="M6 3h8l4 4v14H6zM14 3v4h4"/>"#,
    }
}

/// An inline `<svg>` element, for the chrome and for `norva://` pages.
pub fn svg(name: &str, color: &str, size: i32) -> String {
    let fill = if name == "star-filled" { color } else { "none" };
    format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{size}\" height=\"{size}\" viewBox=\"0 0 24 24\" \
         fill=\"{fill}\" stroke=\"{color}\" stroke-width=\"1.9\" stroke-linecap=\"round\" \
         stroke-linejoin=\"round\">{}</svg>",
        shapes(name)
    )
}

fn color(tone: &str) -> &'static str {
    let dark = DARK.get();
    match tone {
        "accent" if dark => "#9d9eff",
        "accent" => "#4f51d8",
        "warn" => "#e5a00d",
        "good" if dark => "#4cc38a",
        "good" => "#1a8f5c",
        _ if dark => "#c6c8d6",
        _ => "#41455a",
    }
}

/// The value of `key="…"` in an SVG element.
fn attribute<'a>(element: &'a str, key: &str) -> Option<&'a str> {
    let at = element.find(&format!(" {key}=\""))? + key.len() + 3;
    let rest = &element[at..];
    Some(&rest[..rest.find('"')?])
}

/// Splits path data into commands and numbers.
struct Scanner<'a>(&'a str);

impl Scanner<'_> {
    fn command(&mut self) -> Option<char> {
        self.0 = self.0.trim_start();
        let c = self.0.chars().next().filter(char::is_ascii_alphabetic)?;
        self.0 = &self.0[1..];
        Some(c)
    }

    fn number(&mut self) -> Option<f64> {
        self.0 = self.0.trim_start_matches([' ', ',']);
        let mut dot = false;
        let end = self
            .0
            .char_indices()
            .find(|&(i, c)| match c {
                '-' => i > 0,
                '.' => std::mem::replace(&mut dot, true),
                c => !c.is_ascii_digit(),
            })
            .map_or(self.0.len(), |(i, _)| i);
        let value = self.0[..end].parse().ok()?;
        self.0 = &self.0[end..];
        Some(value)
    }
}

/// An SVG elliptical arc from the current point (SVG 1.1, appendix F.6).
fn arc(cr: &cairo::Context, [rx, ry, rotation, large, sweep, x, y]: [f64; 7]) {
    let Ok((x0, y0)) = cr.current_point() else { return };
    if rx == 0.0 || ry == 0.0 {
        return cr.line_to(x, y);
    }
    let (sin, cos) = rotation.to_radians().sin_cos();
    let (dx, dy) = ((x0 - x) / 2.0, (y0 - y) / 2.0);
    let (px, py) = (cos * dx + sin * dy, cos * dy - sin * dx);
    // Radii too small to span the chord are scaled up.
    let grow = ((px / rx).powi(2) + (py / ry).powi(2)).sqrt().max(1.0);
    let (rx, ry) = (rx.abs() * grow, ry.abs() * grow);
    let denominator = (rx * py).powi(2) + (ry * px).powi(2);
    let factor = (((rx * ry).powi(2) - denominator).max(0.0) / denominator).sqrt();
    let factor = if (large != 0.0) == (sweep != 0.0) { -factor } else { factor };
    let (cx, cy) = (factor * rx * py / ry, -factor * ry * px / rx);
    let centre = (cos * cx - sin * cy + (x0 + x) / 2.0, sin * cx + cos * cy + (y0 + y) / 2.0);
    let start = ((py - cy) / ry).atan2((px - cx) / rx);
    let end = ((-py - cy) / ry).atan2((-px - cx) / rx);
    let _ = cr.save();
    cr.translate(centre.0, centre.1);
    cr.rotate(rotation.to_radians());
    cr.scale(rx, ry);
    if sweep != 0.0 {
        cr.arc(0.0, 0.0, 1.0, start, end);
    } else {
        cr.arc_negative(0.0, 0.0, 1.0, start, end);
    }
    let _ = cr.restore();
}

/// Adds SVG path data to `cr`; `false` if it uses something unsupported.
fn trace_path(cr: &cairo::Context, data: &str) -> bool {
    let mut scanner = Scanner(data);
    let mut command = ' ';
    loop {
        if let Some(next) = scanner.command() {
            command = next;
        } else if scanner.0.trim().is_empty() {
            return true;
        }
        let (x, y) = cr.current_point().unwrap_or((0.0, 0.0));
        let relative = command.is_ascii_lowercase();
        let (ox, oy) = if relative { (x, y) } else { (0.0, 0.0) };
        let wanted = match command.to_ascii_uppercase() {
            'Z' => 0,
            'H' | 'V' => 1,
            'M' | 'L' => 2,
            'C' => 6,
            'A' => 7,
            _ => return false,
        };
        let mut n = [0.0; 7];
        for slot in n.iter_mut().take(wanted) {
            let Some(value) = scanner.number() else { return false };
            *slot = value;
        }
        match command.to_ascii_uppercase() {
            'Z' => {
                cr.close_path();
                // Nothing may follow without a command of its own.
                command = ' ';
            }
            'M' => {
                cr.move_to(ox + n[0], oy + n[1]);
                // Further pairs after a move are lines.
                command = if relative { 'l' } else { 'L' };
            }
            'L' => cr.line_to(ox + n[0], oy + n[1]),
            'H' => cr.line_to(ox + n[0], y),
            'V' => cr.line_to(x, oy + n[0]),
            'C' => cr.curve_to(ox + n[0], oy + n[1], ox + n[2], oy + n[3], ox + n[4], oy + n[5]),
            _ => arc(cr, [n[0], n[1], n[2], n[3], n[4], ox + n[5], oy + n[6]]),
        }
    }
}

/// Builds the outline of one icon; `false` if it could not all be drawn.
fn trace(cr: &cairo::Context, glyph: &str) -> bool {
    use std::f64::consts::{FRAC_PI_2, PI};
    let mut complete = true;
    for element in shapes(glyph).split('<').filter(|e| !e.is_empty()) {
        let get = |key| attribute(element, key).and_then(|v| v.parse::<f64>().ok()).unwrap_or(0.0);
        cr.new_sub_path();
        if element.starts_with("path") {
            complete &= attribute(element, "d").is_some_and(|d| trace_path(cr, d));
        } else if element.starts_with("circle") {
            cr.arc(get("cx"), get("cy"), get("r"), 0.0, 2.0 * PI);
        } else if element.starts_with("rect") {
            let (x, y, w, h, r) = (get("x"), get("y"), get("width"), get("height"), get("rx"));
            cr.arc(x + w - r, y + r, r, -FRAC_PI_2, 0.0);
            cr.arc(x + w - r, y + h - r, r, 0.0, FRAC_PI_2);
            cr.arc(x + r, y + h - r, r, FRAC_PI_2, PI);
            cr.arc(x + r, y + r, r, PI, 3.0 * FRAC_PI_2);
            cr.close_path();
        } else {
            complete = false;
        }
    }
    complete
}

fn render(name: &str, tone: &str, scale: i32) -> Option<cairo::ImageSurface> {
    let size = 16 * scale;
    let surface = cairo::ImageSurface::create(cairo::Format::ARgb32, size, size).ok()?;
    let cr = cairo::Context::new(&surface).ok()?;
    cr.scale(f64::from(size) / 24.0, f64::from(size) / 24.0);
    cr.set_line_width(1.9);
    cr.set_line_cap(cairo::LineCap::Round);
    cr.set_line_join(cairo::LineJoin::Round);
    let hex = u32::from_str_radix(color(tone).trim_start_matches('#'), 16).unwrap_or(0x808080);
    let channel = |shift: u32| f64::from((hex >> shift) & 0xff) / 255.0;
    cr.set_source_rgb(channel(16), channel(8), channel(0));
    trace(&cr, name);
    if name == "star-filled" {
        cr.fill_preserve().ok()?;
    }
    cr.stroke().ok()?;
    drop(cr);
    surface.set_device_scale(f64::from(scale), f64::from(scale));
    Some(surface)
}

/// Points an existing image at an icon. `name` may carry a tone: `star@accent`.
pub fn set(image: &gtk::Image, name: &str) {
    let (glyph, tone) = name.split_once('@').unwrap_or((name, ""));
    image.set_widget_name(&format!("{TAG}{name}"));
    let scale = image.scale_factor().max(1);
    let key = (name.to_string(), DARK.get(), scale);
    let cached = CACHE.with_borrow(|cache| cache.get(&key).cloned());
    let surface = cached.or_else(|| {
        let surface = render(glyph, tone, scale)?;
        CACHE.with_borrow_mut(|cache| cache.insert(key, surface.clone()));
        Some(surface)
    });
    image.set_from_surface(surface.as_deref());
}

pub fn image(name: &str) -> gtk::Image {
    let image = gtk::Image::new();
    set(&image, name);
    image
}

/// Changes the theme that icons are drawn for.
pub fn set_dark(dark: bool) {
    DARK.set(dark);
}

/// Redraws every embedded icon below `widget` after a theme change.
pub fn repaint(widget: &gtk::Widget) {
    if let Some(image) = widget.downcast_ref::<gtk::Image>() {
        let name = image.widget_name();
        if let Some(name) = name.strip_prefix(TAG) {
            set(image, name);
        }
    } else if let Some(container) = widget.downcast_ref::<gtk::Container>() {
        container.forall(repaint);
    }
}

/// A button's image may not be a child until the button is shown.
pub fn repaint_button(button: &gtk::Button) {
    if let Some(image) = button.image() {
        repaint(&image);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_icon_draws_inside_its_grid() {
        let names = [
            "back", "forward", "reload", "close", "plus", "up", "down", "lock", "warning", "info", "search",
            "star", "shield", "download", "upload", "menu", "key", "sound", "muted", "globe", "panel", "folder",
            "history", "bookmark", "settings", "private", "window", "reopen", "print", "save", "code", "reader",
            "camera", "copy", "trash", "moon", "power", "fullscreen", "minimize", "maximize", "file",
        ];
        for name in names {
            let surface = cairo::ImageSurface::create(cairo::Format::ARgb32, 24, 24).unwrap();
            let cr = cairo::Context::new(&surface).unwrap();
            assert!(trace(&cr, name), "{name} uses unsupported path data");
            let (left, top, right, bottom) = cr.path_extents().unwrap();
            assert!(right > left || bottom > top, "{name} is empty");
            assert!(left >= -0.1 && top >= -0.1 && right <= 24.1 && bottom <= 24.1, "{name} leaves the grid");
        }
    }
}
