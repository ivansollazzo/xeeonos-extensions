//! The history of transfers (the window's clock button): kept by the
//! service in its state directory (/var/lib/xshare/history.json), each
//! entry for one user (uid), newest last; only the user's own are shown.

use crate::config;
use serde_json::{Value, json};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

/// Entries kept, all users together.
const KEEP: usize = 300;

pub struct History {
    path: PathBuf,
    list: Mutex<Vec<Value>>,
}

/// One transfer, as the history keeps it.
pub struct Entry<'a> {
    pub uid: u32,
    /// "in" or "out".
    pub direction: &'a str,
    /// received, sent, refused, failed, cancelled, text.
    pub state: &'a str,
    /// The other device (or devices, for a send to several).
    pub peer: &'a str,
    /// The names, as they were sent.
    pub names: Vec<String>,
    pub size: u64,
    /// Where they are now (received files), for "show in folder".
    pub paths: Vec<String>,
    /// The text or link, for a text.
    pub text: Option<String>,
}

impl History {
    pub fn load(dir: &Path) -> History {
        let path = dir.join("history.json");
        let list = std::fs::read(&path)
            .ok()
            .and_then(|b| serde_json::from_slice::<Value>(&b).ok())
            .and_then(|v| v.as_array().cloned())
            .unwrap_or_default();
        History {
            path,
            list: Mutex::new(list),
        }
    }

    fn save(&self, list: &[Value]) -> io::Result<()> {
        let tmp = self.path.with_extension("json.new");
        std::fs::write(&tmp, serde_json::to_vec(list)?)?;
        std::fs::rename(tmp, &self.path)
    }

    pub fn add(&self, e: Entry) -> Value {
        let mut list = self.list.lock().unwrap();
        let id = list
            .iter()
            .filter_map(|v| v["id"].as_u64())
            .max()
            .unwrap_or(0)
            + 1;
        let count = e.names.len();
        let v = json!({
            "id": id,
            "time": config::now(),
            "uid": e.uid,
            "direction": e.direction,
            "state": e.state,
            "peer": e.peer,
            "names": e.names.into_iter().take(20).collect::<Vec<_>>(),
            "count": count,
            "size": e.size,
            "paths": e.paths.into_iter().take(20).collect::<Vec<_>>(),
            "text": e.text,
        });
        list.push(v.clone());
        let extra = list.len().saturating_sub(KEEP);
        list.drain(..extra);
        if let Err(err) = self.save(&list) {
            crate::log!("history: {err}");
        }
        v
    }

    /// The entries of one user (root: all), newest first.
    pub fn of(&self, uid: u32) -> Vec<Value> {
        let list = self.list.lock().unwrap();
        list.iter()
            .rev()
            .filter(|v| uid == 0 || v["uid"].as_u64() == Some(uid as u64))
            .cloned()
            .collect()
    }

    pub fn get(&self, uid: u32, id: u64) -> Option<Value> {
        self.of(uid)
            .into_iter()
            .find(|v| v["id"].as_u64() == Some(id))
    }

    /// Forget the entries of one user (root: all).
    pub fn clear(&self, uid: u32) -> io::Result<()> {
        let mut list = self.list.lock().unwrap();
        list.retain(|v| uid != 0 && v["uid"].as_u64() != Some(uid as u64));
        self.save(&list)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_user_sees_their_own() {
        let dir = std::env::temp_dir().join(format!("xshare-history-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let h = History::load(&dir);
        let entry = |uid, peer| Entry {
            uid,
            direction: "in",
            state: "received",
            peer,
            names: vec!["a.jpg".into(), "b.jpg".into()],
            size: 10,
            paths: vec![],
            text: None,
        };
        h.add(entry(1000, "Phone"));
        h.add(entry(1001, "Tablet"));
        h.add(entry(1000, "Laptop"));
        let mine = h.of(1000);
        assert_eq!(mine.len(), 2);
        assert_eq!(mine[0]["peer"], "Laptop");
        assert_eq!(mine[0]["count"], 2);
        assert_eq!(h.of(0).len(), 3);
        let again = History::load(&dir);
        assert_eq!(again.of(1001).len(), 1);
        again.clear(1000).unwrap();
        assert_eq!(again.of(0).len(), 1);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
