//! xshare: "Sharing" of XeeonOS. See Cargo.toml for the
//! roles, docs/xshare.md for the whole picture. The library is shared by the
//! program `xshare` (service, agent, command line) and the window
//! (`xshare-window`, window/).

pub mod agent;
pub mod client;
pub mod config;
pub mod daemon;
pub mod history;
pub mod http;
pub mod i18n;
pub mod ipc;
pub mod net;
pub mod proto;
pub mod share;
pub mod tls;
pub mod user;

/// A line for the journal (stderr of the services).
#[macro_export]
macro_rules! log {
    ($($arg:tt)*) => { eprintln!($($arg)*) };
}
