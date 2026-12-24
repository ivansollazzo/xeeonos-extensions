//! The preferences: this device (name, folder, who can send), security
//! (PIN), trusted devices, advanced (port, search address by address).

use crate::{dialogs, service, util};
use adw::prelude::*;
use gtk::{gio, glib};
use serde_json::{Value, json};
use std::cell::RefCell;
use std::rc::Rc;
use xshare::i18n::tr;

pub fn open(app: &adw::Application, parent: Option<&gtk::Window>) {
    let dialog = adw::PreferencesDialog::new();
    dialog.set_title(&tr("Preferences"));
    dialog.set_search_enabled(false);
    dialog.set_content_width(600);
    dialog.set_content_height(720);
    // On its own (quick settings), the program lives as long as the dialog.
    let hold = Rc::new(RefCell::new(Some(app.hold())));
    dialog.connect_closed(move |_| {
        hold.borrow_mut().take();
    });
    dialog.present(parent);
    let d = dialog.clone();
    glib::spawn_future_local(async move {
        match service::call(json!({"op": "status"})).await {
            Ok(s) => fill(&d, s),
            Err(e) => util::error(&d, &tr("Sharing Is Not Running"), &e),
        }
    });
}

fn change(msg: Value, widget: &impl IsA<gtk::Widget>) {
    let w = widget.clone().upcast::<gtk::Widget>();
    glib::spawn_future_local(async move {
        if let Err(e) = service::call(msg).await {
            util::error(&w, &tr("Cannot Change It"), &e);
        }
    });
}

fn fill(dialog: &adw::PreferencesDialog, s: Value) {
    let page = adw::PreferencesPage::new();

    // This device.
    let device = adw::PreferencesGroup::builder()
        .title(tr("This Device"))
        .build();
    let name = adw::EntryRow::builder()
        .title(tr("Name"))
        .text(s["alias"].as_str().unwrap_or(""))
        .show_apply_button(true)
        .build();
    {
        let d = dialog.clone();
        name.connect_apply(move |r| {
            change(json!({"op": "alias", "value": r.text().to_string()}), &d)
        });
    }
    device.add(&name);
    let folder_row = adw::ActionRow::builder()
        .title(tr("Save Received Files In"))
        .build();
    let folder_button = gtk::Button::new();
    folder_button.add_css_class("flat");
    folder_button.set_valign(gtk::Align::Center);
    let fb = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    fb.append(&gtk::Image::from_icon_name("folder-symbolic"));
    let folder_label = gtk::Label::new(None);
    folder_label.add_css_class("heading");
    fb.append(&folder_label);
    folder_button.set_child(Some(&fb));
    let show = |label: &gtk::Label| {
        let f = xshare::user::folder();
        label.set_text(
            &f.file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| f.to_string_lossy().into_owned()),
        );
    };
    show(&folder_label);
    {
        let d = dialog.clone();
        let label = folder_label.clone();
        folder_button.connect_clicked(move |_| {
            let chooser = gtk::FileDialog::builder()
                .title(tr("Save Received Files In"))
                .initial_folder(&gio::File::for_path(xshare::user::folder()))
                .build();
            let parent = d.root().and_downcast::<gtk::Window>();
            let (d, label) = (d.clone(), label.clone());
            chooser.select_folder(parent.as_ref(), gio::Cancellable::NONE, move |r| {
                if let Ok(f) = r
                    && let Some(p) = f.path()
                {
                    match xshare::user::set_folder(&p) {
                        Ok(()) => show(&label),
                        Err(e) => util::error(&d, &tr("Cannot Save It"), &e.to_string()),
                    }
                }
            });
        });
    }
    folder_row.add_suffix(&folder_button);
    folder_row.set_activatable_widget(Some(&folder_button));
    device.add(&folder_row);
    let who = adw::ComboRow::builder()
        .title(tr("Who Can Send You Files"))
        .model(&gtk::StringList::new(&[
            &tr("No One"),
            &tr("Everyone for 10 Minutes"),
            &tr("Everyone on This Network"),
        ]))
        .build();
    who.set_selected(match s["visibility"].as_str() {
        Some("off") => 0,
        Some("temporary") => 1,
        _ => 2,
    });
    {
        let d = dialog.clone();
        who.connect_selected_notify(move |r| {
            let v = ["off", "temporary", "everyone"][r.selected().min(2) as usize];
            change(json!({"op": "visibility", "value": v}), &d);
        });
    }
    device.add(&who);
    page.add(&device);

    // Security.
    let security = adw::PreferencesGroup::builder()
        .title(tr("Security"))
        .build();
    let pin_on = adw::SwitchRow::builder()
        .title(tr("Ask for a PIN to Receive"))
        .subtitle(tr("Who sends you something must enter it"))
        .active(s["pin"] == true)
        .build();
    let pin_row = adw::ActionRow::builder().title("PIN").build();
    let pin_label = gtk::Label::new(Some(&dialogs::spaced_pin(
        s["pinValue"].as_str().unwrap_or(""),
    )));
    pin_label.add_css_class("mono");
    pin_label.add_css_class("title-4");
    pin_row.add_suffix(&pin_label);
    let pin_change = gtk::Button::with_label(&tr("Change"));
    pin_change.set_valign(gtk::Align::Center);
    pin_row.add_suffix(&pin_change);
    pin_row.set_visible(s["pin"] == true);
    let current = Rc::new(RefCell::new(s["pinValue"].as_str().map(String::from)));
    let set_pin = {
        let (d, label, row, current, switch) = (
            dialog.clone(),
            pin_label.clone(),
            pin_row.clone(),
            current.clone(),
            pin_on.clone(),
        );
        move || {
            let (d, label, row, current, switch) = (
                d.clone(),
                label.clone(),
                row.clone(),
                current.clone(),
                switch.clone(),
            );
            glib::spawn_future_local(async move {
                let old = current.borrow().clone();
                match dialogs::new_pin(&d, old.as_deref()).await {
                    Some(p) => {
                        if service::call(json!({"op": "pin", "value": p}))
                            .await
                            .is_ok()
                        {
                            label.set_text(&dialogs::spaced_pin(&p));
                            *current.borrow_mut() = Some(p);
                            row.set_visible(true);
                        }
                    }
                    None if old.is_none() => switch.set_active(false),
                    None => {}
                }
            });
        }
    };
    {
        let set_pin = set_pin.clone();
        pin_change.connect_clicked(move |_| set_pin());
    }
    {
        let (d, row, current) = (dialog.clone(), pin_row.clone(), current.clone());
        pin_on.connect_active_notify(move |r| {
            if r.is_active() {
                if current.borrow().is_none() {
                    set_pin();
                } else {
                    row.set_visible(true);
                    let p = current.borrow().clone();
                    change(json!({"op": "pin", "value": p}), &d);
                }
            } else {
                row.set_visible(false);
                *current.borrow_mut() = None;
                change(json!({"op": "pin", "value": null}), &d);
            }
        });
    }
    security.add(&pin_on);
    security.add(&pin_row);
    page.add(&security);

    // Trusted devices: what they send is saved right away.
    let trusted = adw::PreferencesGroup::builder()
        .title(tr("Trusted Devices"))
        .description(tr(
            "What they send is saved right away in the folder above, without a question or PIN.",
        ))
        .build();
    let add = gtk::Button::builder()
        .icon_name("list-add-symbolic")
        .tooltip_text(tr("Add a Trusted Device"))
        .valign(gtk::Align::Center)
        .build();
    add.add_css_class("flat");
    trusted.set_header_suffix(Some(&add));
    let rows: Rc<RefCell<Vec<gtk::Widget>>> = Rc::default();
    let list: Rc<RefCell<Vec<Value>>> = Rc::new(RefCell::new(
        s["trusted"].as_array().cloned().unwrap_or_default(),
    ));
    show_trusted(dialog, &trusted, &rows, &list);
    {
        let (d, g, rows, list) = (dialog.clone(), trusted.clone(), rows.clone(), list.clone());
        add.connect_clicked(move |_| {
            let (d, g, rows, list) = (d.clone(), g.clone(), rows.clone(), list.clone());
            glib::spawn_future_local(async move {
                let known: Vec<String> = list
                    .borrow()
                    .iter()
                    .filter_map(|f| f["fingerprint"].as_str().map(String::from))
                    .collect();
                let Some(value) = dialogs::pick_trusted(&d, &known).await else {
                    return;
                };
                if let Err(e) = service::call(json!({"op": "trust-add", "value": value})).await {
                    util::error(&d, &tr("Cannot Add the Device"), &e);
                    return;
                }
                if let Ok(s) = service::call(json!({"op": "status"})).await {
                    *list.borrow_mut() = s["trusted"].as_array().cloned().unwrap_or_default();
                    show_trusted(&d, &g, &rows, &list);
                }
            });
        });
    }
    page.add(&trusted);

    // Advanced.
    let advanced = adw::PreferencesGroup::builder()
        .title(tr("Advanced"))
        .build();
    let port = adw::ActionRow::builder().title(tr("Port")).build();
    let port_label = gtk::Label::new(Some(&s["port"].to_string()));
    port_label.add_css_class("heading");
    port.add_suffix(&port_label);
    advanced.add(&port);
    let subnet = adw::SwitchRow::builder()
        .title(tr("Also Search Address by Address"))
        .subtitle(tr("If the network blocks automatic discovery"))
        .active(s["scanSubnet"] == true)
        .build();
    {
        let d = dialog.clone();
        subnet.connect_active_notify(move |r| {
            change(json!({"op": "scan-subnet", "value": r.is_active()}), &d)
        });
    }
    advanced.add(&subnet);
    page.add(&advanced);

    dialog.add(&page);
}

/// The rows of the trusted devices (again after a change).
fn show_trusted(
    dialog: &adw::PreferencesDialog,
    group: &adw::PreferencesGroup,
    rows: &Rc<RefCell<Vec<gtk::Widget>>>,
    list: &Rc<RefCell<Vec<Value>>>,
) {
    for r in rows.borrow_mut().drain(..) {
        group.remove(&r);
    }
    if list.borrow().is_empty() {
        let none = adw::ActionRow::builder()
            .title(tr("No trusted devices yet"))
            .subtitle(tr(
                "Add one with +, or accept a request with \u{201c}Trust this device\u{201d}",
            ))
            .build();
        none.add_css_class("dim-label");
        group.add(&none);
        rows.borrow_mut().push(none.upcast());
    }
    for f in list.borrow().iter() {
        let alias = f["alias"].as_str().unwrap_or("?").to_string();
        let row = adw::ActionRow::builder()
            .title(glib::markup_escape_text(&alias).as_str())
            .build();
        if let Some(a) = f["address"].as_str() {
            row.set_subtitle(
                &tr("{address}, added by hand").replace("{address}", a.trim_end_matches(":53317")),
            );
        }
        row.add_prefix(&gtk::Image::from_icon_name("xshare-desktop-symbolic"));
        let remove = gtk::Button::with_label(&tr("Remove"));
        remove.set_valign(gtk::Align::Center);
        let fp = f["fingerprint"].as_str().unwrap_or("").to_string();
        let (d, g, r, l) = (dialog.clone(), group.clone(), rows.clone(), list.clone());
        remove.connect_clicked(move |_| {
            change(json!({"op": "trust-remove", "value": fp}), &d);
            l.borrow_mut()
                .retain(|f| f["fingerprint"].as_str() != Some(fp.as_str()));
            show_trusted(&d, &g, &r, &l);
        });
        row.add_suffix(&remove);
        group.add(&row);
        rows.borrow_mut().push(row.upcast());
    }
}
