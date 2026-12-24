//! The small questions over the window: a PIN, a device by its address, a
//! trusted device to add, a text or a link.

use crate::{service, util};
use adw::prelude::*;
use gtk::glib;
use serde_json::{Value, json};
use std::cell::RefCell;
use std::rc::Rc;
use xshare::i18n::tr;

fn pin_entry() -> gtk::Entry {
    let e = gtk::Entry::new();
    e.set_input_purpose(gtk::InputPurpose::Pin);
    e.set_max_length(12);
    gtk::prelude::EntryExt::set_alignment(&e, 0.5);
    e.add_css_class("pin-entry");
    e.set_activates_default(true);
    e
}

fn digits_only(e: &gtk::Entry, button_ok: impl Fn(bool) + 'static) {
    e.connect_changed(move |e| {
        let t = e.text().to_string();
        let clean: String = t.chars().filter(|c| c.is_ascii_digit()).collect();
        if clean != t {
            e.set_text(&clean);
            return;
        }
        button_ok((4..=12).contains(&clean.len()));
    });
}

/// "<device> asks for a PIN": the PIN, or None.
pub async fn ask_pin(parent: &impl IsA<gtk::Widget>, device: &str, icon: &str) -> Option<String> {
    let d = adw::AlertDialog::new(
        Some(&tr("{device} Asks for a PIN").replace("{device}", device)),
        Some(&tr(
            "Enter the PIN shown in the Sharing (or LocalSend) settings on that device.",
        )),
    );
    let b = gtk::Box::new(gtk::Orientation::Vertical, 12);
    let top = crate::util::circle_icon(icon, 56, "device");
    b.append(&top);
    let e = pin_entry();
    b.append(&e);
    d.set_extra_child(Some(&b));
    d.add_response("cancel", &tr("Cancel"));
    d.add_response("send", &tr("Send"));
    d.set_response_appearance("send", adw::ResponseAppearance::Suggested);
    d.set_default_response(Some("send"));
    d.set_close_response("cancel");
    d.set_response_enabled("send", false);
    let dd = d.clone();
    digits_only(&e, move |ok| dd.set_response_enabled("send", ok));
    let r = d.choose_future(Some(parent)).await;
    (r == "send").then(|| e.text().to_string())
}

/// A PIN for this device (the preferences, a share via link).
pub async fn new_pin(parent: &impl IsA<gtk::Widget>, current: Option<&str>) -> Option<String> {
    let d = adw::AlertDialog::new(
        Some("PIN"),
        Some("4 to 12 digits. Who sends you something must enter it."),
    );
    let e = pin_entry();
    if let Some(c) = current {
        e.set_text(c);
    } else {
        e.set_text(&random_pin());
    }
    d.set_extra_child(Some(&e));
    d.add_response("cancel", &tr("Cancel"));
    d.add_response("save", &tr("Save"));
    d.set_response_appearance("save", adw::ResponseAppearance::Suggested);
    d.set_default_response(Some("save"));
    d.set_close_response("cancel");
    let dd = d.clone();
    digits_only(&e, move |ok| dd.set_response_enabled("save", ok));
    let r = d.choose_future(Some(parent)).await;
    (r == "save").then(|| e.text().to_string())
}

/// Six random digits.
pub fn random_pin() -> String {
    let mut n = glib::random_int_range(0, 1_000_000);
    if n < 100_000 {
        n += 100_000;
    }
    n.to_string()
}

/// "481207" -> "481 207".
pub fn spaced_pin(p: &str) -> String {
    let mut out = String::new();
    for (i, c) in p.chars().enumerate() {
        if i > 0 && i % 3 == 0 {
            out.push(' ');
        }
        out.push(c);
    }
    out
}

/// A device by its address: ("192.168.1.40:53317", trust it). With
/// `trusting`, the device is to be trusted and no switch is shown.
pub async fn add_device(parent: &impl IsA<gtk::Widget>, trusting: bool) -> Option<(String, bool)> {
    let d = adw::AlertDialog::new(
        Some(&tr("Add Device")),
        Some(&tr(
            "The IP address of the device, as Sharing or LocalSend shows it on that device.",
        )),
    );
    let list = gtk::ListBox::new();
    list.add_css_class("boxed-list");
    list.set_selection_mode(gtk::SelectionMode::None);
    let ip = adw::EntryRow::builder().title("IP Address").build();
    ip.set_input_purpose(gtk::InputPurpose::FreeForm);
    ip.add_css_class("mono");
    let port = adw::EntryRow::builder()
        .title(tr("Port"))
        .text("53317")
        .build();
    port.set_input_purpose(gtk::InputPurpose::Digits);
    port.add_css_class("mono");
    let trust = adw::SwitchRow::builder()
        .title(tr("Trust This Device"))
        .subtitle(tr("What it sends is saved right away"))
        .active(trusting)
        .build();
    list.append(&ip);
    list.append(&port);
    if !trusting {
        list.append(&trust);
    }
    d.set_extra_child(Some(&list));
    d.add_response("cancel", &tr("Cancel"));
    d.add_response("add", &tr("Add"));
    d.set_response_appearance("add", adw::ResponseAppearance::Suggested);
    d.set_default_response(Some("add"));
    d.set_close_response("cancel");
    d.set_response_enabled("add", false);
    let check = {
        let (d, ip, port) = (d.clone(), ip.clone(), port.clone());
        move || {
            let ok = ip.text().trim().parse::<std::net::IpAddr>().is_ok()
                && port.text().trim().parse::<u16>().is_ok_and(|p| p > 0);
            d.set_response_enabled("add", ok);
        }
    };
    let c1 = check.clone();
    ip.connect_changed(move |_| c1());
    port.connect_changed(move |_| check());
    let r = d.choose_future(Some(parent)).await;
    if r != "add" {
        return None;
    }
    let addr: std::net::IpAddr = ip.text().trim().parse().ok()?;
    let p: u16 = port.text().trim().parse().ok()?;
    Some((
        std::net::SocketAddr::new(addr, p).to_string(),
        trust.is_active(),
    ))
}

/// A device to trust: one of the devices nearby (looked for while the
/// dialog is open), or one by its address. What `trust-add` takes: a
/// fingerprint, or an address.
pub async fn pick_trusted(parent: &impl IsA<gtk::Widget>, trusted: &[String]) -> Option<String> {
    let d = adw::AlertDialog::new(
        Some(&tr("Add a Trusted Device")),
        Some(&tr(
            "What a trusted device sends is saved right away, without a question. Trust only your own devices.",
        )),
    );
    let list = gtk::ListBox::new();
    list.add_css_class("boxed-list");
    list.set_selection_mode(gtk::SelectionMode::None);
    let looking = adw::ActionRow::builder()
        .title(tr("Looking for devices nearby…"))
        .build();
    let spinner = gtk::Spinner::new();
    spinner.start();
    looking.add_prefix(&spinner);
    list.append(&looking);
    let by_address = adw::ActionRow::builder()
        .title(tr("By IP Address…"))
        .activatable(true)
        .build();
    by_address.add_prefix(&gtk::Image::from_icon_name("network-wired-symbolic"));
    by_address.add_suffix(&gtk::Image::from_icon_name("go-next-symbolic"));
    list.append(&by_address);
    let scroll = gtk::ScrolledWindow::builder()
        .child(&list)
        .hscrollbar_policy(gtk::PolicyType::Never)
        .propagate_natural_height(true)
        .max_content_height(320)
        .min_content_width(340)
        .build();
    d.set_extra_child(Some(&scroll));
    d.add_response("cancel", &tr("Cancel"));
    d.set_close_response("cancel");

    // The pick: Some(fingerprint), or Some("") for "by address".
    let picked: Rc<RefCell<Option<String>>> = Rc::new(RefCell::new(None));
    {
        let (d, picked) = (d.clone(), picked.clone());
        by_address.connect_activated(move |_| {
            *picked.borrow_mut() = Some(String::new());
            d.close();
        });
    }
    // Look for devices while the dialog is open; each one once.
    {
        let weak = d.downgrade();
        let (list, looking, picked) = (list.clone(), looking.clone(), picked.clone());
        let trusted: Vec<String> = trusted.iter().map(|f| f.to_uppercase()).collect();
        glib::spawn_future_local(async move {
            let mut shown: Vec<String> = Vec::new();
            let mut wait = 1500;
            loop {
                let r = service::call(json!({"op": "scan", "ms": wait})).await;
                let Some(d) = weak.upgrade() else { break };
                if picked.borrow().is_some() || !d.is_mapped() {
                    break;
                }
                let devices: Vec<Value> = r
                    .ok()
                    .and_then(|v| v["devices"].as_array().cloned())
                    .unwrap_or_default();
                for dev in devices {
                    let Some(fp) = dev["fingerprint"].as_str().filter(|f| !f.is_empty()) else {
                        continue;
                    };
                    let fp = fp.to_string();
                    if shown.contains(&fp) {
                        continue;
                    }
                    shown.push(fp.clone());
                    let row = adw::ActionRow::builder()
                        .title(
                            glib::markup_escape_text(dev["alias"].as_str().unwrap_or("?")).as_str(),
                        )
                        .subtitle(glib::markup_escape_text(&util::device_subtitle(&dev)).as_str())
                        .build();
                    row.add_prefix(&gtk::Image::from_icon_name(util::device_icon(&dev)));
                    if trusted.contains(&fp.to_uppercase()) {
                        row.set_subtitle(&tr("Already trusted"));
                        row.set_sensitive(false);
                    } else {
                        row.set_activatable(true);
                        let (d, picked) = (d.clone(), picked.clone());
                        row.connect_activated(move |_| {
                            *picked.borrow_mut() = Some(fp.clone());
                            d.close();
                        });
                    }
                    list.insert(&row, looking.index());
                }
                looking.set_title(&if shown.is_empty() {
                    tr("Looking for devices nearby…")
                } else {
                    tr("Looking for more…")
                });
                wait = 3000;
            }
        });
    }
    d.choose_future(Some(parent)).await;
    let pick = picked.borrow_mut().take()?;
    if pick.is_empty() {
        return add_device(parent, true).await.map(|(address, _)| address);
    }
    Some(pick)
}

/// A text or a link to send.
pub async fn text(parent: &impl IsA<gtk::Widget>) -> Option<String> {
    let d = adw::AlertDialog::new(Some(&tr("Text or Link")), None);
    let view = gtk::TextView::new();
    view.set_wrap_mode(gtk::WrapMode::WordChar);
    view.set_top_margin(10);
    view.set_bottom_margin(10);
    view.set_left_margin(10);
    view.set_right_margin(10);
    view.add_css_class("card");
    let scroll = gtk::ScrolledWindow::builder()
        .child(&view)
        .min_content_height(120)
        .min_content_width(360)
        .build();
    d.set_extra_child(Some(&scroll));
    d.add_response("cancel", &tr("Cancel"));
    d.add_response("add", &tr("Add"));
    d.set_response_appearance("add", adw::ResponseAppearance::Suggested);
    d.set_close_response("cancel");
    d.set_response_enabled("add", false);
    let dd = d.clone();
    view.buffer()
        .connect_changed(move |b| dd.set_response_enabled("add", b.char_count() > 0));
    view.grab_focus();
    let r = d.choose_future(Some(parent)).await;
    if r != "add" {
        return None;
    }
    let b = view.buffer();
    Some(b.text(&b.start_iter(), &b.end_iter(), false).to_string())
}
