//! An incoming request in detail (a click on its notification): who, what,
//! "trust this device", Decline / Accept. After the answer the window closes
//! and the transfer goes on in the background.

use crate::{service, util};
use adw::prelude::*;
use gtk::glib;
use serde_json::{Value, json};
use xshare::i18n::tr;

pub fn open(app: &adw::Application, id: u64) {
    let window = adw::ApplicationWindow::builder()
        .application(app)
        .default_width(460)
        .default_height(560)
        .title(tr("Incoming"))
        .build();
    let header = adw::HeaderBar::new();
    header.set_title_widget(Some(&adw::WindowTitle::new(&tr("Incoming"), "")));
    let view = adw::ToolbarView::new();
    view.add_top_bar(&header);
    let body = gtk::Box::new(gtk::Orientation::Vertical, 0);
    body.set_margin_start(22);
    body.set_margin_end(22);
    body.set_margin_bottom(22);
    view.set_content(Some(&body));
    window.set_content(Some(&view));
    window.present();

    let window2 = window.clone();
    glib::spawn_future_local(async move {
        let status = service::call(json!({"op": "status"})).await;
        let req = status.ok().and_then(|s| {
            s["requests"]
                .as_array()
                .into_iter()
                .flatten()
                .find(|r| r["id"].as_u64() == Some(id))
                .cloned()
        });
        match req {
            Some(r) => fill(&window2, &body, r),
            None => {
                let page = adw::StatusPage::builder()
                    .icon_name("xshare-share-symbolic")
                    .title(tr("Nothing Waiting"))
                    .description(tr(
                        "This request was already answered, or it ran out of time.",
                    ))
                    .vexpand(true)
                    .build();
                body.append(&page);
            }
        }
    });
}

fn fill(window: &adw::ApplicationWindow, body: &gtk::Box, r: Value) {
    let id = r["id"].as_u64().unwrap_or(0);
    let peer = r["from"].as_str().unwrap_or("?").to_string();
    let files: Vec<Value> = r["files"].as_array().cloned().unwrap_or_default();
    let total: u64 = files.iter().filter_map(|f| f["size"].as_u64()).sum();
    let download = r["download"] == true;

    let icon = if download {
        "xshare-web-symbolic"
    } else {
        util::device_icon(&r)
    };
    let top = util::circle_icon(icon, 64, "device");
    top.set_margin_top(12);
    body.append(&top);
    let name = gtk::Label::new(Some(&peer));
    name.add_css_class("title-2");
    name.set_margin_top(14);
    name.set_wrap(true);
    name.set_justify(gtk::Justification::Center);
    body.append(&name);
    let what = if download {
        tr("Wants to download what you share via link · {size}")
            .replace("{size}", &util::size(total))
    } else {
        tr("Wants to send you {files} · {size}")
            .replace("{files}", &util::count(files.len(), "file"))
            .replace("{size}", &util::size(total))
    };
    let sub = gtk::Label::new(Some(&what));
    sub.add_css_class("dim-label");
    sub.set_margin_top(4);
    sub.set_margin_bottom(18);
    body.append(&sub);

    let list = gtk::ListBox::new();
    list.add_css_class("boxed-list");
    list.set_selection_mode(gtk::SelectionMode::None);
    for f in files.iter().take(50) {
        let n = f["name"].as_str().unwrap_or("");
        let row = adw::ActionRow::builder()
            .title(glib::markup_escape_text(n).as_str())
            .subtitle(util::size(f["size"].as_u64().unwrap_or(0)))
            .build();
        let frame = gtk::Box::new(gtk::Orientation::Vertical, 0);
        frame.add_css_class("thumb");
        frame.set_size_request(40, 40);
        let img = gtk::Image::from_gicon(&util::icon_for_name(n));
        img.set_vexpand(true);
        frame.append(&img);
        frame.set_valign(gtk::Align::Center);
        row.add_prefix(&frame);
        list.append(&row);
    }
    let scroll = gtk::ScrolledWindow::builder()
        .child(&list)
        .vexpand(true)
        .hscrollbar_policy(gtk::PolicyType::Never)
        .propagate_natural_height(true)
        .max_content_height(260)
        .build();
    body.append(&scroll);

    let trust_box = gtk::Box::new(gtk::Orientation::Horizontal, 12);
    trust_box.set_margin_top(14);
    let trust = gtk::Switch::new();
    trust.set_valign(gtk::Align::Center);
    trust_box.append(&trust);
    let tl = gtk::Label::new(Some(&tr("Trust this device (next time, save right away)")));
    tl.set_xalign(0.0);
    tl.set_wrap(true);
    trust_box.append(&tl);
    if !download && r["fingerprint"].as_str().is_some_and(|f| !f.is_empty()) {
        body.append(&trust_box);
    }

    let buttons = gtk::Box::new(gtk::Orientation::Horizontal, 12);
    buttons.set_halign(gtk::Align::Center);
    buttons.set_margin_top(22);
    buttons.set_homogeneous(true);
    let no = gtk::Button::with_label(&tr("Decline"));
    no.add_css_class("pill");
    let yes = gtk::Button::with_label(&tr(if download { "Allow" } else { "Accept" }));
    yes.add_css_class("pill");
    yes.add_css_class("suggested-action");
    buttons.append(&no);
    buttons.append(&yes);
    body.append(&buttons);
    window.set_default_widget(Some(&yes));

    for (button, accept) in [(no, false), (yes, true)] {
        let window = window.clone();
        let trust = trust.clone();
        button.connect_clicked(move |_| {
            let window = window.clone();
            let msg =
                json!({"op": "respond", "id": id, "accept": accept, "trust": trust.is_active()});
            glib::spawn_future_local(async move {
                let _ = service::call(msg).await;
                window.close();
            });
        });
    }
}
