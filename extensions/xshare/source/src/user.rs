//! The settings of one user (not of the device): where received files go.
//! ~/.config/xshare/settings.json, read by the agent, written by the window.

use serde_json::{Value, json};
use std::path::PathBuf;

fn home() -> PathBuf {
    PathBuf::from(std::env::var("HOME").unwrap_or_else(|_| "/".into()))
}

fn config_dir() -> PathBuf {
    std::env::var("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|_| home().join(".config"))
}

fn settings_path() -> PathBuf {
    config_dir().join("xshare").join("settings.json")
}

fn settings() -> Value {
    std::fs::read(settings_path())
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_else(|| json!({}))
}

/// The user's Downloads folder (xdg-user-dirs).
pub fn downloads() -> PathBuf {
    let home = home();
    let mut dir = home.join("Downloads");
    if let Ok(text) = std::fs::read_to_string(config_dir().join("user-dirs.dirs")) {
        for line in text.lines() {
            if let Some(v) = line.strip_prefix("XDG_DOWNLOAD_DIR=") {
                let v = v.trim().trim_matches('"');
                let v = v.replace("$HOME", &home.to_string_lossy());
                if !v.is_empty() && v != home.to_string_lossy() {
                    dir = PathBuf::from(v);
                }
            }
        }
    }
    dir
}

/// Where received files go: the folder the user chose, else Downloads.
pub fn folder() -> PathBuf {
    settings()["folder"]
        .as_str()
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .unwrap_or_else(downloads)
}

pub fn set_folder(path: &std::path::Path) -> std::io::Result<()> {
    let mut s = settings();
    s["folder"] = json!(path.to_string_lossy());
    let p = settings_path();
    std::fs::create_dir_all(p.parent().unwrap())?;
    std::fs::write(p, serde_json::to_vec_pretty(&s)?)
}

/// Something done once per user (a marker file in ~/.local/state/xshare).
/// Whether `once(name)` already happened.
pub fn done(name: &str) -> bool {
    marker(name).exists()
}

fn marker(name: &str) -> PathBuf {
    std::env::var("XDG_STATE_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|_| home().join(".local/state"))
        .join("xshare")
        .join(name)
}

pub fn once(name: &str) -> bool {
    let mark = marker(name);
    if mark.exists() {
        return false;
    }
    mark.parent()
        .is_some_and(|d| std::fs::create_dir_all(d).is_ok())
        && std::fs::write(mark, b"").is_ok()
}
