//! The LocalSend protocol v2 (https://github.com/localsend/protocol): the
//! device information every message carries, and the names of the routes.
//! The protocol and its specification are the LocalSend project's
//! (https://localsend.org); this is our own implementation of it.

use serde_json::{Value, json};
use std::net::IpAddr;

pub const VERSION: &str = "2.1";
pub const MULTICAST: [u8; 4] = [224, 0, 0, 167];
pub const API: &str = "/api/localsend/v2";

/// A device seen on the network.
#[derive(Clone, Debug, PartialEq)]
pub struct Device {
    pub alias: String,
    pub model: Option<String>,
    pub kind: String,
    pub fingerprint: String,
    pub ip: IpAddr,
    pub port: u16,
    pub https: bool,
    pub seen: u64,
}

impl Device {
    /// From the JSON of an announcement, a /register or an /info; `ip` is
    /// where it came from (never what it says about itself).
    pub fn from_info(v: &Value, ip: IpAddr, default_port: u16, seen: u64) -> Option<Device> {
        let alias = v["alias"].as_str()?.trim();
        if alias.is_empty() {
            return None;
        }
        let port = v["port"]
            .as_u64()
            .filter(|p| (1..=65535).contains(p))
            .map(|p| p as u16)
            .unwrap_or(default_port);
        Some(Device {
            alias: clean_text(alias, 64),
            model: v["deviceModel"].as_str().map(|m| clean_text(m, 64)),
            kind: match v["deviceType"].as_str() {
                Some(k @ ("mobile" | "desktop" | "web" | "headless" | "server")) => k.to_string(),
                _ => "desktop".to_string(),
            },
            fingerprint: clean_text(v["fingerprint"].as_str().unwrap_or(""), 128),
            ip,
            port,
            https: v["protocol"].as_str() != Some("http"),
            seen,
        })
    }

    pub fn to_json(&self) -> Value {
        json!({
            "alias": self.alias,
            "deviceModel": self.model,
            "deviceType": self.kind,
            "fingerprint": self.fingerprint,
            "ip": self.ip.to_string(),
            "port": self.port,
            "protocol": if self.https { "https" } else { "http" },
        })
    }
}

/// What this device says about itself.
pub fn info(alias: &str, fingerprint: &str, port: u16, announce: Option<bool>) -> Value {
    let mut v = json!({
        "alias": alias,
        "version": VERSION,
        "deviceModel": os_name(),
        "deviceType": "desktop",
        "fingerprint": fingerprint,
        "port": port,
        "protocol": "https",
        "download": false,
    });
    if let Some(a) = announce {
        v["announce"] = json!(a);
    }
    v
}

/// NAME of /etc/os-release ("XeeonOS"), shown under our name on the others.
pub fn os_name() -> String {
    std::fs::read_to_string("/etc/os-release")
        .ok()
        .and_then(|t| {
            t.lines().find_map(|l| {
                l.strip_prefix("NAME=")
                    .map(|v| v.trim_matches('"').to_string())
            })
        })
        .unwrap_or_else(|| "Linux".to_string())
}

/// Text from the network for a notification: no control characters, not
/// longer than `max` characters.
pub fn clean_text(s: &str, max: usize) -> String {
    s.chars().filter(|c| !c.is_control()).take(max).collect()
}

/// A file name from the network made safe: the parts of a relative path
/// (folders sent whole), never absolute, never "..", no control characters.
pub fn safe_relative_path(name: &str) -> Vec<String> {
    let parts: Vec<String> = name
        .split(['/', '\\'])
        .map(|p| clean_text(p, 255))
        .map(|p| p.trim().to_string())
        .filter(|p| !p.is_empty() && p != "." && p != "..")
        .collect();
    if parts.is_empty() {
        vec!["file".to_string()]
    } else {
        parts
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_from_the_network_stay_inside() {
        assert_eq!(safe_relative_path("../../etc/passwd"), ["etc", "passwd"]);
        assert_eq!(safe_relative_path("/abs/x.jpg"), ["abs", "x.jpg"]);
        assert_eq!(safe_relative_path("a\\..\\b.txt"), ["a", "b.txt"]);
        assert_eq!(safe_relative_path(".."), ["file"]);
        assert_eq!(safe_relative_path("ok\u{7}.png"), ["ok.png"]);
    }

    #[test]
    fn device_from_announcement() {
        let v = json!({"alias": "iPhone di Marco", "deviceType": "mobile", "fingerprint": "F",
                       "port": 53318, "protocol": "https", "announce": true});
        let d = Device::from_info(&v, "192.168.1.5".parse().unwrap(), 53317, 1).unwrap();
        assert_eq!(d.alias, "iPhone di Marco");
        assert_eq!(d.kind, "mobile");
        assert_eq!(d.port, 53318);
        assert!(d.https);
        let odd = json!({"alias": "x", "deviceType": "toaster"});
        assert_eq!(
            Device::from_info(&odd, d.ip, 53317, 1).unwrap().kind,
            "desktop"
        );
        assert!(Device::from_info(&json!({"alias": " "}), d.ip, 1, 1).is_none());
    }
}
