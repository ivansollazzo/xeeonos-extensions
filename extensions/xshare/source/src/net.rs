//! Network pieces: the IPv4 addresses of this computer, the multicast
//! sockets of the discovery, and one HTTPS (or HTTP) exchange with another
//! device.

use crate::http;
use nix::sys::socket::{
    AddressFamily, SockFlag, SockType, SockaddrIn, bind, setsockopt, socket, sockopt,
};
use rustls::{ClientConfig, ClientConnection, StreamOwned};
use rustls_pki_types::ServerName;
use std::io::{self, BufReader, Read, Write};
use std::net::{IpAddr, Ipv4Addr, SocketAddr, TcpStream, UdpSocket};
use std::os::fd::AsRawFd;
use std::sync::Arc;
use std::time::Duration;

/// The IPv4 addresses of the interfaces that are up, without loopback.
pub fn local_ipv4() -> Vec<Ipv4Addr> {
    let mut out = Vec::new();
    if let Ok(addrs) = nix::ifaddrs::getifaddrs() {
        for a in addrs {
            use nix::net::if_::InterfaceFlags as F;
            if !a.flags.contains(F::IFF_UP) || a.flags.contains(F::IFF_LOOPBACK) {
                continue;
            }
            if let Some(sin) = a.address.as_ref().and_then(|s| s.as_sockaddr_in()) {
                let ip = sin.ip();
                if !out.contains(&ip) {
                    out.push(ip);
                }
            }
        }
    }
    out
}

fn err(e: nix::Error) -> io::Error {
    io::Error::from_raw_os_error(e as i32)
}

/// The socket that hears announcements: the multicast port on every
/// address, shared with other programs (SO_REUSEPORT).
pub fn multicast_listener(port: u16) -> io::Result<UdpSocket> {
    let fd = socket(
        AddressFamily::Inet,
        SockType::Datagram,
        SockFlag::SOCK_CLOEXEC,
        None,
    )
    .map_err(err)?;
    setsockopt(&fd, sockopt::ReuseAddr, &true).map_err(err)?;
    setsockopt(&fd, sockopt::ReusePort, &true).map_err(err)?;
    bind(
        fd.as_raw_fd(),
        &SockaddrIn::from(std::net::SocketAddrV4::new(Ipv4Addr::UNSPECIFIED, port)),
    )
    .map_err(err)?;
    Ok(UdpSocket::from(fd))
}

/// Join the group on every interface (again: new interfaces come and go;
/// already joined is fine).
pub fn join_everywhere(sock: &UdpSocket, group: Ipv4Addr) {
    let _ = sock.join_multicast_v4(&group, &Ipv4Addr::UNSPECIFIED);
    for ip in local_ipv4() {
        let _ = sock.join_multicast_v4(&group, &ip);
    }
}

/// Send one datagram to the group from every interface (bound to the
/// interface's address, the kernel sends it out of that interface).
pub fn multicast_send(group: Ipv4Addr, port: u16, data: &[u8]) {
    for ip in local_ipv4() {
        if let Ok(s) = UdpSocket::bind((ip, 0)) {
            let _ = s.set_multicast_ttl_v4(1);
            let _ = s.send_to(data, (group, port));
        }
    }
}

trait Stream: Read + Write {}
impl<T: Read + Write> Stream for T {}

pub struct Reply {
    pub status: u16,
    pub body: Vec<u8>,
    /// SHA-256 fingerprint of the certificate the other side showed (HTTPS).
    pub fingerprint: Option<String>,
}

/// One request to another device: connect, send the head and the body
/// (`body` writes exactly `len` bytes), read the status and the body.
#[allow(clippy::too_many_arguments)]
pub fn exchange(
    tls: &Arc<ClientConfig>,
    ip: IpAddr,
    port: u16,
    https: bool,
    expect: Option<&str>,
    target: &str,
    content_type: &str,
    len: u64,
    body: &mut dyn FnMut(&mut dyn Write) -> io::Result<()>,
    timeout: Duration,
) -> io::Result<Reply> {
    let addr = SocketAddr::new(ip, port);
    let tcp = TcpStream::connect_timeout(&addr, Duration::from_secs(5))?;
    tcp.set_read_timeout(Some(timeout))?;
    tcp.set_write_timeout(Some(Duration::from_secs(60)))?;
    let _ = tcp.set_nodelay(true);
    let mut fingerprint = None;
    let mut stream: Box<dyn Stream> = if https {
        let name = ServerName::IpAddress(ip.into());
        let conn = ClientConnection::new(tls.clone(), name).map_err(io::Error::other)?;
        let mut s = StreamOwned::new(conn, tcp);
        while s.conn.is_handshaking() {
            s.conn.complete_io(&mut s.sock)?;
        }
        fingerprint = s
            .conn
            .peer_certificates()
            .and_then(|c| c.first())
            .map(|c| crate::tls::fingerprint(c));
        // The device we mean to talk to: its certificate must be the one it
        // announced, before anything is sent (files, texts, our info).
        if let Some(expect) = expect
            && !fingerprint
                .as_deref()
                .is_some_and(|f| f.eq_ignore_ascii_case(expect))
        {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                format!("{ip} answered with another certificate than the device's"),
            ));
        }
        Box::new(s)
    } else {
        Box::new(tcp)
    };
    let host = match ip {
        IpAddr::V6(v6) => format!("[{v6}]:{port}"),
        IpAddr::V4(v4) => format!("{v4}:{port}"),
    };
    http::write_request_head(&mut stream, "POST", &host, target, content_type, len)?;
    body(&mut stream)?;
    stream.flush()?;
    let mut reader = BufReader::new(stream);
    let resp = http::read_response(&mut reader)?;
    let len = resp.body_len();
    let chunked = resp.chunked();
    let body = http::read_all(http::Body::new(&mut reader, len, chunked), http::MAX_JSON)
        .unwrap_or_default();
    Ok(Reply {
        status: resp.status,
        body,
        fingerprint,
    })
}

/// A POST with a JSON body (or none).
#[allow(clippy::too_many_arguments)]
pub fn post_json(
    tls: &Arc<ClientConfig>,
    ip: IpAddr,
    port: u16,
    https: bool,
    expect: Option<&str>,
    target: &str,
    json: Option<&serde_json::Value>,
    timeout: Duration,
) -> io::Result<Reply> {
    let data = json.map(|v| v.to_string()).unwrap_or_default();
    exchange(
        tls,
        ip,
        port,
        https,
        expect,
        target,
        "application/json",
        data.len() as u64,
        &mut |w| w.write_all(data.as_bytes()),
        timeout,
    )
}
