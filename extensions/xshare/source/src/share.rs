//! Share via link: files offered to anyone on the network who opens
//! http://<this computer>:53317 in a browser (no app needed), while the
//! window that shares them stays open. Also the download API of LocalSend
//! (prepare-download, download) for LocalSend apps.

use crate::i18n::{Text, size};
use crate::ipc::Conn;
use serde_json::{Value, json};
use std::collections::HashSet;
use std::fs::File;
use std::net::IpAddr;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU64};

pub struct SharedFile {
    pub name: String,
    pub size: u64,
    pub file: File,
}

pub struct Share {
    pub id: String,
    pub uid: u32,
    pub files: Vec<SharedFile>,
    pub pin: Mutex<Option<String>>,
    /// Ask the user before each new visitor downloads.
    pub confirm: AtomicBool,
    /// Visitors that may download (they passed the PIN and the question).
    pub approved: Mutex<HashSet<IpAddr>>,
    pub refused: Mutex<HashSet<IpAddr>>,
    pub downloads: AtomicU64,
    pub visitors: Mutex<Vec<String>>,
    /// The window that shares: events go there; closing it ends the share.
    pub events: Conn,
}

impl Share {
    pub fn total(&self) -> u64 {
        self.files.iter().map(|f| f.size).sum()
    }

    pub fn file_dto(&self, i: usize) -> Value {
        let f = &self.files[i];
        json!({"id": i.to_string(), "fileName": f.name, "size": f.size,
               "fileType": crate::daemon::mime(&f.name)})
    }
}

/// "iPhone (Safari)", "Windows (Edge)": who opened the link, from the
/// browser's User-Agent.
pub fn visitor(user_agent: &str) -> String {
    let ua = user_agent;
    let device = if ua.contains("iPhone") {
        "iPhone"
    } else if ua.contains("iPad") {
        "iPad"
    } else if ua.contains("Android") {
        "Android"
    } else if ua.contains("Windows") {
        "Windows"
    } else if ua.contains("Mac OS X") || ua.contains("Macintosh") {
        "Mac"
    } else if ua.contains("CrOS") {
        "ChromeOS"
    } else if ua.contains("Linux") {
        "Linux"
    } else {
        "?"
    };
    let browser = if ua.contains("Edg/") {
        "Edge"
    } else if ua.contains("Firefox/") || ua.contains("FxiOS") {
        "Firefox"
    } else if ua.contains("OPR/") {
        "Opera"
    } else if ua.contains("Chrome/") || ua.contains("CriOS") {
        "Chrome"
    } else if ua.contains("Safari/") {
        "Safari"
    } else if ua.contains("curl/") {
        "curl"
    } else {
        ""
    };
    if browser.is_empty() {
        device.to_string()
    } else {
        format!("{device} ({browser})")
    }
}

/// Text for HTML.
pub fn esc(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#39;")
}

const STYLE: &str = "
:root{color-scheme:light dark;--bg:#fafafa;--card:#fff;--fg:#18181b;--dim:#71717a;--line:#e4e4e7;--accent:#6f8396}
@media(prefers-color-scheme:dark){:root{--bg:#18181b;--card:#232326;--fg:#fafafa;--dim:#a1a1aa;--line:#34343a}}
*{box-sizing:border-box}body{margin:0;background:var(--bg);color:var(--fg);font:16px/1.45 system-ui,-apple-system,'Segoe UI',sans-serif}
main{max-width:560px;margin:0 auto;padding:40px 20px}
h1{font-size:22px;margin:0 0 4px}p.sub{margin:0 0 24px;color:var(--dim)}
.card{background:var(--card);border:1px solid var(--line);border-radius:14px;overflow:hidden}
.row{display:flex;align-items:center;gap:14px;padding:14px 16px;border-top:1px solid var(--line)}
.row:first-child{border-top:0}.name{flex:1;min-width:0}.name b{display:block;font-weight:600;overflow:hidden;text-overflow:ellipsis;white-space:nowrap}
.name span{color:var(--dim);font-size:14px}
a.btn,button{background:var(--accent);color:#fff;border:0;border-radius:999px;padding:8px 18px;font:600 15px system-ui,sans-serif;text-decoration:none;cursor:pointer}
input{font:600 22px ui-monospace,monospace;letter-spacing:6px;text-align:center;width:100%;padding:12px;border:1px solid var(--line);border-radius:12px;background:var(--card);color:var(--fg);margin:0 0 14px}
footer{margin-top:28px;color:var(--dim);font-size:13px;text-align:center}
";

fn page(t: &Text, title: &str, sub: &str, body: &str) -> String {
    format!(
        "<!DOCTYPE html><html lang=\"{}\"><head><meta charset=\"utf-8\"><meta name=\"viewport\" content=\"width=device-width,initial-scale=1\"><title>{}</title><style>{STYLE}</style></head><body><main><h1>{}</h1><p class=\"sub\">{}</p>{body}<footer>{}</footer></main></body></html>",
        if t.is_it() { "it" } else { "en" },
        esc(title),
        esc(title),
        esc(sub),
        esc(t.web_footer())
    )
}

/// The page with the files (and their links).
pub fn files_page(t: &Text, alias: &str, share: &Share, pin: Option<&str>) -> String {
    let mut rows = String::new();
    for (i, f) in share.files.iter().enumerate() {
        let mut link = format!(
            "/api/localsend/v2/download?sessionId={}&fileId={i}",
            crate::http::encode(&share.id)
        );
        if let Some(p) = pin {
            link.push_str(&format!("&pin={}", crate::http::encode(p)));
        }
        rows.push_str(&format!(
            "<div class=\"row\"><div class=\"name\"><b>{}</b><span>{}</span></div><a class=\"btn\" href=\"{}\" download>{}</a></div>",
            esc(&f.name),
            esc(&size(f.size, t)),
            esc(&link),
            esc(t.download())
        ));
    }
    page(
        t,
        &t.web_title(alias),
        &t.files(share.files.len(), &size(share.total(), t)),
        &format!("<div class=\"card\">{rows}</div>"),
    )
}

pub fn pin_page(t: &Text, alias: &str, wrong: bool) -> String {
    let note = if wrong { t.web_wrong_pin() } else { "" };
    page(
        t,
        &t.web_title(alias),
        &format!("{} {note}", t.web_pin()),
        &format!(
            "<form method=\"get\" action=\"/\"><input name=\"pin\" inputmode=\"numeric\" autocomplete=\"off\" autofocus><button type=\"submit\">{}</button></form>",
            esc(t.web_open())
        ),
    )
}

pub fn message_page(t: &Text, alias: &str, msg: &str) -> String {
    page(t, &t.web_title(alias), msg, "")
}

/// A share in use, for the window: its state now.
pub fn state(share: &Share) -> Value {
    json!({"event": "share",
           "downloads": share.downloads.load(std::sync::atomic::Ordering::SeqCst),
           "visitors": *share.visitors.lock().unwrap()})
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn visitors_by_browser() {
        assert_eq!(
            visitor(
                "Mozilla/5.0 (iPhone; CPU iPhone OS 18_0 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/18.0 Mobile/15E148 Safari/604.1"
            ),
            "iPhone (Safari)"
        );
        assert_eq!(
            visitor(
                "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0 Safari/537.36 Edg/131.0"
            ),
            "Windows (Edge)"
        );
        assert_eq!(visitor("curl/8.11"), "? (curl)");
        assert_eq!(esc("<a href='x'>&"), "&lt;a href=&#39;x&#39;&gt;&amp;");
    }
}
