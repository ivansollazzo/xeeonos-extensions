//! The words the user sees, in the languages of XeeonOS (English, Italian,
//! German, French, Spanish, Portuguese of Brazil): notifications and the
//! share via link page (`Text`, in the language of the user or of the
//! browser), and the window (`tr`, in the language of the process). The
//! name in the interface is "Sharing"; xshare is only the program's name.
//!
//! The translations are the files po/<language>.po, built into the program
//! (read once, at the first text): nothing to install, and the service, the
//! agent and the window always agree. After changing texts:
//! `tools/po-extract.py xshare po/xshare.pot src/*.rs window/src/*.rs` in
//! the XeeonOS repository, then msgmerge (docs/xshare.md).

use std::collections::HashMap;
use std::sync::OnceLock;

/// The translations, by language code (as po/LINGUAS names them).
const CATALOGS: &[(&str, &str)] = &[
    ("it", include_str!("../po/it.po")),
    ("de", include_str!("../po/de.po")),
    ("fr", include_str!("../po/fr.po")),
    ("es", include_str!("../po/es.po")),
    ("pt_BR", include_str!("../po/pt_BR.po")),
];

type Catalog = HashMap<String, String>;

fn catalogs() -> &'static HashMap<&'static str, Catalog> {
    static ALL: OnceLock<HashMap<&'static str, Catalog>> = OnceLock::new();
    ALL.get_or_init(|| CATALOGS.iter().map(|(l, po)| (*l, parse_po(po))).collect())
}

/// The catalog's code for a language: "pt_BR" for "pt-BR" or "pt_PT"
/// (the only Portuguese), "it" for "it_CH.UTF-8"; "" for English and for
/// languages without translations.
fn language_of(lang: &str) -> &'static str {
    let first = lang.split([',', ':', ';']).next().unwrap_or("").trim();
    let tag = first
        .split(['.', '@'])
        .next()
        .unwrap_or("")
        .replace('-', "_");
    let short = tag.split('_').next().unwrap_or("").to_lowercase();
    CATALOGS
        .iter()
        .map(|(l, _)| *l)
        .find(|l| l.eq_ignore_ascii_case(&tag))
        .or_else(|| {
            CATALOGS
                .iter()
                .map(|(l, _)| *l)
                .find(|l| l.split('_').next() == Some(short.as_str()))
        })
        .unwrap_or("")
}

/// The language of this process (LANGUAGE, LC_ALL, LC_MESSAGES, LANG).
fn process_language() -> &'static str {
    static LANG: OnceLock<&'static str> = OnceLock::new();
    LANG.get_or_init(|| {
        let var = |n: &str| std::env::var(n).ok().filter(|v| !v.is_empty());
        let Some(locale) = var("LC_ALL")
            .or_else(|| var("LC_MESSAGES"))
            .or_else(|| var("LANG"))
        else {
            return "";
        };
        if locale == "C" || locale == "POSIX" {
            return "";
        }
        language_of(&var("LANGUAGE").unwrap_or(locale))
    })
}

/// `text` in the language `lang` (a catalog code), or as it is.
fn tr_in(lang: &str, text: &str) -> String {
    catalogs()
        .get(lang)
        .and_then(|c| c.get(text))
        .cloned()
        .unwrap_or_else(|| text.to_string())
}

/// `text` in the language of this process (the window).
pub fn tr(text: &str) -> String {
    tr_in(process_language(), text)
}

/// The texts of a .po file: msgid -> msgstr, without the header, the
/// untranslated and the "fuzzy" ones.
fn parse_po(po: &str) -> Catalog {
    fn unquote(line: &str) -> String {
        let inner = line.trim().trim_start_matches('"').trim_end_matches('"');
        let mut out = String::new();
        let mut chars = inner.chars();
        while let Some(c) = chars.next() {
            if c != '\\' {
                out.push(c);
                continue;
            }
            match chars.next() {
                Some('n') => out.push('\n'),
                Some('t') => out.push('\t'),
                Some(other) => out.push(other),
                None => {}
            }
        }
        out
    }
    let mut texts = Catalog::new();
    for entry in po.split("\n\n") {
        let (mut id, mut text, mut fuzzy) = (String::new(), String::new(), false);
        let mut into: Option<&mut String> = None;
        for line in entry.lines() {
            if line.starts_with("#,") && line.contains("fuzzy") {
                fuzzy = true;
            } else if let Some(rest) = line.strip_prefix("msgid ") {
                id = unquote(rest);
                into = Some(&mut id);
            } else if let Some(rest) = line.strip_prefix("msgstr ") {
                text = unquote(rest);
                into = Some(&mut text);
            } else if line.starts_with('"')
                && let Some(s) = into.as_deref_mut()
            {
                s.push_str(&unquote(line));
            }
        }
        if !id.is_empty() && !text.is_empty() && !fuzzy {
            texts.insert(id, text);
        }
    }
    texts
}

#[derive(Clone, Copy)]
pub struct Text {
    lang: &'static str,
}

impl Text {
    /// For a language as the system names it ("it_IT.UTF-8") or as a
    /// browser does ("de-DE,de;q=0.9,en;q=0.8").
    pub fn new(lang: &str) -> Text {
        Text {
            lang: language_of(lang),
        }
    }
    /// In the language of this process (the window).
    pub fn current() -> Text {
        Text {
            lang: process_language(),
        }
    }
    /// The language of the page (`<html lang>`): "en" if not translated.
    pub fn code(&self) -> &'static str {
        if self.lang.is_empty() {
            "en"
        } else {
            self.lang
        }
    }
    fn tr(&self, text: &str) -> String {
        tr_in(self.lang, text)
    }
    /// A text without values: the catalogs live as long as the program.
    fn tr_word(&self, text: &'static str) -> &'static str {
        catalogs()
            .get(self.lang)
            .and_then(|c| c.get(text))
            .map_or(text, String::as_str)
    }
    pub fn app_name(&self) -> &'static str {
        self.tr_word("Sharing")
    }
    pub fn accept(&self) -> &'static str {
        self.tr_word("Accept")
    }
    pub fn reject(&self) -> &'static str {
        self.tr_word("Decline")
    }
    pub fn allow(&self) -> &'static str {
        self.tr_word("Allow")
    }
    pub fn cancel(&self) -> &'static str {
        self.tr_word("Cancel")
    }
    pub fn open(&self) -> &'static str {
        self.tr_word("Open")
    }
    pub fn copy(&self) -> &'static str {
        self.tr_word("Copy")
    }
    pub fn open_browser(&self) -> &'static str {
        self.tr_word("Open in Browser")
    }
    pub fn show_folder(&self) -> &'static str {
        self.tr_word("Show in Folder")
    }
    pub fn wants_one(&self, name: &str, size: &str) -> String {
        self.tr("Wants to send you {name} ({size})")
            .replace("{name}", name)
            .replace("{size}", size)
    }
    pub fn wants_many(&self, n: usize, size: &str) -> String {
        self.tr("Wants to send you {n} files ({size})")
            .replace("{n}", &n.to_string())
            .replace("{size}", size)
    }
    pub fn wants_download(&self, n: usize, size: &str) -> String {
        self.tr("Wants to download what you share via link ({files})")
            .replace("{files}", &self.files(n, size))
    }
    pub fn files(&self, n: usize, size: &str) -> String {
        match n {
            1 => self.tr("1 file · {size}").replace("{size}", size),
            _ => self
                .tr("{n} files · {size}")
                .replace("{n}", &n.to_string())
                .replace("{size}", size),
        }
    }
    pub fn waiting_for(&self, peer: &str) -> String {
        self.tr("Waiting for {peer}").replace("{peer}", peer)
    }
    pub fn waiting_body(&self, n: usize, size: &str) -> String {
        self.tr("{files} · they need to accept on their device")
            .replace("{files}", &self.files(n, size))
    }
    pub fn sending_to(&self, peer: &str) -> String {
        self.tr("Sending to {peer}").replace("{peer}", peer)
    }
    pub fn progress(&self, pct: u64, done: &str, total: &str) -> String {
        self.tr("{pct}% · {done} of {total}")
            .replace("{pct}", &pct.to_string())
            .replace("{done}", done)
            .replace("{total}", total)
    }
    pub fn sent_to(&self, peer: &str) -> String {
        self.tr("Sent to {peer}").replace("{peer}", peer)
    }
    pub fn text_sent_to(&self, peer: &str) -> String {
        self.tr("Text sent to {peer}").replace("{peer}", peer)
    }
    pub fn refused(&self, peer: &str) -> String {
        self.tr("{peer} declined").replace("{peer}", peer)
    }
    pub fn pin_needed(&self, peer: &str) -> String {
        self.tr("{peer} asks for a PIN").replace("{peer}", peer)
    }
    pub fn busy(&self, peer: &str) -> String {
        self.tr("{peer} is busy receiving").replace("{peer}", peer)
    }
    pub fn failed(&self, peer: &str) -> String {
        self.tr("Sending to {peer} failed").replace("{peer}", peer)
    }
    pub fn receive_failed(&self, peer: &str) -> String {
        self.tr("Receiving from {peer} failed")
            .replace("{peer}", peer)
    }
    pub fn receiving_from(&self, peer: &str) -> String {
        self.tr("Receiving from {peer}").replace("{peer}", peer)
    }
    pub fn receiving_body(&self, i: usize, n: usize, pct: u64) -> String {
        self.tr("file {i} of {n} · {pct}%")
            .replace("{i}", &i.to_string())
            .replace("{n}", &n.to_string())
            .replace("{pct}", &pct.to_string())
    }
    pub fn received_from(&self, n: usize, peer: &str) -> String {
        match n {
            1 => self
                .tr("Received 1 file from {peer}")
                .replace("{peer}", peer),
            _ => self
                .tr("Received {n} files from {peer}")
                .replace("{n}", &n.to_string())
                .replace("{peer}", peer),
        }
    }
    pub fn saved_in(&self, folder: &str, size: &str) -> String {
        self.tr("Saved in {folder} · {size}")
            .replace("{folder}", folder)
            .replace("{size}", size)
    }
    pub fn cancelled(&self) -> &'static str {
        self.tr_word("Transfer cancelled")
    }
    pub fn sent_you(&self, peer: &str, link: bool) -> String {
        if link {
            self.tr("{peer} sent you a link").replace("{peer}", peer)
        } else {
            self.tr("{peer} sent you a text").replace("{peer}", peer)
        }
    }
    // The page of a share via link (in a browser).
    pub fn web_title(&self, alias: &str) -> String {
        self.tr("Shared from {alias}").replace("{alias}", alias)
    }
    pub fn web_footer(&self) -> &'static str {
        self.tr_word("Sharing · compatible with LocalSend")
    }
    pub fn download(&self) -> &'static str {
        self.tr_word("Download")
    }
    pub fn web_pin(&self) -> &'static str {
        self.tr_word("Enter the PIN shown on the computer that shares.")
    }
    pub fn web_wrong_pin(&self) -> &'static str {
        self.tr_word("That PIN is not right.")
    }
    pub fn web_open(&self) -> &'static str {
        self.tr_word("Open")
    }
    pub fn web_nothing(&self) -> &'static str {
        self.tr_word("Nothing is being shared right now.")
    }
    pub fn web_refused(&self) -> &'static str {
        self.tr_word("The computer that shares declined.")
    }
}

/// "8.4 MB": decimal units, one decimal under 100.
pub fn size(bytes: u64, t: &Text) -> String {
    const UNITS: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    let mut v = bytes as f64;
    let mut u = 0;
    while v >= 1000.0 && u < UNITS.len() - 1 {
        v /= 1000.0;
        u += 1;
    }
    if u == 0 || v >= 100.0 {
        format!("{v:.0} {}", UNITS[u])
    } else {
        // Translators: the decimal separator, "." in English.
        let sep = t.tr_word("decimal-separator");
        let sep = if sep == "decimal-separator" { "." } else { sep };
        format!("{v:.1} {}", UNITS[u]).replace('.', sep)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes_read_like_the_mockups() {
        let t = Text::new("en_US.UTF-8");
        assert_eq!(size(8_400_000, &t), "8.4 MB");
        assert_eq!(size(512, &t), "512 B");
        assert_eq!(size(212_000_000, &t), "212 MB");
        assert_eq!(
            t.received_from(3, "Marco's iPhone"),
            "Received 3 files from Marco's iPhone"
        );
        assert_eq!(t.app_name(), "Sharing");
    }

    #[test]
    fn languages() {
        assert_eq!(language_of("it_IT.UTF-8"), "it");
        assert_eq!(language_of("de-DE,de;q=0.9,en;q=0.8"), "de");
        assert_eq!(language_of("pt-BR"), "pt_BR");
        assert_eq!(language_of("pt_PT.UTF-8"), "pt_BR");
        assert_eq!(language_of("en_US.UTF-8"), "");
        assert_eq!(language_of("nl_NL.UTF-8"), "");
        let it = Text::new("it_IT.UTF-8");
        assert_eq!(it.app_name(), "Condivisione");
        assert_eq!(it.received_from(3, "iPhone"), "Ricevuti 3 file da iPhone");
        assert_eq!(size(8_400_000, &it), "8,4 MB");
        assert_eq!(Text::new("fr-FR").accept(), "Accepter");
        // Every catalog: all its texts translated, the same placeholders.
        for (lang, po) in CATALOGS {
            let texts = parse_po(po);
            assert!(texts.len() > 100, "{lang}: {} texts", texts.len());
            for (from, to) in &texts {
                let holes = |s: &str| {
                    let mut h: Vec<String> = s
                        .split('{')
                        .skip(1)
                        .filter_map(|p| p.split_once('}').map(|(n, _)| n.to_string()))
                        .collect();
                    h.sort();
                    h.dedup();
                    h
                };
                assert_eq!(holes(from), holes(to), "{lang}: {from}");
            }
        }
    }
}
