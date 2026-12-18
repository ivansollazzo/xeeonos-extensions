//! The words of the notifications, in the user's language (Italian or
//! English for now). The name in the interface is "Condivisione" /
//! "Sharing"; xshare is only the name of the program.

#[derive(Clone, Copy)]
pub struct Text {
    it: bool,
}

impl Text {
    pub fn new(lang: &str) -> Text {
        Text {
            it: lang.starts_with("it"),
        }
    }
    fn pick<'a>(&self, it: &'a str, en: &'a str) -> &'a str {
        if self.it { it } else { en }
    }
    pub fn decimal(&self) -> char {
        if self.it { ',' } else { '.' }
    }
    pub fn app_name(&self) -> &'static str {
        if self.it { "Condivisione" } else { "Sharing" }
    }
    pub fn accept(&self) -> &'static str {
        if self.it { "Accetta" } else { "Accept" }
    }
    pub fn reject(&self) -> &'static str {
        if self.it { "Rifiuta" } else { "Decline" }
    }
    pub fn cancel(&self) -> &'static str {
        if self.it { "Annulla" } else { "Cancel" }
    }
    pub fn open(&self) -> &'static str {
        if self.it { "Apri" } else { "Open" }
    }
    pub fn show_folder(&self) -> &'static str {
        if self.it {
            "Mostra nella cartella"
        } else {
            "Show in folder"
        }
    }
    pub fn wants_one(&self, name: &str, size: &str) -> String {
        format!(
            "{} {name} ({size})",
            self.pick("Vuole inviarti", "Wants to send you")
        )
    }
    pub fn wants_many(&self, n: usize, size: &str) -> String {
        if self.it {
            format!("Vuole inviarti {n} file ({size})")
        } else {
            format!("Wants to send you {n} files ({size})")
        }
    }
    pub fn files(&self, n: usize, size: &str) -> String {
        match (self.it, n) {
            (true, _) => format!("{n} file · {size}"),
            (false, 1) => format!("1 file · {size}"),
            (false, _) => format!("{n} files · {size}"),
        }
    }
    pub fn waiting_for(&self, peer: &str) -> String {
        format!("{} {peer}", self.pick("In attesa di", "Waiting for"))
    }
    pub fn waiting_body(&self, n: usize, size: &str) -> String {
        format!(
            "{} · {}",
            self.files(n, size),
            self.pick(
                "deve accettare sul suo dispositivo",
                "they need to accept on their device"
            )
        )
    }
    pub fn sending_to(&self, peer: &str) -> String {
        format!("{} {peer}", self.pick("Invio a", "Sending to"))
    }
    pub fn progress(&self, pct: u64, done: &str, total: &str) -> String {
        format!("{pct}% · {done} {} {total}", self.pick("di", "of"))
    }
    pub fn sent_to(&self, peer: &str) -> String {
        format!("{} {peer}", self.pick("Inviato a", "Sent to"))
    }
    pub fn refused(&self, peer: &str) -> String {
        format!("{peer} {}", self.pick("ha rifiutato", "declined"))
    }
    pub fn pin_needed(&self, peer: &str) -> String {
        format!("{peer} {}", self.pick("chiede un PIN", "asks for a PIN"))
    }
    pub fn busy(&self, peer: &str) -> String {
        format!(
            "{peer} {}",
            self.pick("sta già ricevendo altro", "is busy receiving")
        )
    }
    pub fn failed(&self, peer: &str) -> String {
        format!(
            "{} {peer} {}",
            self.pick("Invio a", "Sending to"),
            self.pick("non riuscito", "failed")
        )
    }
    pub fn receiving_from(&self, peer: &str) -> String {
        format!("{} {peer}", self.pick("Ricezione da", "Receiving from"))
    }
    pub fn receiving_body(&self, i: usize, n: usize, pct: u64) -> String {
        if self.it {
            format!("{i} di {n} file · {pct}%")
        } else {
            format!("file {i} of {n} · {pct}%")
        }
    }
    pub fn received_from(&self, n: usize, peer: &str) -> String {
        match (self.it, n) {
            (true, 1) => format!("Ricevuto 1 file da {peer}"),
            (true, _) => format!("Ricevuti {n} file da {peer}"),
            (false, 1) => format!("Received 1 file from {peer}"),
            (false, _) => format!("Received {n} files from {peer}"),
        }
    }
    pub fn saved_in(&self, folder: &str, size: &str) -> String {
        format!("{} {folder} · {size}", self.pick("Salvati in", "Saved in"))
    }
    pub fn cancelled(&self) -> String {
        self.pick("Trasferimento annullato", "Transfer cancelled")
            .to_string()
    }
}

/// "8,4 MB" / "8.4 MB".
pub fn size(bytes: u64, t: &Text) -> String {
    const UNITS: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    let mut v = bytes as f64;
    let mut u = 0;
    while v >= 1000.0 && u < UNITS.len() - 1 {
        v /= 1000.0;
        u += 1;
    }
    let s = if u == 0 || v >= 100.0 {
        format!("{v:.0}")
    } else {
        format!("{v:.1}")
    };
    format!("{} {}", s.replace('.', &t.decimal().to_string()), UNITS[u])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes_read_like_the_mockups() {
        let it = Text::new("it_IT.UTF-8");
        let en = Text::new("en_US.UTF-8");
        assert_eq!(size(8_400_000, &it), "8,4 MB");
        assert_eq!(size(8_400_000, &en), "8.4 MB");
        assert_eq!(size(512, &it), "512 B");
        assert_eq!(size(212_000_000, &it), "212 MB");
        assert_eq!(
            it.received_from(3, "iPhone di Marco"),
            "Ricevuti 3 file da iPhone di Marco"
        );
        assert_eq!(en.app_name(), "Sharing");
    }
}
