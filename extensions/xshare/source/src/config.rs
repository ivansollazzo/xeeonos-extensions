//! The settings of this device, kept by the daemon in its state directory
//! (/var/lib/xshare/config.json): one device, one identity, whoever is at
//! the computer.

use serde_json::{Value, json};
use std::io;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

pub const DEFAULT_PORT: u16 = 53317;
/// "Everyone for 10 minutes".
pub const TEMPORARY_SECS: u64 = 600;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Visibility {
    /// Nobody can send to this device (it can still send).
    Off,
    /// Everyone on the network, until a time, then Off.
    Temporary(u64),
    /// Everyone on the network (always asks, except trusted devices).
    Everyone,
}

impl Visibility {
    pub fn name(self) -> &'static str {
        match self {
            Visibility::Off => "off",
            Visibility::Temporary(_) => "temporary",
            Visibility::Everyone => "everyone",
        }
    }
    /// What it is now: a temporary one that has run out is Off.
    pub fn now(self) -> Visibility {
        match self {
            Visibility::Temporary(until) if until <= now() => Visibility::Off,
            v => v,
        }
    }
    pub fn open(self) -> bool {
        self.now() != Visibility::Off
    }
}

/// A device whose files are saved right away, without a question and
/// without the PIN. Known by its fingerprint (the SHA-256 of its
/// certificate), never by its name: anyone can take a name, while the
/// fingerprint is proven by the certificate the sender presents.
#[derive(Clone, Debug, PartialEq)]
pub struct Trusted {
    pub fingerprint: String,
    pub alias: String,
    /// "192.168.1.40:53317" for a device added by hand (by its address):
    /// looked up there, as it may not answer the discovery.
    pub address: Option<String>,
}

#[derive(Clone, Debug)]
pub struct Config {
    pub alias: String,
    pub visibility: Visibility,
    pub pin: Option<String>,
    pub trusted: Vec<Trusted>,
    pub port: u16,
    /// Also look for devices address by address (each /24 of this computer),
    /// for networks that block multicast.
    pub scan_subnet: bool,
}

pub fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// The name of the computer people gave it (PRETTY_HOSTNAME), or its host name.
pub fn default_alias() -> String {
    if let Ok(info) = std::fs::read_to_string("/etc/machine-info") {
        for line in info.lines() {
            if let Some(v) = line.strip_prefix("PRETTY_HOSTNAME=") {
                let v = v.trim().trim_matches('"').trim_matches('\'');
                if !v.is_empty() {
                    return v.to_string();
                }
            }
        }
    }
    std::fs::read_to_string("/proc/sys/kernel/hostname")
        .map(|h| h.trim().to_string())
        .ok()
        .filter(|h| !h.is_empty())
        .unwrap_or_else(|| "XeeonOS".to_string())
}

impl Default for Config {
    fn default() -> Self {
        Config {
            alias: default_alias(),
            visibility: Visibility::Everyone,
            pin: None,
            trusted: Vec::new(),
            port: DEFAULT_PORT,
            scan_subnet: false,
        }
    }
}

impl Config {
    pub fn path(dir: &Path) -> PathBuf {
        dir.join("config.json")
    }

    pub fn load(dir: &Path) -> Config {
        let mut c = Config::default();
        let Ok(text) = std::fs::read_to_string(Config::path(dir)) else {
            return c;
        };
        let Ok(v) = serde_json::from_str::<Value>(&text) else {
            return c;
        };
        if let Some(a) = v["alias"].as_str().filter(|a| !a.trim().is_empty()) {
            c.alias = a.to_string();
        }
        c.visibility = match v["visibility"].as_str() {
            Some("off") => Visibility::Off,
            Some("temporary") => Visibility::Temporary(v["until"].as_u64().unwrap_or(0)),
            _ => Visibility::Everyone,
        };
        c.pin = v["pin"].as_str().filter(|p| valid_pin(p)).map(String::from);
        if let Some(list) = v["trusted"].as_array() {
            for f in list {
                if let Some(fp) = f["fingerprint"].as_str() {
                    c.trusted.push(Trusted {
                        fingerprint: fp.to_string(),
                        alias: f["alias"].as_str().unwrap_or("").to_string(),
                        address: f["address"].as_str().map(String::from),
                    });
                }
            }
        }
        c.scan_subnet = v["scanSubnet"].as_bool().unwrap_or(false);
        if let Some(p) = v["port"].as_u64().filter(|p| (1024..=65535).contains(p)) {
            c.port = p as u16;
        }
        c
    }

    pub fn to_json(&self) -> Value {
        let until = match self.visibility {
            Visibility::Temporary(u) => Some(u),
            _ => None,
        };
        json!({
            "alias": self.alias,
            "visibility": self.visibility.name(),
            "until": until,
            "pin": self.pin,
            "trusted": self.trusted_json(),
            "port": self.port,
            "scanSubnet": self.scan_subnet,
        })
    }

    pub fn save(&self, dir: &Path) -> io::Result<()> {
        let tmp = dir.join("config.json.new");
        std::fs::write(&tmp, serde_json::to_vec_pretty(&self.to_json())?)?;
        std::fs::rename(tmp, Config::path(dir))
    }

    /// Is this fingerprint one of the trusted devices (hex, any case).
    pub fn is_trusted(&self, fingerprint: &str) -> bool {
        !fingerprint.is_empty()
            && self
                .trusted
                .iter()
                .any(|f| f.fingerprint.eq_ignore_ascii_case(fingerprint))
    }

    pub fn trusted_json(&self) -> Vec<Value> {
        self.trusted
            .iter()
            .map(|f| json!({"fingerprint": f.fingerprint, "alias": f.alias, "address": f.address}))
            .collect()
    }
}

pub fn valid_pin(p: &str) -> bool {
    (4..=12).contains(&p.len()) && p.bytes().all(|c| c.is_ascii_digit())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn saved_settings_come_back() {
        let dir = std::env::temp_dir().join(format!("xshare-config-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut c = Config {
            alias: "Office laptop".into(),
            visibility: Visibility::Temporary(now() + 60),
            pin: Some("481207".into()),
            ..Default::default()
        };
        c.trusted.push(Trusted {
            fingerprint: "AB".into(),
            alias: "iPhone".into(),
            address: None,
        });
        c.save(&dir).unwrap();
        let d = Config::load(&dir);
        assert_eq!(d.alias, "Office laptop");
        assert_eq!(d.visibility, c.visibility);
        assert!(d.visibility.open());
        assert_eq!(d.pin.as_deref(), Some("481207"));
        assert!(d.is_trusted("AB"));
        assert!(d.is_trusted("ab"));
        assert!(!d.is_trusted("CD"));
        assert!(!d.is_trusted(""));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn temporary_runs_out() {
        assert_eq!(Visibility::Temporary(1).now(), Visibility::Off);
        assert!(!Visibility::Off.open());
        assert!(Visibility::Everyone.open());
    }

    #[test]
    fn pins_are_digits() {
        assert!(valid_pin("481207"));
        assert!(!valid_pin("12"));
        assert!(!valid_pin("12ab56"));
    }
}
