//! xshare-window: the window of Sharing.
//!
//!   xshare-window [FILE|FOLDER...]   share these (the "Share" menu of the
//!                                    file managers); no files: choose them
//!   xshare-window --link FILE...  share these via a link (QR code)
//!   xshare-window --request ID       an incoming request, in detail
//!   xshare-window --text ID          a text or link received (history ID)
//!   xshare-window --history          what was sent and received
//!   xshare-window --preferences      the preferences
//!
//! Every window talks to the service (xshared) through its socket, like the
//! command line; nothing here touches the network.

mod devices;
mod dialogs;
mod history;
mod link;
mod preferences;
mod request;
mod service;
mod share;
mod util;

use adw::prelude::*;
use gtk::{gio, glib};

pub const APP_ID: &str = "org.xeeonos.Sharing";

#[derive(Clone, Debug)]
enum Mode {
    Share(Vec<String>),
    Link(Vec<String>),
    Request(u64),
    Text(u64),
    History,
    Preferences,
}

fn parse(args: &[String]) -> Mode {
    let id = |i: usize| args.get(i).and_then(|v| v.parse::<u64>().ok()).unwrap_or(0);
    match args.first().map(String::as_str) {
        Some("--link") => match parse(&args[1..]) {
            Mode::Share(p) => Mode::Link(p),
            m => m,
        },
        Some("--request") => Mode::Request(id(1)),
        Some("--text") => Mode::Text(id(1)),
        Some("--history") => Mode::History,
        Some("--preferences") => Mode::Preferences,
        _ => Mode::Share(
            args.iter()
                .filter(|a| !a.starts_with("--"))
                .map(|a| {
                    // file:// URIs (some file managers) or paths.
                    if a.starts_with("file://") {
                        gio::File::for_uri(a)
                            .path()
                            .map(|p| p.to_string_lossy().into_owned())
                            .unwrap_or_else(|| a.clone())
                    } else {
                        a.clone()
                    }
                })
                .collect(),
        ),
    }
}

fn main() -> glib::ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mode = parse(&args);
    // Each call its own process: a window opened from a notification or a
    // file manager never waits for another one.
    let app = adw::Application::builder()
        .application_id(APP_ID)
        .flags(gio::ApplicationFlags::NON_UNIQUE)
        .build();
    app.connect_startup(|_| util::load_style());
    app.connect_activate(move |app| match &mode {
        Mode::Share(paths) => share::open(app, paths.clone()),
        Mode::Link(paths) => link::open(app, None, paths.iter().map(Into::into).collect()),
        Mode::Request(id) => request::open(app, *id),
        Mode::Text(id) => history::open_text(app, *id),
        Mode::History => history::open(app, None),
        Mode::Preferences => preferences::open(app, None),
    });
    // Arguments are ours (parsed above), not GApplication's.
    app.run_with_args::<&str>(&[])
}
