//! Small pieces every window uses: the style, sizes, icons, thumbnails.

use adw::prelude::*;
use gtk::{gdk, gio, glib};
use serde_json::Value;
use std::path::Path;
use xshare::i18n::tr;
use xshare::i18n::{Text, size as size_text};

const STYLE: &str = include_str!("style.css");

/// Our own symbolic icons (devices, QR code), next to the system's.
const ICONS: &str = "/usr/share/xshare/icons";

pub fn load_style() {
    let css = gtk::CssProvider::new();
    css.load_from_string(STYLE);
    if let Some(display) = gdk::Display::default() {
        gtk::style_context_add_provider_for_display(
            &display,
            &css,
            gtk::STYLE_PROVIDER_PRIORITY_APPLICATION,
        );
        let theme = gtk::IconTheme::for_display(&display);
        theme.add_search_path(ICONS);
        if let Ok(dev) = std::env::var("XSHARE_ICONS") {
            theme.add_search_path(dev);
        }
    }
}

/// "8.4 MB".
pub fn size(bytes: u64) -> String {
    size_text(bytes, &Text::current())
}

/// "1 file", "3 files", "3 photos".
pub fn count(n: usize, what: &str) -> String {
    let (one, many) = match what {
        "photo" => (tr("1 photo"), tr("{n} photos")),
        "folder" => (tr("1 folder"), tr("{n} folders")),
        _ => (tr("1 file"), tr("{n} files")),
    };
    if n == 1 {
        one
    } else {
        many.replace("{n}", &n.to_string())
    }
}

/// The icon of a device, from what it says about itself.
pub fn device_icon(d: &Value) -> &'static str {
    let model = d["deviceModel"].as_str().unwrap_or("").to_lowercase();
    let alias = d["alias"].as_str().unwrap_or("").to_lowercase();
    let laptop = ["macbook", "laptop", "notebook", "thinkpad", "xps"]
        .iter()
        .any(|w| model.contains(w) || alias.contains(w));
    match d["deviceType"].as_str().unwrap_or("desktop") {
        "mobile" if model.contains("ipad") || model.contains("tablet") => "xshare-tablet-symbolic",
        "mobile" => "xshare-phone-symbolic",
        "web" => "xshare-web-symbolic",
        "server" | "headless" => "xshare-server-symbolic",
        _ if laptop => "xshare-laptop-symbolic",
        _ => "xshare-desktop-symbolic",
    }
}

/// What to show under a device's name: its model or system, else its kind.
pub fn device_subtitle(d: &Value) -> String {
    match d["deviceModel"].as_str().filter(|m| !m.is_empty()) {
        Some(m) => m.to_string(),
        None => match d["deviceType"].as_str() {
            Some("mobile") => tr("Phone"),
            Some("web") => tr("Browser"),
            _ => tr("Computer"),
        },
    }
}

/// A circle with a symbolic icon (devices, the incoming request).
pub fn circle_icon(icon: &str, px: i32, class: &str) -> gtk::Box {
    let b = gtk::Box::new(gtk::Orientation::Vertical, 0);
    b.add_css_class("circle");
    b.add_css_class(class);
    b.set_size_request(px, px);
    b.set_halign(gtk::Align::Center);
    b.set_valign(gtk::Align::Center);
    let img = gtk::Image::from_icon_name(icon);
    img.set_pixel_size(px * 4 / 9);
    img.set_vexpand(true);
    img.set_valign(gtk::Align::Center);
    b.append(&img);
    b
}

/// A square thumbnail of a file: the image itself for pictures, else the
/// icon of its type. Loaded off the main loop.
pub fn thumbnail(path: &Path, px: i32) -> gtk::Widget {
    let frame = gtk::Box::new(gtk::Orientation::Vertical, 0);
    frame.add_css_class("thumb");
    frame.set_size_request(px, px);
    frame.set_overflow(gtk::Overflow::Hidden);
    let file = gio::File::for_path(path);
    let icon = gtk::Image::new();
    icon.set_pixel_size(px / 2);
    icon.set_vexpand(true);
    icon.set_valign(gtk::Align::Center);
    let info = file.query_info(
        "standard::content-type,standard::symbolic-icon,thumbnail::path,standard::size",
        gio::FileQueryInfoFlags::NONE,
        gio::Cancellable::NONE,
    );
    let mut image_path = None;
    match &info {
        Ok(info) => {
            if let Some(i) = info.symbolic_icon() {
                icon.set_from_gicon(&i);
            }
            let ct = info
                .content_type()
                .map(|c| c.to_string())
                .unwrap_or_default();
            if let Some(t) = info.attribute_byte_string("thumbnail::path") {
                image_path = Some(std::path::PathBuf::from(t.to_string()));
            } else if ct.starts_with("image/") && info.size() < 30_000_000 {
                image_path = Some(path.to_path_buf());
            }
        }
        Err(_) => icon.set_icon_name(Some("text-x-generic-symbolic")),
    }
    frame.append(&icon);
    if let Some(p) = image_path {
        let frame2 = frame.clone();
        glib::spawn_future_local(async move {
            let size = px * 2;
            let loaded = gio::spawn_blocking(move || square(&p, size)).await;
            if let Ok(Some(texture)) = loaded {
                while let Some(c) = frame2.first_child() {
                    frame2.remove(&c);
                }
                let img = gtk::Image::from_paintable(Some(&texture));
                img.set_pixel_size(px);
                frame2.append(&img);
            }
        });
    }
    frame.upcast()
}

/// The middle square of a picture, scaled to `size` pixels.
#[allow(deprecated)]
fn square(path: &Path, size: i32) -> Option<gdk::Texture> {
    use gtk::gdk_pixbuf::Pixbuf;
    let (_, w, h) = Pixbuf::file_info(path)?;
    let scale = size as f64 / w.min(h).max(1) as f64;
    let (sw, sh) = (
        ((w as f64 * scale).ceil() as i32).max(size),
        ((h as f64 * scale).ceil() as i32).max(size),
    );
    let pix = Pixbuf::from_file_at_scale(path, sw, sh, false).ok()?;
    let crop = pix.new_subpixbuf((sw - size) / 2, (sh - size) / 2, size, size);
    Some(gdk::Texture::for_pixbuf(&crop))
}

/// The icon for a file name we only know by name (incoming, history).
pub fn icon_for_name(name: &str) -> gio::Icon {
    let (ct, _) = gio::content_type_guess(Some(name), None::<&[u8]>);
    gio::content_type_get_symbolic_icon(&ct)
}

/// Show a file in its folder (the file manager), or open a folder.
pub fn show_in_folder(path: &str, parent: Option<&impl IsA<gtk::Window>>) {
    let file = gio::File::for_path(path);
    let launcher = gtk::FileLauncher::new(Some(&file));
    let parent = parent.map(|p| p.clone().upcast::<gtk::Window>());
    launcher.open_containing_folder(parent.as_ref(), gio::Cancellable::NONE, |_| {});
}

pub fn open_uri(uri: &str, parent: Option<&impl IsA<gtk::Window>>) {
    let launcher = gtk::UriLauncher::new(uri);
    let parent = parent.map(|p| p.clone().upcast::<gtk::Window>());
    launcher.launch(parent.as_ref(), gio::Cancellable::NONE, |_| {});
}

/// An error, as a small dialog over a window.
pub fn error(parent: &impl IsA<gtk::Widget>, heading: &str, body: &str) {
    let d = adw::AlertDialog::new(Some(heading), Some(body));
    d.add_response("ok", "OK");
    d.present(Some(parent));
}

/// "spiaggia.jpg and 2 more".
pub fn names_summary(names: &[String], count: usize) -> String {
    let first = names
        .first()
        .map(|n| n.rsplit('/').next().unwrap_or(n).to_string())
        .unwrap_or_default();
    // A folder sent whole: its name.
    if count > 1
        && let Some(top) = names
            .first()
            .and_then(|n| n.split_once('/'))
            .map(|(t, _)| t)
        && names.iter().all(|n| n.starts_with(&format!("{top}/")))
    {
        return top.to_string();
    }
    match count {
        0 | 1 => first,
        2 => tr("{first} and 1 more").replace("{first}", &first.to_string()),
        n => tr("{first} and {n} more")
            .replace("{first}", &first)
            .replace("{n}", &(n - 1).to_string()),
    }
}

pub fn looks_like_link(text: &str) -> bool {
    let t = text.trim();
    !t.contains(char::is_whitespace) && (t.starts_with("https://") || t.starts_with("http://"))
}
