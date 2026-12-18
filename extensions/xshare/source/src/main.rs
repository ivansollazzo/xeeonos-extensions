//! xshare: "Sharing" ("Condivisione") of XeeonOS. See Cargo.toml for the
//! roles, docs/xshare.md for the whole picture.

mod agent;
mod config;
mod daemon;
mod http;
mod i18n;
mod ipc;
mod net;
mod proto;
mod tls;

use ipc::Conn;
use serde_json::{Value, json};
use std::fs::File;
use std::os::fd::AsRawFd;
use std::path::Path;
use std::process::ExitCode;

/// A line for the journal (stderr of the services).
#[macro_export]
macro_rules! log {
    ($($arg:tt)*) => { eprintln!($($arg)*) };
}

/// Most descriptors one message can carry (SCM_RIGHTS allows 253).
const MAX_FILES: usize = 200;

const HELP: &str = "\
xshare: Sharing (Condivisione) of XeeonOS, compatible with LocalSend

Usage:
  xshare list [SECONDS]              devices nearby (looks for 3 seconds)
  xshare send DEVICE FILE|FOLDER...  send to a device: its name, or an address
                                     (192.168.1.40, 192.168.1.40:53317)
         [--pin PIN] [--quiet]       PIN the other device asks; no notifications
  xshare status                      this device, settings, requests waiting
  xshare accept [ID] | reject [ID]   answer a request (all of yours without ID)
  xshare visibility off|10min|everyone
                                     who can send to this device
  xshare name NEW NAME               the name the others see
  xshare pin off|NUMBER              ask senders for a PIN (4 to 12 digits)
  xshare favorites                   list; favorites send without a question
  xshare favorites add DEVICE | remove NAME|FINGERPRINT
  xshare favorites auto on|off       accept favorites without asking

Services (started by systemd): xshare daemon, xshare agent.
";

fn request(msg: &Value, fds: &[File]) -> Result<(Conn, Value), String> {
    let conn = Conn::connect(ipc::SOCKET).map_err(|e| {
        format!("cannot reach the Sharing service ({e}); is xshared.service running?")
    })?;
    let raw: Vec<i32> = fds.iter().map(|f| f.as_raw_fd()).collect();
    conn.send_fds(msg, &raw).map_err(|e| e.to_string())?;
    let (answer, _) = conn
        .recv()
        .map_err(|e| e.to_string())?
        .ok_or("the service closed the connection")?;
    Ok((conn, answer))
}

fn simple(msg: Value) -> Result<Value, String> {
    let (_, answer) = request(&msg, &[])?;
    if answer["ok"].as_bool() == Some(true) {
        Ok(answer)
    } else {
        Err(answer["error"].as_str().unwrap_or("failed").to_string())
    }
}

fn print_devices(list: &Value) {
    let empty = vec![];
    let list = list.as_array().unwrap_or(&empty);
    if list.is_empty() {
        println!("No devices nearby.");
    }
    for d in list {
        println!(
            "{:<28} {:<8} {:<10} {}:{}",
            d["alias"].as_str().unwrap_or(""),
            d["deviceType"].as_str().unwrap_or(""),
            d["deviceModel"].as_str().unwrap_or(""),
            d["ip"].as_str().unwrap_or(""),
            d["port"]
        );
    }
}

/// Files to send: a folder is sent whole, each file named by its path
/// inside the folder ("Trip/day 1/x.jpg"), as LocalSend does.
fn collect(path: &Path, prefix: &str, out: &mut Vec<(String, File)>) -> Result<(), String> {
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "file".into());
    let rel = if prefix.is_empty() {
        name
    } else {
        format!("{prefix}/{name}")
    };
    let meta = std::fs::metadata(path).map_err(|e| format!("{}: {e}", path.display()))?;
    if meta.is_dir() {
        let mut entries: Vec<_> = std::fs::read_dir(path)
            .map_err(|e| format!("{}: {e}", path.display()))?
            .flatten()
            .map(|e| e.path())
            .collect();
        entries.sort();
        for e in entries {
            collect(&e, &rel, out)?;
        }
    } else if meta.is_file() {
        let f = File::open(path).map_err(|e| format!("{}: {e}", path.display()))?;
        out.push((rel, f));
    }
    if out.len() > MAX_FILES {
        return Err(format!("at most {MAX_FILES} files at a time"));
    }
    Ok(())
}

fn send(args: &[String]) -> Result<(), String> {
    let mut pin = None;
    let mut quiet = false;
    let mut rest = Vec::new();
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--pin" => {
                i += 1;
                pin = args.get(i).cloned();
            }
            "--quiet" => quiet = true,
            a => rest.push(a.to_string()),
        }
        i += 1;
    }
    if rest.len() < 2 {
        return Err("usage: xshare send DEVICE FILE...".into());
    }
    let to = rest.remove(0);
    let mut files = Vec::new();
    for p in &rest {
        collect(Path::new(p), "", &mut files)?;
    }
    if files.is_empty() {
        return Err("nothing to send".into());
    }
    let names: Vec<&str> = files.iter().map(|f| f.0.as_str()).collect();
    let msg = json!({"op": "send", "to": to, "files": names, "pin": pin, "quiet": quiet});
    let fds: Vec<File> = files.into_iter().map(|f| f.1).collect();
    let conn = Conn::connect(ipc::SOCKET)
        .map_err(|e| format!("cannot reach the Sharing service ({e})"))?;
    let raw: Vec<i32> = fds.iter().map(|f| f.as_raw_fd()).collect();
    conn.send_fds(&msg, &raw).map_err(|e| e.to_string())?;
    drop(fds);
    loop {
        let Some((m, _)) = conn.recv().map_err(|e| e.to_string())? else {
            return Err("the service closed the connection".into());
        };
        if let Some(ev) = m["event"].as_str() {
            let total = m["total"].as_u64().unwrap_or(0);
            let done = m["done"].as_u64().unwrap_or(0);
            match ev {
                "waiting" => eprintln!("Waiting for {to} to accept..."),
                "sending" if total > 0 => eprintln!("Sending: {}%", done * 100 / total),
                _ => {}
            }
            continue;
        }
        return match m["state"].as_str() {
            Some("sent") => {
                println!("Sent to {}.", m["to"].as_str().unwrap_or(&to));
                Ok(())
            }
            Some("refused") => Err(format!("{to} declined")),
            Some("pin") => Err(format!("{to} asks for a PIN (--pin)")),
            Some("busy") => Err(format!("{to} is busy receiving, try again later")),
            Some("cancelled") => Err("cancelled".into()),
            _ => Err(m["error"].as_str().unwrap_or("failed").to_string()),
        };
    }
}

fn status() -> Result<(), String> {
    let s = simple(json!({"op": "status"}))?;
    println!("Name:        {}", s["alias"].as_str().unwrap_or(""));
    println!("Fingerprint: {}", s["fingerprint"].as_str().unwrap_or(""));
    println!("Port:        {}", s["port"]);
    let vis = s["visibility"].as_str().unwrap_or("");
    match s["until"].as_u64() {
        Some(u) => println!(
            "Visibility:  {vis} ({} more minutes)",
            u.saturating_sub(config::now()).div_ceil(60)
        ),
        None => println!("Visibility:  {vis}"),
    }
    println!(
        "PIN:         {}",
        if s["pin"].as_bool() == Some(true) {
            "on"
        } else {
            "off"
        }
    );
    for r in s["requests"].as_array().into_iter().flatten() {
        let files: Vec<&str> = r["files"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|f| f["name"].as_str())
            .collect();
        println!(
            "Request {}:   {} wants to send {}",
            r["id"],
            r["from"].as_str().unwrap_or(""),
            files.join(", ")
        );
    }
    Ok(())
}

fn favorites(args: &[String]) -> Result<(), String> {
    match args.first().map(String::as_str) {
        None => {
            let s = simple(json!({"op": "status"}))?;
            let auto = s["autoAcceptFavorites"].as_bool() == Some(true);
            println!(
                "Accept favorites without asking: {}",
                if auto { "on" } else { "off" }
            );
            for f in s["favorites"].as_array().into_iter().flatten() {
                println!(
                    "{:<28} {}",
                    f["alias"].as_str().unwrap_or(""),
                    f["fingerprint"].as_str().unwrap_or("")
                );
            }
            Ok(())
        }
        Some("add") => {
            simple(json!({"op": "favorite-add", "value": args[1..].join(" ")})).map(|_| ())
        }
        Some("remove") => {
            simple(json!({"op": "favorite-remove", "value": args[1..].join(" ")})).map(|_| ())
        }
        Some("auto") => {
            let on = match args.get(1).map(String::as_str) {
                Some("on") => true,
                Some("off") => false,
                _ => return Err("usage: xshare favorites auto on|off".into()),
            };
            simple(json!({"op": "auto-accept", "value": on})).map(|_| ())
        }
        Some(other) => Err(format!("unknown: favorites {other}")),
    }
}

fn run(args: &[String]) -> Result<(), String> {
    let cmd = args.first().map(String::as_str).unwrap_or("--help");
    let rest = if args.is_empty() { &[][..] } else { &args[1..] };
    match cmd {
        "daemon" => daemon::run().map_err(|e| e.to_string()),
        "agent" => agent::run().map_err(|e| e.to_string()),
        "list" => {
            let secs: u64 = rest.first().and_then(|s| s.parse().ok()).unwrap_or(3);
            let r = simple(json!({"op": "scan", "ms": secs * 1000}))?;
            print_devices(&r["devices"]);
            Ok(())
        }
        "send" => send(rest),
        "status" => status(),
        "accept" | "reject" => {
            let id = rest.first().and_then(|s| s.parse::<u64>().ok());
            simple(json!({"op": "respond", "id": id, "accept": cmd == "accept"})).map(|_| ())
        }
        "visibility" => {
            let v = match rest.first().map(String::as_str) {
                Some("off") => "off",
                Some("10min" | "temporary") => "temporary",
                Some("everyone" | "on") => "everyone",
                _ => return Err("usage: xshare visibility off|10min|everyone".into()),
            };
            simple(json!({"op": "visibility", "value": v})).map(|_| ())
        }
        "name" => simple(json!({"op": "alias", "value": rest.join(" ")})).map(|_| ()),
        "pin" => {
            let v = match rest.first().map(String::as_str) {
                Some("off") => Value::Null,
                Some(p) => json!(p),
                None => return Err("usage: xshare pin off|NUMBER".into()),
            };
            simple(json!({"op": "pin", "value": v})).map(|_| ())
        }
        "favorites" => favorites(rest),
        "--version" => {
            println!("xshare {}", env!("CARGO_PKG_VERSION"));
            Ok(())
        }
        "-h" | "--help" | "help" => {
            print!("{HELP}");
            Ok(())
        }
        other => Err(format!("unknown command {other} (xshare --help)")),
    }
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match run(&args) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("xshare: {e}");
            ExitCode::FAILURE
        }
    }
}
