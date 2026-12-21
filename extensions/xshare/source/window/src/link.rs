//! Share via link: a page any browser on the network can open (no app),
//! with a QR code, while this window stays open.

use crate::{dialogs, service, util};
use adw::prelude::*;
use gtk::{gdk, glib};
use serde_json::{Value, json};
use std::path::PathBuf;
use xshare::i18n::tr;

/// The QR code of a text, as a picture (black on white, square modules).
fn qr_texture(text: &str, px: usize) -> Option<gdk::MemoryTexture> {
    let code = qrcode::QrCode::new(text.as_bytes()).ok()?;
    let n = code.width();
    let colors = code.to_colors();
    let scale = (px / n).max(1);
    let side = n * scale;
    let mut data = vec![255u8; side * side];
    for y in 0..n {
        for x in 0..n {
            if colors[y * n + x] == qrcode::Color::Dark {
                for dy in 0..scale {
                    let row = (y * scale + dy) * side;
                    for dx in 0..scale {
                        data[row + x * scale + dx] = 0;
                    }
                }
            }
        }
    }
    Some(gdk::MemoryTexture::new(
        side as i32,
        side as i32,
        gdk::MemoryFormat::G8,
        &glib::Bytes::from_owned(data),
        side,
    ))
}

/// The share-via-link window; without a parent (`xshare-window --link`) it
/// is a window of its own.
pub fn open(app: &adw::Application, parent: Option<&adw::ApplicationWindow>, paths: Vec<PathBuf>) {
    let fail = |heading: &str, body: &str| match parent {
        Some(p) => util::error(p, heading, body),
        None => eprintln!("{heading}: {body}"),
    };
    let mut list = Vec::new();
    for p in &paths {
        if let Err(e) = xshare::client::collect(p, "", &mut list) {
            fail(&tr("Cannot Share"), &e);
            return;
        }
    }
    let total: u64 = list
        .iter()
        .map(|f| f.1.metadata().map(|m| m.len()).unwrap_or(0))
        .sum();
    let names: Vec<String> = list.iter().map(|f| f.0.clone()).collect();
    let files: Vec<std::fs::File> = list.into_iter().map(|f| f.1).collect();
    let (conn, rx) = match service::stream(
        json!({"op": "share", "files": names, "confirm": true}),
        files,
    ) {
        Ok(x) => x,
        Err(e) => {
            fail(&tr("Sharing Is Not Running"), &e);
            return;
        }
    };

    let window = adw::Window::builder()
        .application(app)
        .default_width(500)
        .default_height(660)
        .title(tr("Share via Link"))
        .build();
    if let Some(p) = parent {
        window.set_transient_for(Some(p));
        window.set_modal(true);
    }
    let header = adw::HeaderBar::new();
    header.set_title_widget(Some(&adw::WindowTitle::new(
        &tr("Share via Link"),
        &format!(
            "{} · {}",
            util::count(names.len(), "file"),
            util::size(total)
        ),
    )));

    let body = gtk::Box::new(gtk::Orientation::Vertical, 14);
    body.set_margin_start(24);
    body.set_margin_end(24);
    body.set_margin_bottom(24);
    body.set_margin_top(6);

    let qr_box = gtk::Box::new(gtk::Orientation::Vertical, 0);
    qr_box.add_css_class("qr-box");
    qr_box.set_halign(gtk::Align::Center);
    let qr = gtk::Picture::new();
    qr.set_size_request(196, 196);
    qr.set_can_shrink(false);
    qr_box.append(&qr);
    body.append(&qr_box);

    let hint = gtk::Label::new(Some(&tr(
        "Scan the code or open the link in a browser.\nIt works on any phone or computer on your network, no app needed.",
    )));
    hint.set_justify(gtk::Justification::Center);
    hint.add_css_class("dim-label");
    hint.set_wrap(true);
    body.append(&hint);

    let links = gtk::ListBox::new();
    links.add_css_class("boxed-list");
    links.set_selection_mode(gtk::SelectionMode::None);
    let url_row = adw::ActionRow::new();
    url_row.add_css_class("mono");
    url_row.add_prefix(&gtk::Image::from_icon_name("xshare-link-symbolic"));
    let copy = gtk::Button::with_label(&tr("Copy"));
    copy.set_valign(gtk::Align::Center);
    url_row.add_suffix(&copy);
    links.append(&url_row);
    body.append(&links);

    let opts = gtk::ListBox::new();
    opts.add_css_class("boxed-list");
    opts.set_selection_mode(gtk::SelectionMode::None);
    let confirm = adw::SwitchRow::builder()
        .title(tr("Ask Before Each Download"))
        .active(true)
        .build();
    let pin_row = adw::SwitchRow::builder()
        .title(tr("Protect with a PIN"))
        .subtitle(tr("People who open the link must enter it"))
        .build();
    opts.append(&confirm);
    opts.append(&pin_row);
    body.append(&opts);

    let status = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    let dot = gtk::Label::new(Some("●"));
    dot.add_css_class("status-dot");
    status.append(&dot);
    let status_label = gtk::Label::new(Some(&tr("Waiting for someone to open the link")));
    status_label.set_xalign(0.0);
    status_label.set_wrap(true);
    status.append(&status_label);
    body.append(&status);

    let stop = gtk::Button::with_label(&tr("Stop Sharing"));
    stop.add_css_class("pill");
    stop.add_css_class("stop-button");
    stop.set_halign(gtk::Align::Center);
    stop.set_margin_top(10);
    body.append(&stop);

    let view = adw::ToolbarView::new();
    view.add_top_bar(&header);
    let scroll = gtk::ScrolledWindow::builder()
        .child(&body)
        .hscrollbar_policy(gtk::PolicyType::Never)
        .propagate_natural_height(true)
        .build();
    view.set_content(Some(&scroll));
    window.set_content(Some(&view));

    // The share ends with the window.
    {
        let conn = conn.clone();
        window.connect_close_request(move |_| {
            conn.shutdown();
            glib::Propagation::Proceed
        });
    }
    {
        let window = window.clone();
        stop.connect_clicked(move |_| window.close());
    }
    {
        let conn = conn.clone();
        confirm.connect_active_notify(move |r| {
            let _ = conn.send(&json!({"op": "share-confirm", "value": r.is_active()}));
        });
    }
    {
        let conn = conn.clone();
        let window = window.clone();
        pin_row.connect_active_notify(move |r| {
            if !r.is_active() {
                r.set_subtitle(&tr("People who open the link must enter it"));
                let _ = conn.send(&json!({"op": "share-pin", "value": null}));
                return;
            }
            let (conn, r, window) = (conn.clone(), r.clone(), window.clone());
            glib::spawn_future_local(async move {
                match dialogs::new_pin(&window, None).await {
                    Some(p) => {
                        r.set_subtitle(&format!("PIN {}", dialogs::spaced_pin(&p)));
                        let _ = conn.send(&json!({"op": "share-pin", "value": p}));
                    }
                    None => r.set_active(false),
                }
            });
        });
    }
    {
        let url_row = url_row.clone();
        let window = window.clone();
        copy.connect_clicked(move |b| {
            window.clipboard().set_text(&url_row.title());
            b.set_label(&tr("Copied"));
            let b = b.clone();
            glib::timeout_add_seconds_local_once(2, move || b.set_label(&tr("Copy")));
        });
    }

    let weak = window.downgrade();
    glib::spawn_future_local(async move {
        while let Ok(m) = rx.recv().await {
            let Some(window) = weak.upgrade() else { break };
            if m["ok"] == false {
                util::error(
                    &window,
                    &tr("Cannot Share"),
                    m["error"].as_str().unwrap_or(""),
                );
                continue;
            }
            if let Some(urls) = m["urls"].as_array() {
                let url = best_url(urls);
                url_row.set_title(&url);
                if let Some(t) = qr_texture(&url, 196) {
                    qr.set_paintable(Some(&t));
                }
            }
            if m["event"] == "share" {
                status_label.set_text(&downloads_text(&m));
            }
            if m["state"] == "ended" {
                window.close();
                break;
            }
        }
    });
    window.present();
}

/// The address most likely reachable: a private LAN one first.
fn best_url(urls: &[Value]) -> String {
    let list: Vec<&str> = urls.iter().filter_map(|u| u.as_str()).collect();
    for prefix in ["http://192.168.", "http://10.", "http://172."] {
        if let Some(u) = list.iter().find(|u| u.starts_with(prefix)) {
            return u.to_string();
        }
    }
    list.first().map(|s| s.to_string()).unwrap_or_default()
}

fn downloads_text(m: &Value) -> String {
    let n = m["downloads"].as_u64().unwrap_or(0);
    let who: Vec<&str> = m["visitors"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|v| v.as_str())
        .collect();
    let times = match n {
        0 => tr("Opened, not downloaded yet"),
        1 => tr("Downloaded once"),
        n => tr("Downloaded {n} times").replace("{n}", &n.to_string()),
    };
    if who.is_empty() {
        times
    } else {
        format!("{times} · {}", who.join(", "))
    }
}
