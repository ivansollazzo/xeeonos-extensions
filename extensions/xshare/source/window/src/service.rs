//! Talking to the service from the window: each call in a thread (the
//! socket blocks), the answer back in the main loop.

use gtk::gio;
use serde_json::Value;
use std::fs::File;
use xshare::client;

/// One question, one answer, off the main loop.
pub async fn call(msg: Value) -> Result<Value, String> {
    gio::spawn_blocking(move || client::simple(msg))
        .await
        .unwrap_or_else(|_| Err("the service did not answer".into()))
}

/// A long conversation (send, share via link): the first message with its
/// files; everything the service says comes through the channel, until it
/// closes the connection. The returned connection lets the window talk
/// (or hang up: drop it and call shutdown).
pub fn stream(
    msg: Value,
    files: Vec<File>,
) -> Result<(xshare::ipc::Conn, async_channel::Receiver<Value>), String> {
    let conn = client::open(&msg, &files)?;
    drop(files);
    let (tx, rx) = async_channel::unbounded();
    let reader = conn.clone();
    std::thread::spawn(move || {
        while let Ok(Some((m, _))) = reader.recv() {
            if tx.send_blocking(m).is_err() {
                break;
            }
        }
    });
    Ok((conn, rx))
}
