//! The local socket between the daemon, its agents and the command line:
//! one JSON object per packet (SOCK_SEQPACKET keeps the boundaries), with
//! file descriptors beside it when a file changes hands (SCM_RIGHTS), and
//! the peer's user id from the kernel (SO_PEERCRED), never from the message.

use nix::sys::socket::{
    AddressFamily, Backlog, ControlMessage, ControlMessageOwned, MsgFlags, SockFlag, SockType,
    UnixAddr, accept, bind, connect, getsockopt, listen, recvmsg, sendmsg, socket, sockopt,
};
use serde_json::Value;
use std::io::{self, IoSlice, IoSliceMut};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd};
use std::sync::Arc;

/// Where the daemon listens (RuntimeDirectory=xshare of xshared.service).
pub const SOCKET: &str = "/run/xshare/socket";

/// The largest message: metadata only, the files travel as descriptors.
const MAX_MESSAGE: usize = 256 * 1024;

/// Most descriptors the kernel lets one message carry (SCM_MAX_FD).
const MAX_FDS: usize = 253;

/// Files one message brings: a folder with more is sent in several
/// messages (see `send_request`), and their names stay well under
/// MAX_MESSAGE and the socket's buffer.
pub const FILES_PER_MESSAGE: usize = 100;

/// Most files in one send or share.
pub const MAX_FILES: usize = 10_000;

fn err(e: nix::Error) -> io::Error {
    io::Error::from_raw_os_error(e as i32)
}

/// One end of a connection; clones share the socket (one thread may read
/// while others write).
#[derive(Clone)]
pub struct Conn(Arc<OwnedFd>);

impl Conn {
    pub fn connect(path: &str) -> io::Result<Conn> {
        let fd = socket(
            AddressFamily::Unix,
            SockType::SeqPacket,
            SockFlag::SOCK_CLOEXEC,
            None,
        )
        .map_err(err)?;
        connect(fd.as_raw_fd(), &UnixAddr::new(path).map_err(err)?).map_err(err)?;
        Ok(Conn(Arc::new(fd)))
    }

    pub fn send(&self, msg: &Value) -> io::Result<()> {
        self.send_fds(msg, &[])
    }

    pub fn send_fds(&self, msg: &Value, fds: &[RawFd]) -> io::Result<()> {
        let data = msg.to_string();
        if data.len() > MAX_MESSAGE {
            return Err(io::Error::other("message too large"));
        }
        let iov = [IoSlice::new(data.as_bytes())];
        let rights = [ControlMessage::ScmRights(fds)];
        let cmsgs: &[ControlMessage] = if fds.is_empty() { &[] } else { &rights };
        sendmsg::<()>(
            self.0.as_raw_fd(),
            &iov,
            cmsgs,
            MsgFlags::MSG_NOSIGNAL,
            None,
        )
        .map_err(err)?;
        Ok(())
    }

    /// The next message and the descriptors that came with it; None when
    /// the other end has gone.
    pub fn recv(&self) -> io::Result<Option<(Value, Vec<OwnedFd>)>> {
        let mut buf = vec![0u8; MAX_MESSAGE];
        let mut space = nix::cmsg_space!([RawFd; MAX_FDS]);
        let (len, fds) = {
            let mut iov = [IoSliceMut::new(&mut buf)];
            let msg = recvmsg::<()>(
                self.0.as_raw_fd(),
                &mut iov,
                Some(&mut space),
                MsgFlags::MSG_CMSG_CLOEXEC,
            )
            .map_err(err)?;
            let mut fds = Vec::new();
            // More descriptors than the space: the kernel dropped the rest
            // (MSG_CTRUNC), and the message no longer matches its files.
            let cmsgs = msg.cmsgs().map_err(|_| {
                io::Error::new(io::ErrorKind::InvalidData, "too many files in one message")
            })?;
            for c in cmsgs {
                if let ControlMessageOwned::ScmRights(list) = c {
                    for fd in list {
                        // SAFETY: the kernel just gave us this descriptor; we own it now.
                        fds.push(unsafe { OwnedFd::from_raw_fd(fd) });
                    }
                }
            }
            (msg.bytes, fds)
        };
        if len == 0 {
            return Ok(None);
        }
        let value = serde_json::from_slice(&buf[..len])
            .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
        Ok(Some((value, fds)))
    }

    /// A request with its files, in as many messages as it takes: the
    /// first one is `msg` with the first names in "files" and their number
    /// in "count", then {"files": [...]} with the next names, each message
    /// with the descriptors of its names. `recv_request` puts it together.
    pub fn send_request(&self, msg: &Value, names: &[String], fds: &[RawFd]) -> io::Result<()> {
        if names.len() != fds.len() || names.len() > MAX_FILES {
            return Err(io::Error::other("bad list of files"));
        }
        let mut first = msg.clone();
        let mut chunks = names
            .chunks(FILES_PER_MESSAGE)
            .zip(fds.chunks(FILES_PER_MESSAGE));
        let (n, f) = chunks.next().unwrap_or((&[], &[]));
        first["files"] = serde_json::json!(n);
        first["count"] = serde_json::json!(names.len());
        self.send_fds(&first, f)?;
        for (n, f) in chunks {
            self.send_fds(&serde_json::json!({ "files": n }), f)?;
        }
        Ok(())
    }

    /// A request as `send_request` sent it, its files all together; a
    /// message without "count" is a request on its own.
    pub fn recv_request(&self) -> io::Result<Option<(Value, Vec<OwnedFd>)>> {
        let Some((mut msg, mut fds)) = self.recv()? else {
            return Ok(None);
        };
        let bad = || io::Error::new(io::ErrorKind::InvalidData, "bad list of files");
        let count = msg["count"].as_u64().unwrap_or(0) as usize;
        if count > MAX_FILES {
            return Err(io::Error::other(format!(
                "at most {MAX_FILES} files at a time"
            )));
        }
        if count == 0 {
            return Ok(Some((msg, fds)));
        }
        loop {
            let have = msg["files"].as_array().ok_or_else(bad)?.len();
            if have > count || have != fds.len() {
                return Err(bad());
            }
            if have == count {
                return Ok(Some((msg, fds)));
            }
            let Some((more, more_fds)) = self.recv()? else {
                return Ok(None);
            };
            let names = more["files"].as_array().ok_or_else(bad)?;
            if names.is_empty() || names.len() != more_fds.len() {
                return Err(bad());
            }
            msg["files"]
                .as_array_mut()
                .ok_or_else(bad)?
                .extend(names.iter().cloned());
            fds.extend(more_fds);
        }
    }

    /// The user id of the process at the other end, as the kernel saw it
    /// when it connected.
    pub fn peer_uid(&self) -> io::Result<u32> {
        Ok(getsockopt(&*self.0, sockopt::PeerCredentials)
            .map_err(err)?
            .uid())
    }

    /// Stop both directions: a thread blocked in recv() returns None.
    pub fn shutdown(&self) {
        let _ = nix::sys::socket::shutdown(self.0.as_raw_fd(), nix::sys::socket::Shutdown::Both);
    }
}

/// A folder can be thousands of files, each open while it is sent: lift
/// the soft limit of open files (1024) to the hard one (systemd: 524288).
pub fn raise_open_files_limit() {
    use nix::sys::resource::{Resource, getrlimit, setrlimit};
    if let Ok((soft, hard)) = getrlimit(Resource::RLIMIT_NOFILE)
        && soft < hard
    {
        let _ = setrlimit(Resource::RLIMIT_NOFILE, hard, hard);
    }
}

pub struct Listener(OwnedFd);

impl Listener {
    /// Listen on `path`, open to every local user (the daemon checks who
    /// may do what by their user id).
    pub fn bind(path: &str) -> io::Result<Listener> {
        let _ = std::fs::remove_file(path);
        let fd = socket(
            AddressFamily::Unix,
            SockType::SeqPacket,
            SockFlag::SOCK_CLOEXEC,
            None,
        )
        .map_err(err)?;
        bind(fd.as_raw_fd(), &UnixAddr::new(path).map_err(err)?).map_err(err)?;
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o666))?;
        listen(&fd, Backlog::new(64).map_err(err)?).map_err(err)?;
        Ok(Listener(fd))
    }

    pub fn accept(&self) -> io::Result<Conn> {
        let raw = accept(self.0.as_raw_fd()).map_err(err)?;
        // SAFETY: accept() returned a new descriptor that nobody else owns.
        Ok(Conn(Arc::new(unsafe { OwnedFd::from_raw_fd(raw) })))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::io::{Read, Seek, Write};

    #[test]
    fn message_and_descriptor_cross_the_socket() {
        let dir = std::env::temp_dir().join(format!("xshare-ipc-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("socket");
        let path = path.to_str().unwrap().to_string();
        let listener = Listener::bind(&path).unwrap();
        let client = Conn::connect(&path).unwrap();
        let server = listener.accept().unwrap();
        assert_eq!(server.peer_uid().unwrap(), nix::unistd::getuid().as_raw());

        let mut file = std::fs::File::create(dir.join("data")).unwrap();
        file.write_all(b"hello").unwrap();
        let file = std::fs::File::open(dir.join("data")).unwrap();
        client
            .send_fds(&json!({"op": "file"}), &[file.as_raw_fd()])
            .unwrap();
        let (msg, fds) = server.recv().unwrap().unwrap();
        assert_eq!(msg["op"], "file");
        assert_eq!(fds.len(), 1);
        let mut got = std::fs::File::from(fds.into_iter().next().unwrap());
        got.rewind().unwrap();
        let mut text = String::new();
        got.read_to_string(&mut text).unwrap();
        assert_eq!(text, "hello");

        drop(client);
        assert!(server.recv().unwrap().is_none());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_folder_of_many_files_crosses_in_several_messages() {
        let dir = std::env::temp_dir().join(format!("xshare-ipc-many-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("socket");
        let path = path.to_str().unwrap().to_string();
        let listener = Listener::bind(&path).unwrap();
        let client = Conn::connect(&path).unwrap();
        let server = listener.accept().unwrap();
        raise_open_files_limit();

        // More than the 16 descriptors the old code had room for, and more
        // than one message carries.
        let n = 2 * FILES_PER_MESSAGE + 7;
        let mut names = Vec::new();
        let mut files = Vec::new();
        for i in 0..n {
            let name = format!("Work/file {i}.txt");
            std::fs::write(dir.join(format!("{i}")), format!("{i}")).unwrap();
            files.push(std::fs::File::open(dir.join(format!("{i}"))).unwrap());
            names.push(name);
        }
        let raw: Vec<RawFd> = files.iter().map(|f| f.as_raw_fd()).collect();
        let sender = std::thread::spawn(move || {
            client
                .send_request(&json!({"op": "send", "to": "x"}), &names, &raw)
                .unwrap();
            (client, files)
        });
        let (msg, fds) = server.recv_request().unwrap().unwrap();
        let _ = sender.join().unwrap();
        assert_eq!(msg["op"], "send");
        assert_eq!(msg["files"].as_array().unwrap().len(), n);
        assert_eq!(msg["files"][n - 1], format!("Work/file {}.txt", n - 1));
        assert_eq!(fds.len(), n);
        let mut last = std::fs::File::from(fds.into_iter().last().unwrap());
        let mut text = String::new();
        last.read_to_string(&mut text).unwrap();
        assert_eq!(text, format!("{}", n - 1));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn as_many_descriptors_as_the_kernel_allows_arrive() {
        let dir = std::env::temp_dir().join(format!("xshare-ipc-trunc-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("socket");
        let path = path.to_str().unwrap().to_string();
        let listener = Listener::bind(&path).unwrap();
        let client = Conn::connect(&path).unwrap();
        let server = listener.accept().unwrap();
        std::fs::write(dir.join("data"), b"x").unwrap();
        let file = std::fs::File::open(dir.join("data")).unwrap();
        // Within SCM_MAX_FD: all of them arrive.
        let raw = vec![file.as_raw_fd(); MAX_FDS];
        client.send_fds(&json!({"op": "x"}), &raw).unwrap();
        let (_, fds) = server.recv().unwrap().unwrap();
        assert_eq!(fds.len(), MAX_FDS);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
