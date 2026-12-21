//! The grid of devices nearby: one tile per device (circle, name, model),
//! and the "Add…" tile (by IP address) at the end.

use crate::util;
use gtk::prelude::*;
use serde_json::Value;
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use xshare::i18n::tr;

pub struct Tile {
    pub button: gtk::Button,
    pub subtitle: gtk::Label,
    pub device: Value,
}

#[derive(Clone)]
pub struct Grid {
    pub flow: gtk::FlowBox,
    tiles: Rc<RefCell<HashMap<String, Tile>>>,
    add: gtk::Button,
    on_pick: Rc<dyn Fn(Value)>,
}

fn key(d: &Value) -> String {
    match d["fingerprint"].as_str().filter(|f| !f.is_empty()) {
        Some(f) => f.to_string(),
        None => format!("{}:{}", d["ip"].as_str().unwrap_or(""), d["port"]),
    }
}

fn tile_content(icon: gtk::Box, name: &str, sub: &str) -> (gtk::Box, gtk::Label) {
    let b = gtk::Box::new(gtk::Orientation::Vertical, 0);
    b.append(&icon);
    let n = gtk::Label::new(Some(name));
    n.add_css_class("device-name");
    n.set_margin_top(12);
    n.set_ellipsize(gtk::pango::EllipsizeMode::End);
    n.set_max_width_chars(16);
    b.append(&n);
    let s = gtk::Label::new(Some(sub));
    s.add_css_class("dim-label");
    s.add_css_class("caption");
    s.set_margin_top(2);
    s.set_ellipsize(gtk::pango::EllipsizeMode::End);
    s.set_max_width_chars(18);
    b.append(&s);
    (b, s)
}

impl Grid {
    pub fn new(on_pick: impl Fn(Value) + 'static, on_add: impl Fn() + 'static) -> Grid {
        let flow = gtk::FlowBox::new();
        flow.set_selection_mode(gtk::SelectionMode::None);
        flow.set_homogeneous(true);
        flow.set_valign(gtk::Align::Start);
        flow.set_max_children_per_line(4);
        flow.set_min_children_per_line(2);
        flow.set_row_spacing(6);
        flow.set_column_spacing(6);
        let (content, _) = tile_content(
            util::circle_icon("list-add-symbolic", 72, "add"),
            &tr("Add…"),
            &tr("By IP address"),
        );
        let add = gtk::Button::new();
        add.set_child(Some(&content));
        add.add_css_class("flat");
        add.add_css_class("device-tile");
        add.set_tooltip_text(Some(&tr("Add a device by its address")));
        add.connect_clicked(move |_| on_add());
        flow.append(&add);
        Grid {
            flow,
            tiles: Rc::new(RefCell::new(HashMap::new())),
            add,
            on_pick: Rc::new(on_pick),
        }
    }

    /// The devices seen now: new ones get a tile, the others stay (a phone
    /// that stops answering for a moment does not jump away).
    pub fn update(&self, devices: &[Value]) {
        let mut tiles = self.tiles.borrow_mut();
        for d in devices {
            let k = key(d);
            if tiles.contains_key(&k) {
                continue;
            }
            let (content, subtitle) = tile_content(
                util::circle_icon(util::device_icon(d), 72, "device"),
                d["alias"].as_str().unwrap_or("?"),
                &util::device_subtitle(d),
            );
            let button = gtk::Button::new();
            button.set_child(Some(&content));
            button.add_css_class("flat");
            button.add_css_class("device-tile");
            let dev = d.clone();
            let pick = self.on_pick.clone();
            button.connect_clicked(move |_| pick(dev.clone()));
            // Before the "Add…" tile, in alphabetical order.
            let alias = d["alias"].as_str().unwrap_or("").to_lowercase();
            let pos = tiles
                .values()
                .filter(|t| t.device["alias"].as_str().unwrap_or("").to_lowercase() < alias)
                .count();
            self.flow.insert(&button, pos as i32);
            tiles.insert(
                k,
                Tile {
                    button,
                    subtitle,
                    device: d.clone(),
                },
            );
        }
        let _ = &self.add;
    }

    /// A device is being sent to (or not any more).
    pub fn set_busy(&self, d: &Value, busy: Option<&str>) {
        if let Some(t) = self.tiles.borrow().get(&key(d)) {
            match busy {
                Some(text) => {
                    t.button.add_css_class("busy");
                    t.subtitle.set_text(text);
                }
                None => {
                    t.button.remove_css_class("busy");
                    t.subtitle.set_text(&util::device_subtitle(&t.device));
                }
            }
        }
    }

    pub fn set_sensitive(&self, on: bool) {
        for t in self.tiles.borrow().values() {
            t.button.set_sensitive(on);
        }
    }
}
