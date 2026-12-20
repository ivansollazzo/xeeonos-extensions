//! The words the user sees (notifications, the share via link page), in
//! one place. English only for now; `Text::new` takes the user's language
//! so that more can be added here later without touching the callers. The
//! name in the interface is "Sharing"; xshare is only the program's name.

#[derive(Clone, Copy)]
pub struct Text {}

impl Text {
    pub fn new(_lang: &str) -> Text {
        Text {}
    }
    pub fn is_it(&self) -> bool {
        false
    }
    pub fn app_name(&self) -> &'static str {
        "Sharing"
    }
    pub fn accept(&self) -> &'static str {
        "Accept"
    }
    pub fn reject(&self) -> &'static str {
        "Decline"
    }
    pub fn allow(&self) -> &'static str {
        "Allow"
    }
    pub fn cancel(&self) -> &'static str {
        "Cancel"
    }
    pub fn open(&self) -> &'static str {
        "Open"
    }
    pub fn copy(&self) -> &'static str {
        "Copy"
    }
    pub fn open_browser(&self) -> &'static str {
        "Open in Browser"
    }
    pub fn show_folder(&self) -> &'static str {
        "Show in Folder"
    }
    pub fn wants_one(&self, name: &str, size: &str) -> String {
        format!("Wants to send you {name} ({size})")
    }
    pub fn wants_many(&self, n: usize, size: &str) -> String {
        format!("Wants to send you {n} files ({size})")
    }
    pub fn wants_download(&self, n: usize, size: &str) -> String {
        format!(
            "Wants to download what you share via link ({})",
            self.files(n, size)
        )
    }
    pub fn files(&self, n: usize, size: &str) -> String {
        match n {
            1 => format!("1 file · {size}"),
            _ => format!("{n} files · {size}"),
        }
    }
    pub fn waiting_for(&self, peer: &str) -> String {
        format!("Waiting for {peer}")
    }
    pub fn waiting_body(&self, n: usize, size: &str) -> String {
        format!(
            "{} · they need to accept on their device",
            self.files(n, size)
        )
    }
    pub fn sending_to(&self, peer: &str) -> String {
        format!("Sending to {peer}")
    }
    pub fn progress(&self, pct: u64, done: &str, total: &str) -> String {
        format!("{pct}% · {done} of {total}")
    }
    pub fn sent_to(&self, peer: &str) -> String {
        format!("Sent to {peer}")
    }
    pub fn text_sent_to(&self, peer: &str) -> String {
        format!("Text sent to {peer}")
    }
    pub fn refused(&self, peer: &str) -> String {
        format!("{peer} declined")
    }
    pub fn pin_needed(&self, peer: &str) -> String {
        format!("{peer} asks for a PIN")
    }
    pub fn busy(&self, peer: &str) -> String {
        format!("{peer} is busy receiving")
    }
    pub fn failed(&self, peer: &str) -> String {
        format!("Sending to {peer} failed")
    }
    pub fn receive_failed(&self, peer: &str) -> String {
        format!("Receiving from {peer} failed")
    }
    pub fn receiving_from(&self, peer: &str) -> String {
        format!("Receiving from {peer}")
    }
    pub fn receiving_body(&self, i: usize, n: usize, pct: u64) -> String {
        format!("file {i} of {n} · {pct}%")
    }
    pub fn received_from(&self, n: usize, peer: &str) -> String {
        match n {
            1 => format!("Received 1 file from {peer}"),
            _ => format!("Received {n} files from {peer}"),
        }
    }
    pub fn saved_in(&self, folder: &str, size: &str) -> String {
        format!("Saved in {folder} · {size}")
    }
    pub fn cancelled(&self) -> String {
        "Transfer cancelled".to_string()
    }
    pub fn sent_you(&self, peer: &str, link: bool) -> String {
        if link {
            format!("{peer} sent you a link")
        } else {
            format!("{peer} sent you a text")
        }
    }
    // The page of a share via link (in a browser).
    pub fn web_title(&self, alias: &str) -> String {
        format!("Shared from {alias}")
    }
    pub fn web_footer(&self) -> &'static str {
        "Sharing · compatible with LocalSend"
    }
    pub fn download(&self) -> &'static str {
        "Download"
    }
    pub fn web_pin(&self) -> &'static str {
        "Enter the PIN shown on the computer that shares."
    }
    pub fn web_wrong_pin(&self) -> &'static str {
        "That PIN is not right."
    }
    pub fn web_open(&self) -> &'static str {
        "Open"
    }
    pub fn web_nothing(&self) -> &'static str {
        "Nothing is being shared right now."
    }
    pub fn web_refused(&self) -> &'static str {
        "The computer that shares declined."
    }
}

/// "8.4 MB": decimal units, one decimal under 100.
pub fn size(bytes: u64, _t: &Text) -> String {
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
        format!("{v:.1} {}", UNITS[u])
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
}
