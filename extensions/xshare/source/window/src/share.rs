//! The "Share" window: what is shared (files, folders, a text or link), the
//! devices nearby; a click on a device sends, the window closes and the
//! transfer goes on in the background with its notification.

use crate::devices::Grid;
use crate::service;
use crate::{dialogs, util};
use adw::prelude::*;
use gtk::{gdk, gio, glib};
use serde_json::{Value, json};
use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::Duration;
use xshare::i18n::tr;

#[derive(Clone, Debug, PartialEq)]
pub enum What {
    Nothing,
    Files(Vec<PathBuf>),
    Text(String),
}

struct Ui {
    window: adw::ApplicationWindow,
    title: adw::WindowTitle,
    thumbs: gtk::Box,
    name: gtk::Label,
    hint: gtk::Label,
    toasts: adw::ToastOverlay,
    grid: Grid,
    link_button: gtk::Button,
    what: RefCell<What>,
    busy: RefCell<bool>,
}

fn is_image(p: &std::path::Path) -> bool {
    let (ct, _) = gio::content_type_guess(Some(p), None::<&[u8]>);
    ct.starts_with("image/")
}

/// "3 photos · 8.4 MB", "2 files · 1 folder", "Link".
fn summary(what: &What) -> (String, String, String) {
    match what {
        What::Nothing => (
            tr("Share"),
            tr("Nothing chosen yet"),
            tr("Add files, a folder or a text with +, or drag them here"),
        ),
        What::Text(t) => {
            let link = util::looks_like_link(t);
            let kind = if link { &tr("Link") } else { &tr("Text") };
            let shown: String = t.trim().chars().take(120).collect();
            (tr("Share"), kind.into(), shown)
        }
        What::Files(paths) => {
            let mut size = 0u64;
            let mut folders = 0;
            for p in paths {
                if p.is_dir() {
                    folders += 1;
                    size += dir_size(p);
                } else {
                    size += std::fs::metadata(p).map(|m| m.len()).unwrap_or(0);
                }
            }
            let files = paths.len() - folders;
            let kind = if folders == 0 && paths.iter().all(|p| is_image(p)) {
                util::count(files, "photo")
            } else if folders == 0 {
                util::count(files, "file")
            } else if files == 0 {
                util::count(folders, "folder")
            } else {
                format!(
                    "{} · {}",
                    util::count(files, "file"),
                    util::count(folders, "folder")
                )
            };
            let names: Vec<String> = paths
                .iter()
                .map(|p| {
                    p.file_name()
                        .map(|n| n.to_string_lossy().into_owned())
                        .unwrap_or_default()
                })
                .collect();
            let mut joined = names.join(", ");
            if joined.chars().count() > 60 {
                joined = util::names_summary(&names, names.len());
            }
            (
                tr("Share"),
                format!("{kind} · {}", util::size(size)),
                joined,
            )
        }
    }
}

fn dir_size(p: &std::path::Path) -> u64 {
    let mut total = 0;
    if let Ok(rd) = std::fs::read_dir(p) {
        for e in rd.flatten() {
            let path = e.path();
            match e.file_type() {
                Ok(t) if t.is_dir() => total += dir_size(&path),
                Ok(t) if t.is_file() => total += e.metadata().map(|m| m.len()).unwrap_or(0),
                _ => {}
            }
        }
    }
    total
}

impl Ui {
    fn refresh(&self) {
        let what = self.what.borrow().clone();
        let (_, sub, detail) = summary(&what);
        self.title.set_subtitle(&sub);
        while let Some(c) = self.thumbs.first_child() {
            self.thumbs.remove(&c);
        }
        match &what {
            What::Nothing => {
                let b = util::circle_icon("xshare-share-symbolic", 64, "device");
                self.thumbs.append(&b);
                self.name.set_text(&tr("Nothing chosen yet"));
                self.hint.set_text(&detail);
                self.hint.remove_css_class("mono");
            }
            What::Text(t) => {
                let icon = if util::looks_like_link(t) {
                    "xshare-link-symbolic"
                } else {
                    "xshare-text-symbolic"
                };
                let f = gtk::Box::new(gtk::Orientation::Vertical, 0);
                f.add_css_class("thumb");
                f.set_size_request(64, 64);
                let img = gtk::Image::from_icon_name(icon);
                img.set_pixel_size(28);
                img.set_vexpand(true);
                f.append(&img);
                self.thumbs.append(&f);
                self.name.set_text(&sub);
                self.hint.set_text(&detail);
                self.hint.add_css_class("mono");
            }
            What::Files(paths) => {
                for p in paths.iter().take(3) {
                    self.thumbs.append(&util::thumbnail(p, 64));
                }
                self.name.set_text(&detail);
                self.hint.set_text(&tr("Drag more files here to add them"));
                self.hint.remove_css_class("mono");
            }
        }
        self.link_button
            .set_sensitive(matches!(what, What::Files(_)));
        self.grid.set_sensitive(what != What::Nothing);
    }

    fn add_paths(&self, new: Vec<PathBuf>) {
        if new.is_empty() {
            return;
        }
        let mut what = self.what.borrow_mut();
        let mut list = match &*what {
            What::Files(l) => l.clone(),
            _ => Vec::new(),
        };
        for p in new {
            if !list.contains(&p) {
                list.push(p);
            }
        }
        *what = What::Files(list);
        drop(what);
        self.refresh();
    }

    fn set_text(&self, text: String) {
        *self.what.borrow_mut() = What::Text(text);
        self.refresh();
    }

    fn toast(&self, text: &str) {
        self.toasts.add_toast(adw::Toast::new(text));
    }
}

pub fn open(app: &adw::Application, paths: Vec<String>) {
    let window = adw::ApplicationWindow::builder()
        .application(app)
        .default_width(620)
        .default_height(640)
        .title(tr("Share"))
        .build();
    let title = adw::WindowTitle::new(&tr("Share"), "");
    let header = adw::HeaderBar::new();
    header.set_title_widget(Some(&title));

    let menu = gio::Menu::new();
    menu.append(Some(&tr("Preferences")), Some("win.preferences"));
    menu.append(Some(&tr("History")), Some("win.history"));
    menu.append(Some(&tr("About Sharing")), Some("win.about"));
    let menu_button = gtk::MenuButton::builder()
        .icon_name("open-menu-symbolic")
        .menu_model(&menu)
        .tooltip_text(tr("Main Menu"))
        .build();
    header.pack_start(&menu_button);
    let history_button = gtk::Button::from_icon_name("document-open-recent-symbolic");
    history_button.set_tooltip_text(Some(&tr("History")));
    history_button.set_action_name(Some("win.history"));
    header.pack_start(&history_button);
    let link_button = gtk::Button::from_icon_name("xshare-qr-symbolic");
    link_button.set_tooltip_text(Some(&tr("Share via Link")));
    link_button.set_action_name(Some("win.link"));
    header.pack_end(&link_button);

    // What is shared.
    let card = gtk::Box::new(gtk::Orientation::Horizontal, 12);
    card.add_css_class("card");
    card.add_css_class("what-card");
    let thumbs = gtk::Box::new(gtk::Orientation::Horizontal, 10);
    card.append(&thumbs);
    let labels = gtk::Box::new(gtk::Orientation::Vertical, 2);
    labels.set_valign(gtk::Align::Center);
    labels.set_hexpand(true);
    let name = gtk::Label::new(None);
    name.add_css_class("heading");
    name.set_xalign(0.0);
    name.set_ellipsize(gtk::pango::EllipsizeMode::End);
    let hint = gtk::Label::new(None);
    hint.add_css_class("dim-label");
    hint.set_xalign(0.0);
    hint.set_ellipsize(gtk::pango::EllipsizeMode::End);
    labels.append(&name);
    labels.append(&hint);
    card.append(&labels);
    let add_menu = gio::Menu::new();
    let files_section = gio::Menu::new();
    files_section.append(Some(&tr("Add Files…")), Some("win.add-files"));
    files_section.append(Some(&tr("Add Folder…")), Some("win.add-folder"));
    add_menu.append_section(None, &files_section);
    let text_section = gio::Menu::new();
    text_section.append(Some(&tr("Text or Link…")), Some("win.add-text"));
    text_section.append(Some(&tr("Paste from Clipboard")), Some("win.paste"));
    add_menu.append_section(None, &text_section);
    let add_button = gtk::MenuButton::builder()
        .icon_name("list-add-symbolic")
        .menu_model(&add_menu)
        .valign(gtk::Align::Center)
        .tooltip_text(tr("Add"))
        .build();
    card.append(&add_button);

    // The devices.
    let heading = gtk::Box::new(gtk::Orientation::Horizontal, 10);
    heading.set_margin_top(18);
    heading.set_margin_bottom(6);
    let hl = gtk::Label::new(Some(&tr("Nearby Devices")));
    hl.add_css_class("heading");
    heading.append(&hl);
    let spinner = gtk::Spinner::new();
    spinner.start();
    heading.append(&spinner);

    let ui_cell: Rc<RefCell<Option<Rc<Ui>>>> = Rc::new(RefCell::new(None));
    let pick_cell = ui_cell.clone();
    let add_cell = ui_cell.clone();
    let grid = Grid::new(
        move |device| {
            if let Some(ui) = pick_cell.borrow().clone() {
                glib::spawn_future_local(send(ui, device, None));
            }
        },
        move || {
            if let Some(ui) = add_cell.borrow().clone() {
                glib::spawn_future_local(add_device(ui));
            }
        },
    );

    let footer = gtk::Box::new(gtk::Orientation::Horizontal, 10);
    footer.set_margin_top(12);
    let info = gtk::Image::from_icon_name("dialog-information-symbolic");
    info.add_css_class("dim-label");
    info.set_valign(gtk::Align::Start);
    footer.append(&info);
    let fl = gtk::Label::new(Some(&tr(
        "Don't see a device? It must be on the same network. Phones and other systems need LocalSend open.",
    )));
    fl.add_css_class("dim-label");
    fl.add_css_class("caption");
    fl.set_wrap(true);
    fl.set_xalign(0.0);
    footer.append(&fl);

    let body = gtk::Box::new(gtk::Orientation::Vertical, 0);
    body.set_margin_top(6);
    body.set_margin_bottom(18);
    body.set_margin_start(18);
    body.set_margin_end(18);
    body.append(&card);
    body.append(&heading);
    let scroll = gtk::ScrolledWindow::builder()
        .child(&grid.flow)
        .vexpand(true)
        .hscrollbar_policy(gtk::PolicyType::Never)
        .build();
    body.append(&scroll);
    body.append(&footer);

    let toasts = adw::ToastOverlay::new();
    toasts.set_child(Some(&body));
    let view = adw::ToolbarView::new();
    view.add_top_bar(&header);
    view.set_content(Some(&toasts));
    window.set_content(Some(&view));

    let initial: Vec<PathBuf> = paths.iter().map(PathBuf::from).collect();
    let ui = Rc::new(Ui {
        window: window.clone(),
        title,
        thumbs,
        name,
        hint,
        toasts,
        grid,
        link_button,
        what: RefCell::new(if initial.is_empty() {
            What::Nothing
        } else {
            What::Files(initial)
        }),
        busy: RefCell::new(false),
    });
    *ui_cell.borrow_mut() = Some(ui.clone());
    ui.refresh();
    actions(app, &ui);

    // Files dropped on the window.
    let drop = gtk::DropTarget::new(gdk::FileList::static_type(), gdk::DragAction::COPY);
    {
        let ui = ui.clone();
        drop.connect_drop(move |_, value, _, _| {
            if let Ok(list) = value.get::<gdk::FileList>() {
                ui.add_paths(list.files().iter().filter_map(|f| f.path()).collect());
                return true;
            }
            false
        });
    }
    window.add_controller(drop);

    // Look for devices while the window is open.
    let weak = Rc::downgrade(&ui);
    glib::spawn_future_local(async move {
        let mut wait = 1200;
        loop {
            let r = service::call(json!({"op": "scan", "ms": wait})).await;
            let Some(ui) = weak.upgrade() else { break };
            if !ui.window.is_visible() && ui.window.application().is_none() {
                break;
            }
            match r {
                Ok(v) => {
                    let list = v["devices"].as_array().cloned().unwrap_or_default();
                    ui.grid.update(&list);
                }
                Err(e) => {
                    ui.toast(&tr("Sharing is not running: {e}").replace("{e}", &e.to_string()));
                    glib::timeout_future(Duration::from_secs(5)).await;
                }
            }
            wait = 3000;
        }
    });
    window.present();
}

fn actions(app: &adw::Application, ui: &Rc<Ui>) {
    let w = &ui.window;
    let add = |name: &str, f: Box<dyn Fn()>| {
        let a = gio::SimpleAction::new(name, None);
        a.connect_activate(move |_, _| f());
        w.add_action(&a);
    };
    {
        let ui = ui.clone();
        add(
            "add-files",
            Box::new(move || {
                let ui = ui.clone();
                let d = gtk::FileDialog::builder().title(tr("Add Files")).build();
                let w = ui.window.clone();
                d.open_multiple(Some(&w), gio::Cancellable::NONE, move |r| {
                    if let Ok(list) = r {
                        let paths = (0..list.n_items())
                            .filter_map(|i| list.item(i))
                            .filter_map(|o| o.downcast::<gio::File>().ok())
                            .filter_map(|f| f.path())
                            .collect();
                        ui.add_paths(paths);
                    }
                });
            }),
        );
    }
    {
        let ui = ui.clone();
        add(
            "add-folder",
            Box::new(move || {
                let ui = ui.clone();
                let d = gtk::FileDialog::builder().title(tr("Add Folder")).build();
                let w = ui.window.clone();
                d.select_folder(Some(&w), gio::Cancellable::NONE, move |r| {
                    if let Ok(f) = r
                        && let Some(p) = f.path()
                    {
                        ui.add_paths(vec![p]);
                    }
                });
            }),
        );
    }
    {
        let ui = ui.clone();
        add(
            "add-text",
            Box::new(move || {
                let ui = ui.clone();
                glib::spawn_future_local(async move {
                    if let Some(t) = dialogs::text(&ui.window).await {
                        ui.set_text(t);
                    }
                });
            }),
        );
    }
    {
        let ui = ui.clone();
        add(
            "paste",
            Box::new(move || {
                let ui = ui.clone();
                glib::spawn_future_local(async move {
                    let clip = ui.window.clipboard();
                    if let Ok(v) = clip
                        .read_value_future(gdk::FileList::static_type(), glib::Priority::DEFAULT)
                        .await
                        && let Ok(list) = v.get::<gdk::FileList>()
                    {
                        ui.add_paths(list.files().iter().filter_map(|f| f.path()).collect());
                        return;
                    }
                    match clip.read_text_future().await {
                        Ok(Some(t)) if !t.is_empty() => ui.set_text(t.to_string()),
                        _ => ui.toast(&tr("Nothing to paste")),
                    }
                });
            }),
        );
        app.set_accels_for_action("win.paste", &["<Control>v"]);
    }
    {
        let ui = ui.clone();
        let app = app.clone();
        add(
            "preferences",
            Box::new(move || crate::preferences::open(&app, Some(ui.window.upcast_ref()))),
        );
    }
    {
        let ui = ui.clone();
        let app = app.clone();
        add(
            "history",
            Box::new(move || crate::history::open(&app, Some(ui.window.upcast_ref()))),
        );
    }
    {
        let ui = ui.clone();
        let app = app.clone();
        add(
            "link",
            Box::new(move || {
                if let What::Files(paths) = ui.what.borrow().clone() {
                    crate::link::open(&app, Some(&ui.window), paths);
                }
            }),
        );
    }
    {
        let ui = ui.clone();
        add(
            "about",
            Box::new(move || {
                let about = adw::AboutDialog::builder()
                    .application_name(tr("Sharing"))
                    .application_icon(crate::APP_ID)
                    .developer_name("XeeonOS")
                    .version(env!("CARGO_PKG_VERSION"))
                    .comments(tr("Send files, folders and links to the devices nearby. Compatible with LocalSend."))
                    .website("https://github.com/xeeonos/extensions")
                    .license_type(gtk::License::Gpl30)
                    .build();
                about.present(Some(&ui.window));
            }),
        );
    }
}

/// Where to send: the device's fingerprint (known here), else its address.
fn target(device: &Value) -> String {
    match device["fingerprint"].as_str().filter(|f| !f.is_empty()) {
        Some(f) => f.to_string(),
        None => format!("{}:{}", device["ip"].as_str().unwrap_or(""), device["port"]),
    }
}

/// Send to a device. The window closes once the other side has the request
/// (the notification follows the rest); a PIN is asked here first.
async fn send(ui: Rc<Ui>, device: Value, pin: Option<String>) {
    if *ui.busy.borrow() {
        return;
    }
    let what = ui.what.borrow().clone();
    let mut msg = json!({"op": "send", "to": target(&device), "pin": pin});
    let mut files = Vec::new();
    match &what {
        What::Nothing => {
            ui.toast(&tr("Add something to share first"));
            return;
        }
        What::Text(t) => msg["text"] = json!(t),
        What::Files(paths) => {
            let mut list = Vec::new();
            for p in paths {
                if let Err(e) = xshare::client::collect(p, "", &mut list) {
                    util::error(&ui.window, &tr("Cannot Send"), &e);
                    return;
                }
            }
            msg["files"] = json!(list.iter().map(|f| f.0.clone()).collect::<Vec<_>>());
            msg["paths"] = json!(
                paths
                    .iter()
                    .map(|p| p.to_string_lossy())
                    .collect::<Vec<_>>()
            );
            files = list.into_iter().map(|f| f.1).collect();
        }
    }
    *ui.busy.borrow_mut() = true;
    ui.grid.set_busy(&device, Some(&tr("Waiting…")));
    let (conn, rx) = match service::stream(msg, files) {
        Ok(x) => x,
        Err(e) => {
            *ui.busy.borrow_mut() = false;
            ui.grid.set_busy(&device, None);
            util::error(&ui.window, &tr("Sharing Is Not Running"), &e);
            return;
        }
    };
    let alias = device["alias"].as_str().unwrap_or("?").to_string();
    // The first answers come fast (a PIN, a refusal, busy); after that the
    // other side is asking its user, and the window can go.
    let mut started = false;
    let result = loop {
        let wait = if started { 1500 } else { 20000 };
        match glib::future_with_timeout(Duration::from_millis(wait), rx.recv()).await {
            Ok(Ok(m)) => {
                if m["event"] == "waiting" || m["event"] == "sending" {
                    started = true;
                    continue;
                }
                break Some(m);
            }
            Ok(Err(_)) => {
                break Some(
                    json!({"state": "failed", "error": tr("Sharing stopped before the end. Try again.")}),
                );
            }
            Err(_) => break None,
        }
    };
    *ui.busy.borrow_mut() = false;
    ui.grid.set_busy(&device, None);
    let Some(m) = result else {
        // Going on in the background: the notification shows the rest.
        drop(conn);
        ui.window.close();
        return;
    };
    match m["state"].as_str().unwrap_or("") {
        "sent" => ui.window.close(),
        "pin" => {
            let wrong = pin.is_some();
            if wrong {
                ui.toast(&tr("That PIN is not right"));
            }
            if let Some(p) = dialogs::ask_pin(&ui.window, &alias, util::device_icon(&device)).await
            {
                Box::pin(send(ui.clone(), device, Some(p))).await;
            }
        }
        "refused" => ui.toast(&tr("{alias} declined").replace("{alias}", &alias.to_string())),
        "busy" => ui.toast(
            &tr("{alias} is busy receiving, try again in a moment")
                .replace("{alias}", &alias.to_string()),
        ),
        _ => util::error(
            &ui.window,
            &tr("Cannot Send to {alias}").replace("{alias}", &alias.to_string()),
            m["error"].as_str().unwrap_or(&tr("Something went wrong.")),
        ),
    }
}

async fn add_device(ui: Rc<Ui>) {
    let Some((address, favorite)) = dialogs::add_device(&ui.window).await else {
        return;
    };
    let op = if favorite {
        "favorite-add"
    } else {
        "add-device"
    };
    match service::call(json!({"op": op, "value": address})).await {
        Ok(v) => {
            ui.grid.update(&[v["device"].clone()]);
            ui.toast(&tr("{name} added").replace(
                "{name}",
                v["device"]["alias"].as_str().unwrap_or(&tr("Device")),
            ));
        }
        Err(e) => util::error(
            &ui.window,
            &tr("Cannot Add the Device"),
            &tr("No Sharing or LocalSend device answers at {address} ({e}).")
                .replace("{address}", &address.to_string())
                .replace("{e}", &e.to_string()),
        ),
    }
}
