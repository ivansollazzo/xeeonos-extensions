//! What the command line and the window share: talking to the service
//! (/run/xshare/socket) and the files to send, opened by the user.

use crate::ipc::{self, Conn};
use serde_json::Value;
use std::fs::File;
use std::os::fd::AsRawFd;
use std::path::Path;

pub use crate::ipc::MAX_FILES;

/// A connection to the service, with a message (and open files) sent. The
/// files go with the names in msg["files"], in as many messages as it
/// takes (a folder can be thousands of files).
pub fn open(msg: &Value, fds: &[File]) -> Result<Conn, String> {
    let conn = Conn::connect(ipc::SOCKET).map_err(|e| {
        format!("cannot reach the Sharing service ({e}); is xshared.service running?")
    })?;
    let raw: Vec<i32> = fds.iter().map(|f| f.as_raw_fd()).collect();
    if raw.is_empty() {
        conn.send(msg)
    } else {
        let names: Vec<String> = msg["files"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|n| n.as_str().map(String::from))
            .collect();
        conn.send_request(msg, &names, &raw)
    }
    .map_err(|e| e.to_string())?;
    Ok(conn)
}

/// One question, one answer.
pub fn ask(msg: &Value) -> Result<Value, String> {
    let conn = open(msg, &[])?;
    let (answer, _) = conn
        .recv()
        .map_err(|e| e.to_string())?
        .ok_or("the service closed the connection")?;
    Ok(answer)
}

/// One question; the answer when it says "ok", its error otherwise.
pub fn simple(msg: Value) -> Result<Value, String> {
    let answer = ask(&msg)?;
    if answer["ok"].as_bool() == Some(true) {
        Ok(answer)
    } else {
        Err(answer["error"].as_str().unwrap_or("failed").to_string())
    }
}

/// Files to send: a folder is sent whole, each file named by its path
/// inside the folder ("Trip/day 1/x.jpg"), as LocalSend does.
pub fn collect(path: &Path, prefix: &str, out: &mut Vec<(String, File)>) -> Result<(), String> {
    ipc::raise_open_files_limit();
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
