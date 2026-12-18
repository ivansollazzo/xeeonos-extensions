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
        let mut space = nix::cmsg_space!([RawFd; 16]);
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
            for c in msg.cmsgs().map_err(err)? {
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
}
