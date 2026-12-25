//! The agent of one user (xshare-agent@<uid>.service, as that user): the
//! desktop notifications (questions, progress, results) and the files in
//! the user's Downloads, opened here and passed to the daemon.

use crate::i18n::{Text, size};
use crate::ipc::{self, Conn};
use crate::{log, proto, user};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::fs::{self, File, OpenOptions};
use std::io;
use std::os::fd::AsRawFd;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;
use zbus::blocking::{Connection, Proxy};
use zbus::zvariant::Value as Variant;

/// The icon of every notification: symbolic, like the system's own.
const ICON: &str = "emblem-shared-symbolic";

/// The sound of something arriving (sounds/README.md), played by the
/// notification server once, when the notification first appears.
const SOUND: &str = "/usr/share/xshare/sounds/receive.oga";

/// Whether a notification may make a sound now: not with Do Not Disturb on
/// (GNOME still shows urgent banners then, and plays their sound). The
/// system sounds set to "None" (event-sounds) silence it in the server.
fn sound_allowed() -> bool {
    std::process::Command::new("gsettings")
        .args(["get", "org.gnome.desktop.notifications", "show-banners"])
        .output()
        .map(|o| String::from_utf8_lossy(&o.stdout).trim() != "false")
        .unwrap_or(true)
}

struct Notifier {
    proxy: Proxy<'static>,
    t: Text,
    /// Our key (ask-1, recv-…, send-…) -> notification id.
    ids: Mutex<HashMap<String, u32>>,
    /// What each notification is about, for its buttons.
    about: Mutex<HashMap<u32, Value>>,
}

impl Notifier {
    #[allow(clippy::too_many_arguments)]
    fn show(
        &self,
        key: &str,
        summary: &str,
        body: &str,
        actions: &[(&str, &str)],
        progress: Option<u64>,
        urgent: bool,
        msg: &Value,
    ) {
        self.show_with_sound(key, summary, body, actions, progress, urgent, false, msg);
    }

    /// `sound`: the arrival sound, only if this notification is new (an
    /// update of the same one, such as the progress, stays silent).
    #[allow(clippy::too_many_arguments)]
    fn show_with_sound(
        &self,
        key: &str,
        summary: &str,
        body: &str,
        actions: &[(&str, &str)],
        progress: Option<u64>,
        urgent: bool,
        sound: bool,
        msg: &Value,
    ) {
        let replaces = self.ids.lock().unwrap().get(key).copied().unwrap_or(0);
        let mut acts: Vec<&str> = Vec::new();
        for (id, label) in actions {
            acts.push(id);
            acts.push(label);
        }
        let mut hints: HashMap<&str, Variant> = HashMap::new();
        hints.insert("urgency", Variant::U8(if urgent { 2 } else { 1 }));
        hints.insert("desktop-entry", Variant::from("org.xeeonos.Sharing"));
        if let Some(p) = progress {
            hints.insert("value", Variant::I32(p.min(100) as i32));
        }
        if sound && replaces == 0 && Path::new(SOUND).exists() && sound_allowed() {
            hints.insert("sound-file", Variant::from(SOUND));
        }
        let r: zbus::Result<u32> = self.proxy.call(
            "Notify",
            &(
                self.t.app_name(),
                replaces,
                ICON,
                summary,
                body,
                acts,
                hints,
                -1i32,
            ),
        );
        match r {
            Ok(id) => {
                self.ids.lock().unwrap().insert(key.to_string(), id);
                let mut m = msg.clone();
                m["key"] = json!(key);
                self.about.lock().unwrap().insert(id, m);
            }
            Err(e) => log!("notification: {e}"),
        }
    }

    fn close(&self, key: &str) {
        if let Some(id) = self.ids.lock().unwrap().remove(key) {
            let _: zbus::Result<()> = self.proxy.call("CloseNotification", &(id,));
            self.about.lock().unwrap().remove(&id);
        }
    }
}

/// A new file for a name from the network, inside `base`: folders made as
/// needed, never over an existing file ("name (2).ext").
pub fn create_in(base: &Path, name: &str) -> io::Result<(PathBuf, File)> {
    let parts = proto::safe_relative_path(name);
    let (file_name, dirs) = parts.split_last().expect("at least one part");
    let mut dir = base.to_path_buf();
    for d in dirs {
        dir.push(d);
    }
    fs::create_dir_all(&dir)?;
    let (stem, ext) = match file_name.rsplit_once('.') {
        Some((s, e)) if !s.is_empty() => (s.to_string(), format!(".{e}")),
        _ => (file_name.clone(), String::new()),
    };
    for n in 1..10000 {
        let candidate = if n == 1 {
            dir.join(file_name)
        } else {
            dir.join(format!("{stem} ({n}){ext}"))
        };
        use std::os::unix::fs::OpenOptionsExt;
        match OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o644)
            .custom_flags(nix::libc::O_NOFOLLOW)
            .open(&candidate)
        {
            Ok(f) => return Ok((candidate, f)),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
        }
    }
    Err(io::Error::other("too many files with this name"))
}

/// The environment of the user's session (systemd user manager): language
/// for the texts, display for the programs opened from a notification.
fn session_environment(bus: &Connection) -> HashMap<String, String> {
    let mut env = HashMap::new();
    let proxy = Proxy::new(
        bus,
        "org.freedesktop.systemd1",
        "/org/freedesktop/systemd1",
        "org.freedesktop.systemd1.Manager",
    );
    if let Ok(list) = proxy.and_then(|p| p.get_property::<Vec<String>>("Environment")) {
        for kv in list {
            if let Some((k, v)) = kv.split_once('=') {
                env.insert(k.to_string(), v.to_string());
            }
        }
    }
    env
}

/// Starts a program for the user (a file's application, the window),
/// through the user's own service manager (with the session's environment)
/// so that it does not belong to the agent; directly when that fails.
fn launch(env: &HashMap<String, String>, argv: &[&str]) {
    let launched = std::process::Command::new("systemd-run")
        .args(["--user", "--collect", "--quiet", "--"])
        .args(argv)
        .status()
        .is_ok_and(|s| s.success());
    if launched {
        return;
    }
    let mut cmd = std::process::Command::new(argv[0]);
    cmd.args(&argv[1..]).envs(env);
    if let Ok(mut child) = cmd.spawn() {
        thread::spawn(move || child.wait());
    }
}

fn open_with_desktop(env: &HashMap<String, String>, path: &str) {
    launch(env, &["xdg-open", path]);
}

/// The window (xshare-window, window/) with some arguments.
fn window(env: &HashMap<String, String>, args: &[&str]) {
    let mut argv = vec!["xshare-window"];
    argv.extend_from_slice(args);
    launch(env, &argv);
}

/// Copy a text: through the GNOME quick settings extension of Sharing
/// (it owns the clipboard of the session); elsewhere the window does it.
fn copy_text(bus: &Connection, env: &HashMap<String, String>, text: &str, history: &str) {
    let r: zbus::Result<()> = Proxy::new(
        bus,
        "org.xeeonos.Sharing.Shell",
        "/org/xeeonos/Sharing/Shell",
        "org.xeeonos.Sharing.Shell",
    )
    .and_then(|p| p.call("Copy", &(text,)));
    if r.is_err() {
        window(env, &["--text", history, "--copy"]);
    }
}

fn looks_like_link(text: &str) -> bool {
    let t = text.trim();
    !t.contains(char::is_whitespace) && (t.starts_with("https://") || t.starts_with("http://"))
}

/// GNOME: turn on the quick settings button of Sharing for this user, once
/// (afterwards it is the user's choice, in Extensions).
/// Turns on the quick settings button of Sharing (GNOME Shell extension
/// sharing@xeeonos.github.io) once per user: added to the user's
/// enabled-extensions, which GNOME Shell follows at once. Once done, a
/// marker remembers it, so turning it off in Extensions is respected.
///
/// The agent may start right at login, before GNOME Shell runs: it waits
/// for GNOME Shell on the session bus (up to 5 minutes) in a thread.
fn enable_shell_extension(bus: Connection) {
    const UUID: &str = "sharing@xeeonos.github.io";
    if !Path::new("/usr/share/gnome-shell/extensions")
        .join(UUID)
        .is_dir()
        || user::done("shell-extension")
    {
        return;
    }
    thread::spawn(move || {
        let shell_running = || {
            Proxy::new(
                &bus,
                "org.freedesktop.DBus",
                "/org/freedesktop/DBus",
                "org.freedesktop.DBus",
            )
            .and_then(|p| p.call::<_, _, bool>("NameHasOwner", &("org.gnome.Shell",)))
            .unwrap_or(false)
        };
        let get = || {
            std::process::Command::new("gsettings")
                .args(["get", "org.gnome.shell", "enabled-extensions"])
                .output()
                .ok()
                .filter(|o| o.status.success())
                .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        };
        for _ in 0..100 {
            if !shell_running() {
                thread::sleep(Duration::from_secs(3));
                continue;
            }
            let Some(list) = get() else { break };
            if !list.contains(UUID) {
                let new = with_extension(&list, UUID);
                let _ = std::process::Command::new("gsettings")
                    .args(["set", "org.gnome.shell", "enabled-extensions", &new])
                    .status();
            }
            let ok = get().is_some_and(|l| l.contains(UUID));
            if ok {
                user::once("shell-extension");
            }
            log!("quick settings button of Sharing turned on: {ok}");
            return;
        }
        log!("quick settings button of Sharing: GNOME Shell not found");
    });
}

/// "@as []" or "['a', 'b']" (gsettings) -> the same list with `uuid` last.
fn with_extension(list: &str, uuid: &str) -> String {
    let inner = list
        .trim_start_matches("@as")
        .trim()
        .trim_start_matches('[')
        .trim_end_matches(']')
        .trim();
    if inner.is_empty() {
        format!("['{uuid}']")
    } else {
        format!("[{inner}, '{uuid}']")
    }
}

fn show_in_folder(bus: &Connection, env: &HashMap<String, String>, path: &str) {
    let uri = format!(
        "file://{}",
        path.split('/')
            .map(crate::http::encode)
            .collect::<Vec<_>>()
            .join("/")
    );
    let r: zbus::Result<()> = Proxy::new(
        bus,
        "org.freedesktop.FileManager1",
        "/org/freedesktop/FileManager1",
        "org.freedesktop.FileManager1",
    )
    .and_then(|p| p.call("ShowItems", &(vec![uri.as_str()], "")));
    if r.is_err()
        && let Some(dir) = Path::new(path).parent()
    {
        open_with_desktop(env, &dir.to_string_lossy());
    }
}

pub fn run() -> io::Result<()> {
    let bus = Connection::session().map_err(io::Error::other)?;
    let env = session_environment(&bus);
    let lang = env
        .get("LANG")
        .cloned()
        .or_else(|| std::env::var("LANG").ok())
        .unwrap_or_default();
    let t = Text::new(&lang);
    let proxy = Proxy::new(
        &bus,
        "org.freedesktop.Notifications",
        "/org/freedesktop/Notifications",
        "org.freedesktop.Notifications",
    )
    .map_err(io::Error::other)?;
    let n = Arc::new(Notifier {
        proxy,
        t,
        ids: Mutex::new(HashMap::new()),
        about: Mutex::new(HashMap::new()),
    });

    let mut conn = None;
    for _ in 0..50 {
        if let Ok(c) = Conn::connect(ipc::SOCKET) {
            conn = Some(c);
            break;
        }
        thread::sleep(Duration::from_millis(200));
    }
    let conn = conn.ok_or_else(|| io::Error::other("the daemon does not answer"))?;
    conn.send(&json!({"hello": "agent"}))?;
    log!("agent of user {} ready", nix::unistd::getuid());
    enable_shell_extension(bus.clone());

    // The buttons of the notifications.
    {
        let n = n.clone();
        let conn = conn.clone();
        let bus = bus.clone();
        let env = env.clone();
        thread::spawn(move || {
            let Ok(signals) = n.proxy.receive_signal("ActionInvoked") else {
                return;
            };
            for sig in signals {
                let Ok((id, action)) = sig.body().deserialize::<(u32, String)>() else {
                    continue;
                };
                let Some(msg) = n.about.lock().unwrap().get(&id).cloned() else {
                    continue;
                };
                match action.as_str() {
                    "default" if msg["op"] == "ask" && msg["download"] != true => {
                        window(&env, &["--request", &msg["ask"].to_string()]);
                    }
                    "default" | "show" if msg["op"] == "text" => {
                        window(&env, &["--text", &msg["history"].to_string()]);
                    }
                    "copy" => {
                        let text = msg["text"].as_str().unwrap_or("");
                        copy_text(&bus, &env, text, &msg["history"].to_string());
                    }
                    "browser" => {
                        if let Some(text) = msg["text"].as_str().filter(|t| looks_like_link(t)) {
                            open_with_desktop(&env, text.trim());
                        }
                    }
                    "accept" | "reject" => {
                        let _ = conn.send(&json!({"op": "respond", "ask": msg["ask"], "accept": action == "accept"}));
                    }
                    "cancel" => {
                        let _ = conn.send(&json!({"op": "cancel", "key": msg["key"]}));
                    }
                    "open" => {
                        for p in msg["paths"].as_array().into_iter().flatten().take(5) {
                            if let Some(p) = p.as_str() {
                                open_with_desktop(&env, p);
                            }
                        }
                    }
                    "folder" => {
                        if let Some(p) = msg["paths"][0].as_str() {
                            show_in_folder(&bus, &env, p);
                        }
                    }
                    _ => {}
                }
            }
        });
    }

    while let Some((msg, _fds)) = conn.recv()? {
        // Where received files go now (the user may change it any time).
        let base = user::folder();
        match msg["op"].as_str() {
            Some("ask") => {
                let files = msg["files"].as_array().cloned().unwrap_or_default();
                let total: u64 = files.iter().filter_map(|f| f["size"].as_u64()).sum();
                let peer = msg["peer"].as_str().unwrap_or("?");
                let download = msg["download"] == true;
                let body = if download {
                    n.t.wants_download(files.len(), &size(total, &n.t))
                } else if files.len() == 1 {
                    n.t.wants_one(files[0]["name"].as_str().unwrap_or(""), &size(total, &n.t))
                } else {
                    n.t.wants_many(files.len(), &size(total, &n.t))
                };
                let yes = if download { n.t.allow() } else { n.t.accept() };
                // Something wants to arrive: the sound (not for a download
                // of the user's own shared files).
                n.show_with_sound(
                    msg["key"].as_str().unwrap_or("ask"),
                    peer,
                    &body,
                    &[("default", ""), ("reject", n.t.reject()), ("accept", yes)],
                    None,
                    true,
                    !download,
                    &msg,
                );
            }
            Some("text") => {
                let text = msg["text"].as_str().unwrap_or("");
                let peer = msg["peer"].as_str().unwrap_or("?");
                let link = looks_like_link(text);
                let shown: String = text.chars().take(200).collect();
                let second = if link {
                    ("browser", n.t.open_browser())
                } else {
                    ("show", n.t.open())
                };
                n.show_with_sound(
                    msg["key"].as_str().unwrap_or("text"),
                    &n.t.sent_you(peer, link),
                    &shown,
                    &[("default", ""), ("copy", n.t.copy()), second],
                    None,
                    false,
                    true,
                    &msg,
                );
            }
            Some("close") => n.close(msg["key"].as_str().unwrap_or("")),
            Some("notify") => notify(&n, &msg, &base),
            Some("open") => {
                let name = msg["name"].as_str().unwrap_or("file");
                let reply = json!({"reply": msg["id"]});
                match create_in(&base, name) {
                    Ok((path, file)) => {
                        let mut r = reply;
                        r["path"] = json!(path.to_string_lossy());
                        conn.send_fds(&r, &[file.as_raw_fd()])?;
                    }
                    Err(e) => {
                        let mut r = reply;
                        r["error"] = json!(e.to_string());
                        conn.send(&r)?;
                    }
                }
            }
            Some("remove") => {
                // Only a file this agent made, inside Downloads.
                if let Some(p) = msg["path"].as_str()
                    && Path::new(p).starts_with(&base)
                {
                    let _ = fs::remove_file(p);
                }
            }
            _ => {}
        }
    }
    Ok(())
}

fn notify(n: &Notifier, msg: &Value, base: &Path) {
    let t = &n.t;
    let key = msg["key"].as_str().unwrap_or("");
    let peer = msg["peer"].as_str().unwrap_or("?");
    let count = msg["count"].as_u64().unwrap_or(0) as usize;
    let done = msg["done"].as_u64().unwrap_or(0);
    let total = msg["total"].as_u64().unwrap_or(0);
    let pct = (done * 100).checked_div(total).unwrap_or(0);
    let cancel = [("cancel", t.cancel())];
    match msg["state"].as_str().unwrap_or("") {
        "waiting" => n.show(
            key,
            &t.waiting_for(peer),
            &t.waiting_body(count, &size(total, t)),
            &cancel,
            None,
            false,
            msg,
        ),
        "sending" => n.show(
            key,
            &t.sending_to(peer),
            &t.progress(pct, &size(done, t), &size(total, t)),
            &cancel,
            Some(pct),
            false,
            msg,
        ),
        "sent" if msg["text"] == true => {
            n.show(key, &t.text_sent_to(peer), "", &[], None, false, msg)
        }
        "sent" => n.show(
            key,
            &t.sent_to(peer),
            &t.files(count, &size(total, t)),
            &[],
            None,
            false,
            msg,
        ),
        "refused" => n.show(key, &t.refused(peer), "", &[], None, false, msg),
        "pin" => n.show(key, &t.pin_needed(peer), "", &[], None, false, msg),
        "busy" => n.show(key, &t.busy(peer), "", &[], None, false, msg),
        "failed" if key.starts_with("recv-") => {
            n.show(key, &t.receive_failed(peer), "", &[], None, false, msg)
        }
        "failed" => n.show(
            key,
            &t.failed(peer),
            msg["error"].as_str().unwrap_or(""),
            &[],
            None,
            false,
            msg,
        ),
        "receiving" => {
            let index = msg["index"].as_u64().unwrap_or(0) as usize;
            // "sound": from a trusted device, saved with no question asked
            // (otherwise the question already played it).
            n.show_with_sound(
                key,
                &t.receiving_from(peer),
                &t.receiving_body(index + 1, count, pct),
                &cancel,
                Some(pct),
                false,
                msg["sound"] == true,
                msg,
            )
        }
        "received" => {
            let paths = msg["paths"].as_array().map(|a| a.len()).unwrap_or(0);
            let folder = base
                .file_name()
                .map(|f| f.to_string_lossy().into_owned())
                .unwrap_or_default();
            n.show(
                key,
                &t.received_from(paths, peer),
                &t.saved_in(&folder, &size(total, t)),
                &[("folder", t.show_folder()), ("open", t.open())],
                None,
                false,
                msg,
            )
        }
        "cancelled" => n.show(key, t.cancelled(), peer, &[], None, false, msg),
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn extension_added_to_list() {
        assert_eq!(super::with_extension("@as []", "x@y"), "['x@y']");
        assert_eq!(
            super::with_extension("['a', 'b']", "x@y"),
            "['a', 'b', 'x@y']"
        );
    }

    use super::*;

    #[test]
    fn files_never_overwrite_and_stay_inside() {
        let base = std::env::temp_dir().join(format!("xshare-agent-{}", std::process::id()));
        fs::create_dir_all(&base).unwrap();
        let (a, _) = create_in(&base, "photo.jpg").unwrap();
        let (b, _) = create_in(&base, "photo.jpg").unwrap();
        assert_eq!(a, base.join("photo.jpg"));
        assert_eq!(b, base.join("photo (2).jpg"));
        let (c, _) = create_in(&base, "../../trip/day 1/x.png").unwrap();
        assert_eq!(c, base.join("trip/day 1/x.png"));
        let (d, _) = create_in(&base, ".hidden").unwrap();
        assert_eq!(d, base.join(".hidden"));
        fs::remove_dir_all(&base).unwrap();
    }
}
