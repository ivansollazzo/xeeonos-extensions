//! The history: what was received and sent, newest first, by day; a button
//! to show received files in their folder or to copy a text. Also the
//! window of one text or link received.

use crate::{service, util};
use adw::prelude::*;
use gtk::glib;
use serde_json::{Value, json};

/// A window: on its own (from a notification), or over another one.
fn new_window(
    app: &adw::Application,
    parent: Option<&gtk::Window>,
    title: &str,
    w: i32,
    h: i32,
) -> gtk::Window {
    match parent {
        Some(p) => adw::Window::builder()
            .transient_for(p)
            .modal(true)
            .default_width(w)
            .default_height(h)
            .title(title)
            .build()
            .upcast(),
        None => adw::ApplicationWindow::builder()
            .application(app)
            .default_width(w)
            .default_height(h)
            .title(title)
            .build()
            .upcast(),
    }
}

fn set_content(window: &gtk::Window, content: &impl IsA<gtk::Widget>) {
    if let Some(w) = window.downcast_ref::<adw::Window>() {
        w.set_content(Some(content));
    } else if let Some(w) = window.downcast_ref::<adw::ApplicationWindow>() {
        w.set_content(Some(content));
    }
}

fn day_name(time: i64) -> String {
    let Ok(t) = glib::DateTime::from_unix_local(time) else {
        return String::new();
    };
    let Ok(now) = glib::DateTime::now_local() else {
        return String::new();
    };
    let day = |d: &glib::DateTime| (d.year(), d.day_of_year());
    if day(&t) == day(&now) {
        return "Today".into();
    }
    if let Ok(y) = now.add_days(-1)
        && day(&t) == day(&y)
    {
        return "Yesterday".into();
    }
    t.format("%A %-d %B")
        .map(|s| s.to_string())
        .unwrap_or_default()
}

fn clock(time: i64) -> String {
    glib::DateTime::from_unix_local(time)
        .ok()
        .and_then(|t| t.format("%H:%M").ok())
        .map(|s| s.to_string())
        .unwrap_or_default()
}

fn row(e: &Value, window: &gtk::Window) -> adw::ActionRow {
    let state = e["state"].as_str().unwrap_or("");
    let peer = e["peer"].as_str().unwrap_or("?");
    let names: Vec<String> = e["names"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|n| n.as_str().map(String::from))
        .collect();
    let count = e["count"].as_u64().unwrap_or(names.len() as u64) as usize;
    let text = e["text"].as_str();
    let title = match text {
        Some(t) => t.trim().chars().take(80).collect(),
        None => util::names_summary(&names, count),
    };
    let incoming = e["direction"] == "in";
    let what = match (state, incoming) {
        ("received", _) => format!("Received from {peer}"),
        ("text", true) => format!("Received from {peer}"),
        ("refused", true) => format!("Declined · from {peer}"),
        ("sent", false) => format!("Sent to {peer}"),
        ("refused", false) => format!("Declined by {peer}"),
        ("cancelled", _) => format!("Cancelled · {peer}"),
        ("busy", _) => format!("{peer} was busy"),
        (_, true) => format!("Failed · from {peer}"),
        (_, false) => format!("Failed · to {peer}"),
    };
    let mut subtitle = format!("{what} · {}", clock(e["time"].as_i64().unwrap_or(0)));
    if text.is_none() {
        subtitle.push_str(&format!(
            " · {}",
            util::size(e["size"].as_u64().unwrap_or(0))
        ));
    }
    let r = adw::ActionRow::builder()
        .title(glib::markup_escape_text(&title).as_str())
        .subtitle(glib::markup_escape_text(&subtitle).as_str())
        .title_lines(1)
        .build();
    // The picture: the file itself when it is here, else its kind.
    let paths: Vec<String> = e["paths"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|p| p.as_str().map(String::from))
        .collect();
    let prefix: gtk::Widget = match (text, paths.first()) {
        (Some(t), _) => {
            let f = gtk::Box::new(gtk::Orientation::Vertical, 0);
            f.add_css_class("thumb");
            f.set_size_request(40, 40);
            let icon = if util::looks_like_link(t) {
                "xshare-link-symbolic"
            } else {
                "xshare-text-symbolic"
            };
            let img = gtk::Image::from_icon_name(icon);
            img.set_vexpand(true);
            f.append(&img);
            f.upcast()
        }
        (None, Some(p))
            if std::path::Path::new(p).exists()
                && count > 0
                && !names.iter().all(|n| n.contains('/')) =>
        {
            util::thumbnail(std::path::Path::new(p), 40)
        }
        (None, _) => {
            let f = gtk::Box::new(gtk::Orientation::Vertical, 0);
            f.add_css_class("thumb");
            f.set_size_request(40, 40);
            let folder = count > 1 && names.iter().all(|n| n.contains('/'));
            let img = if folder {
                gtk::Image::from_icon_name("folder-symbolic")
            } else {
                gtk::Image::from_gicon(&util::icon_for_name(
                    names.first().map(String::as_str).unwrap_or(""),
                ))
            };
            img.set_vexpand(true);
            f.append(&img);
            f.upcast()
        }
    };
    prefix.set_valign(gtk::Align::Center);
    r.add_prefix(&prefix);
    if state == "refused" || state == "failed" || state == "cancelled" {
        r.add_css_class("dim-label");
    }
    // Its button: copy a text; show files in their folder.
    if let Some(t) = text {
        let b = gtk::Button::from_icon_name("edit-copy-symbolic");
        b.set_tooltip_text(Some("Copy"));
        b.set_valign(gtk::Align::Center);
        b.add_css_class("flat");
        let (t, w) = (t.to_string(), window.clone());
        b.connect_clicked(move |b| {
            w.clipboard().set_text(&t);
            b.set_icon_name("object-select-symbolic");
        });
        r.add_suffix(&b);
    } else if let Some(p) = paths.first().filter(|p| std::path::Path::new(p).exists()) {
        let b = gtk::Button::from_icon_name("folder-open-symbolic");
        b.set_tooltip_text(Some("Show in Folder"));
        b.set_valign(gtk::Align::Center);
        b.add_css_class("flat");
        let (p, w) = (p.clone(), window.clone());
        b.connect_clicked(move |_| util::show_in_folder(&p, Some(&w)));
        r.add_suffix(&b);
    }
    r
}

pub fn open(app: &adw::Application, parent: Option<&gtk::Window>) {
    let window = new_window(app, parent, "History", 600, 640);
    let header = adw::HeaderBar::new();
    let clear = gtk::Button::with_label("Clear");
    clear.add_css_class("stop-button");
    clear.add_css_class("flat");
    header.pack_start(&clear);
    let view = adw::ToolbarView::new();
    view.add_top_bar(&header);
    let page = adw::PreferencesPage::new();
    view.set_content(Some(&page));
    set_content(&window, &view);
    window.present();

    let fill = {
        let (window, page, view) = (window.clone(), page.clone(), view.clone());
        move |entries: Vec<Value>| {
            if entries.is_empty() {
                let empty = adw::StatusPage::builder()
                    .icon_name("document-open-recent-symbolic")
                    .title("No History Yet")
                    .description("What you send and receive will be listed here.")
                    .build();
                view.set_content(Some(&empty));
                return;
            }
            let mut current: Option<(String, adw::PreferencesGroup)> = None;
            for e in &entries {
                let day = day_name(e["time"].as_i64().unwrap_or(0));
                if current.as_ref().is_none_or(|(d, _)| *d != day) {
                    let g = adw::PreferencesGroup::builder().title(&day).build();
                    page.add(&g);
                    current = Some((day, g));
                }
                if let Some((_, g)) = &current {
                    g.add(&row(e, &window));
                }
            }
        }
    };
    {
        let fill = fill.clone();
        glib::spawn_future_local(async move {
            if let Ok(v) = service::call(json!({"op": "history"})).await {
                fill(v["entries"].as_array().cloned().unwrap_or_default());
            }
        });
    }
    {
        let window = window.clone();
        clear.connect_clicked(move |_| {
            let fill = fill.clone();
            let window = window.clone();
            glib::spawn_future_local(async move {
                let d = adw::AlertDialog::new(
                    Some("Clear the History?"),
                    Some("The files stay where they are; only this list is cleared."),
                );
                d.add_response("cancel", "Cancel");
                d.add_response("clear", "Clear");
                d.set_response_appearance("clear", adw::ResponseAppearance::Destructive);
                d.set_close_response("cancel");
                if d.choose_future(Some(&window)).await == "clear"
                    && service::call(json!({"op": "history-clear"})).await.is_ok()
                {
                    fill(vec![]);
                }
            });
        });
    }
}

/// One text or link received: the whole text, Copy, Open in Browser.
pub fn open_text(app: &adw::Application, id: u64) {
    let window = new_window(app, None, "Text", 520, 420);
    let header = adw::HeaderBar::new();
    let title = adw::WindowTitle::new("Text", "");
    header.set_title_widget(Some(&title));
    let view = adw::ToolbarView::new();
    view.add_top_bar(&header);
    let body = gtk::Box::new(gtk::Orientation::Vertical, 14);
    body.set_margin_start(20);
    body.set_margin_end(20);
    body.set_margin_bottom(20);
    let text_view = gtk::TextView::new();
    text_view.set_editable(false);
    text_view.set_wrap_mode(gtk::WrapMode::WordChar);
    text_view.set_top_margin(12);
    text_view.set_bottom_margin(12);
    text_view.set_left_margin(12);
    text_view.set_right_margin(12);
    text_view.add_css_class("card");
    let scroll = gtk::ScrolledWindow::builder()
        .child(&text_view)
        .vexpand(true)
        .build();
    body.append(&scroll);
    let buttons = gtk::Box::new(gtk::Orientation::Horizontal, 12);
    buttons.set_halign(gtk::Align::Center);
    buttons.set_homogeneous(true);
    let copy = gtk::Button::with_label("Copy");
    copy.add_css_class("pill");
    let open = gtk::Button::with_label("Open in Browser");
    open.add_css_class("pill");
    open.add_css_class("suggested-action");
    buttons.append(&copy);
    buttons.append(&open);
    body.append(&buttons);
    view.set_content(Some(&body));
    set_content(&window, &view);
    window.present();

    let w = window.clone();
    glib::spawn_future_local(async move {
        let entry = service::call(json!({"op": "history"}))
            .await
            .ok()
            .and_then(|v| {
                v["entries"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .find(|e| e["id"].as_u64() == Some(id))
                    .cloned()
            });
        let Some(e) = entry else {
            text_view
                .buffer()
                .set_text("This text is no longer in the history.");
            copy.set_sensitive(false);
            open.set_visible(false);
            return;
        };
        let text = e["text"].as_str().unwrap_or("").to_string();
        let link = util::looks_like_link(&text);
        title.set_title(if link { "Link" } else { "Text" });
        title.set_subtitle(&format!("From {}", e["peer"].as_str().unwrap_or("?")));
        text_view.buffer().set_text(&text);
        open.set_visible(link);
        if !link {
            copy.add_css_class("suggested-action");
        }
        {
            let (w, text) = (w.clone(), text.clone());
            copy.connect_clicked(move |b| {
                w.clipboard().set_text(&text);
                b.set_label("Copied");
            });
        }
        let t = text.trim().to_string();
        open.connect_clicked(move |_| util::open_uri(&t, Some(&w)));
    });
}
