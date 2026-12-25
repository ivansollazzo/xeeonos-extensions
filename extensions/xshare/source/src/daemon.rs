//! The system service (xshared.service, user xshare): discovery, the HTTPS
//! server that receives, the transfers this device sends, and the local
//! socket of the agents and of the command line. It never opens a file in a
//! home: the agent of the user (xshare-agent@<uid>.service) opens them and
//! passes the descriptors.

use crate::config::{self, Config, Trusted, Visibility};
use crate::history::{Entry, History};
use crate::i18n::Text;
use crate::ipc::{self, Conn, Listener};
use crate::net;
use crate::proto::{self, API, Device};
use crate::share::{self, Share, SharedFile};
use crate::tls::{self, Identity};
use crate::{http, log};
use rustls::{ClientConfig, ServerConfig, ServerConnection, StreamOwned};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io::{self, BufReader, Read, Write};
use std::net::{IpAddr, Ipv4Addr, TcpListener, TcpStream};
use std::os::fd::OwnedFd;
use std::os::unix::fs::FileExt;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Condvar, Mutex};
use std::thread;
use std::time::{Duration, Instant};

/// How long a question waits for an answer before it counts as "no".
const ASK_TIMEOUT: Duration = Duration::from_secs(120);
/// How long an accepted transfer may stay idle.
const SESSION_IDLE: u64 = 300;
/// Connections served at the same time.
const MAX_CONNECTIONS: usize = 64;
/// A progress notification at most this often.
const PROGRESS_EVERY: Duration = Duration::from_millis(700);
/// The longest text (or link) received in a notification, without a question.
const MAX_TEXT: u64 = 64 * 1024;

type AgentReply = (Value, Vec<OwnedFd>);

/// The agent of one user: its connection and the requests that wait for an answer.
struct Agent {
    conn: Conn,
    waiting: Mutex<HashMap<u64, mpsc::Sender<AgentReply>>>,
}

/// A question to the user: may this device send these files (or, for a
/// share via link, may this visitor download)?
struct Ask {
    id: u64,
    uid: u32,
    peer: String,
    fingerprint: String,
    kind: String,
    files: Vec<(String, u64)>,
    download: bool,
    answer: Mutex<Option<bool>>,
    /// Accepted with "trust this device".
    trust: AtomicBool,
    cond: Condvar,
}

/// What a request on the port gets back.
enum Reply {
    Json(u16, Option<Value>),
    Html(u16, String),
    /// A file of a share via link (index), streamed.
    Download(Arc<Share>, usize),
}

struct InFile {
    name: String,
    size: u64,
    sha256: Option<String>,
    token: String,
    done: bool,
}

/// The transfer being received (one at a time, as LocalSend does).
struct Incoming {
    id: String,
    ip: IpAddr,
    uid: u32,
    peer: String,
    files: HashMap<String, InFile>,
    total: u64,
    received: Arc<AtomicU64>,
    paths: Vec<String>,
    last: u64,
    cancel: Arc<AtomicBool>,
}

pub struct Daemon {
    dir: PathBuf,
    id: Identity,
    server_tls: Arc<ServerConfig>,
    client_tls: Arc<ClientConfig>,
    config: Mutex<Config>,
    devices: Mutex<HashMap<String, Device>>,
    agents: Mutex<HashMap<u32, Arc<Agent>>>,
    asks: Mutex<Vec<Arc<Ask>>>,
    incoming: Mutex<Option<Incoming>>,
    cancels: Mutex<HashMap<String, Arc<AtomicBool>>>,
    history: History,
    /// The share via link of the window that has one open.
    share: Mutex<Option<Arc<Share>>>,
    /// When the agent of a user was last started (not too often).
    agent_tries: Mutex<HashMap<u32, u64>>,
    next: AtomicU64,
    scanning_until: AtomicU64,
    connections: AtomicUsize,
}

/// The certificate fingerprint a device announced, checked on every
/// connection that sends it something (HTTPS only; LocalSend peers announce
/// one). A device found by its address alone has the fingerprint of the
/// certificate it answered with then.
fn expected(dev: &Device) -> Option<&str> {
    (dev.https && !dev.fingerprint.is_empty()).then_some(dev.fingerprint.as_str())
}

fn random_token() -> String {
    let mut buf = [0u8; 16];
    if File::open("/dev/urandom")
        .and_then(|mut f| f.read_exact(&mut buf))
        .is_err()
    {
        let t = Instant::now().elapsed().as_nanos() ^ config::now() as u128;
        buf.copy_from_slice(&t.to_le_bytes());
    }
    tls::hex(&buf).to_lowercase()
}

/// The user at the computer: the active session of seat0 (logind).
fn active_uid() -> Option<u32> {
    let text = std::fs::read_to_string("/run/systemd/seats/seat0").ok()?;
    text.lines()
        .find_map(|l| l.strip_prefix("ACTIVE_UID="))
        .and_then(|v| v.trim().parse().ok())
}

pub fn run() -> io::Result<()> {
    let dir = PathBuf::from(
        std::env::var("STATE_DIRECTORY").unwrap_or_else(|_| "/var/lib/xshare".to_string()),
    );
    std::fs::create_dir_all(&dir)?;
    // A folder being sent keeps each of its files open here.
    ipc::raise_open_files_limit();
    let id = tls::identity(&dir)?;
    let config = Config::load(&dir);
    let port = config.port;
    let d = Arc::new(Daemon {
        server_tls: tls::server_config(&id)?,
        client_tls: tls::client_config(&id)?,
        id,
        config: Mutex::new(config),
        devices: Mutex::new(HashMap::new()),
        agents: Mutex::new(HashMap::new()),
        asks: Mutex::new(Vec::new()),
        incoming: Mutex::new(None),
        cancels: Mutex::new(HashMap::new()),
        history: History::load(&dir),
        share: Mutex::new(None),
        agent_tries: Mutex::new(HashMap::new()),
        next: AtomicU64::new(1),
        scanning_until: AtomicU64::new(0),
        connections: AtomicUsize::new(0),
        dir,
    });
    log!(
        "xshare daemon: {} ({}), port {port}",
        d.config.lock().unwrap().alias,
        d.id.fingerprint
    );

    let listener = Listener::bind(ipc::SOCKET)?;
    let tcp = TcpListener::bind(("::", port)).or_else(|_| TcpListener::bind(("0.0.0.0", port)))?;
    let udp = net::multicast_listener(port)?;
    let group = Ipv4Addr::from(proto::MULTICAST);
    net::join_everywhere(&udp, group);

    {
        let d = d.clone();
        thread::spawn(move || d.discovery(udp, group));
    }
    {
        let d = d.clone();
        thread::spawn(move || {
            for stream in tcp.incoming().flatten() {
                if d.connections.load(Ordering::SeqCst) >= MAX_CONNECTIONS {
                    continue;
                }
                d.connections.fetch_add(1, Ordering::SeqCst);
                let d = d.clone();
                thread::spawn(move || {
                    if let Err(e) = d.serve(stream)
                        && e.kind() != io::ErrorKind::UnexpectedEof
                    {
                        log!("connection: {e}");
                    }
                    d.connections.fetch_sub(1, Ordering::SeqCst);
                });
            }
        });
    }
    // Say we are here (when anyone may send to us), and keep doing it from
    // time to time for devices that came later.
    {
        let d = d.clone();
        thread::spawn(move || {
            loop {
                if d.config.lock().unwrap().visibility.open() {
                    d.announce();
                }
                thread::sleep(Duration::from_secs(120));
            }
        });
    }
    // The agent of the user at the computer runs while they are there
    // (notifications, the quick settings button, files received).
    {
        let d = d.clone();
        thread::spawn(move || {
            loop {
                if let Some(uid) = active_uid().filter(|u| *u >= 1000)
                    && d.agent(uid).is_none()
                {
                    let mut tries = d.agent_tries.lock().unwrap();
                    let last = tries.get(&uid).copied().unwrap_or(0);
                    if config::now() >= last + 60 {
                        tries.insert(uid, config::now());
                        drop(tries);
                        let d = d.clone();
                        thread::spawn(move || d.ensure_agent(uid));
                    }
                }
                thread::sleep(Duration::from_secs(3));
            }
        });
    }
    notify_ready();
    loop {
        let conn = listener.accept()?;
        let d = d.clone();
        thread::spawn(move || d.local(conn));
    }
}

/// Tell systemd we are ready (Type=notify), without libsystemd.
fn notify_ready() {
    if let Ok(path) = std::env::var("NOTIFY_SOCKET")
        && let Ok(s) = std::os::unix::net::UnixDatagram::unbound()
    {
        let _ = s.send_to(b"READY=1", path);
    }
}

impl Daemon {
    fn next_id(&self) -> u64 {
        self.next.fetch_add(1, Ordering::SeqCst)
    }

    fn my_info(&self, announce: Option<bool>) -> Value {
        let c = self.config.lock().unwrap();
        proto::info(&c.alias, &self.id.fingerprint, c.port, announce)
    }

    fn device_key(d: &Device) -> String {
        if d.fingerprint.is_empty() {
            format!("{}:{}", d.ip, d.port)
        } else {
            d.fingerprint.clone()
        }
    }

    fn remember(&self, d: Device) {
        if d.fingerprint == self.id.fingerprint {
            return;
        }
        self.devices
            .lock()
            .unwrap()
            .insert(Daemon::device_key(&d), d);
    }

    // ---- discovery -------------------------------------------------------

    fn announce(&self) {
        let port = self.config.lock().unwrap().port;
        let data = self.my_info(Some(true)).to_string();
        net::multicast_send(Ipv4Addr::from(proto::MULTICAST), port, data.as_bytes());
    }

    fn discovery(self: Arc<Self>, udp: std::net::UdpSocket, group: Ipv4Addr) {
        let _ = udp.set_read_timeout(Some(Duration::from_secs(30)));
        let mut buf = vec![0u8; 64 * 1024];
        let mut joined = Instant::now();
        loop {
            if joined.elapsed() > Duration::from_secs(30) {
                net::join_everywhere(&udp, group);
                joined = Instant::now();
            }
            let Ok((n, from)) = udp.recv_from(&mut buf) else {
                continue;
            };
            let Ok(v) = serde_json::from_slice::<Value>(&buf[..n]) else {
                continue;
            };
            if v["fingerprint"].as_str() == Some(self.id.fingerprint.as_str()) {
                continue;
            }
            let port = self.config.lock().unwrap().port;
            let Some(dev) = Device::from_info(&v, from.ip().to_canonical(), port, config::now())
            else {
                continue;
            };
            self.remember(dev.clone());
            let visible = self.config.lock().unwrap().visibility.open()
                || self.scanning_until.load(Ordering::SeqCst) > config::now();
            if v["announce"].as_bool() == Some(true) && visible {
                let d = self.clone();
                thread::spawn(move || d.answer_announce(dev, port));
            }
        }
    }

    /// Answer an announcement with /register (HTTP), or by multicast if that fails.
    fn answer_announce(&self, dev: Device, port: u16) {
        let info = self.my_info(None);
        let r = net::post_json(
            &self.client_tls,
            dev.ip,
            dev.port,
            dev.https,
            None,
            &format!("{API}/register"),
            Some(&info),
            Duration::from_secs(5),
        );
        if r.is_err() {
            let data = self.my_info(Some(false)).to_string();
            net::multicast_send(Ipv4Addr::from(proto::MULTICAST), port, data.as_bytes());
        }
    }

    /// Ask a device for its information directly (an address typed by hand).
    fn register_at(&self, ip: IpAddr, port: u16) -> io::Result<Device> {
        let info = self.my_info(None);
        let mut last = io::Error::other("no answer");
        for https in [true, false] {
            match net::post_json(
                &self.client_tls,
                ip,
                port,
                https,
                None,
                &format!("{API}/register"),
                Some(&info),
                Duration::from_secs(5),
            ) {
                Ok(r) if r.status == 200 => {
                    let v: Value = serde_json::from_slice(&r.body).unwrap_or(Value::Null);
                    let mut dev = Device::from_info(&v, ip, port, config::now())
                        .ok_or_else(|| io::Error::other("not a LocalSend device"))?;
                    dev.port = port;
                    dev.https = https;
                    if let Some(fp) = r.fingerprint {
                        dev.fingerprint = fp;
                    }
                    self.remember(dev.clone());
                    return Ok(dev);
                }
                Ok(r) => last = io::Error::other(format!("answered {}", r.status)),
                Err(e) => last = e,
            }
        }
        Err(last)
    }

    /// One address of the search address by address: quick, HTTPS only.
    fn probe(&self, ip: IpAddr, port: u16) {
        if let Ok(r) = net::post_json(
            &self.client_tls,
            ip,
            port,
            true,
            None,
            &format!("{API}/register"),
            Some(&self.my_info(None)),
            Duration::from_millis(1500),
        ) && r.status == 200
        {
            let v: Value = serde_json::from_slice(&r.body).unwrap_or(Value::Null);
            if let Some(mut dev) = Device::from_info(&v, ip, port, config::now()) {
                dev.port = port;
                if let Some(fp) = r.fingerprint {
                    dev.fingerprint = fp;
                }
                self.remember(dev);
            }
        }
    }

    fn scan(self: &Arc<Self>, wait: Duration) -> Vec<Device> {
        let start = config::now();
        self.scanning_until
            .store(start + wait.as_secs() + 30, Ordering::SeqCst);
        self.announce();
        // Trusted devices added by their address, and (if asked) every address of
        // the networks of this computer, side by side with the multicast.
        let (addresses, subnet, port) = {
            let c = self.config.lock().unwrap();
            let list: Vec<String> = c.trusted.iter().filter_map(|f| f.address.clone()).collect();
            (list, c.scan_subnet, c.port)
        };
        let mut targets: Vec<(IpAddr, u16)> = addresses
            .iter()
            .filter_map(|a| a.parse::<std::net::SocketAddr>().ok())
            .map(|sa| (sa.ip(), sa.port()))
            .collect();
        if subnet {
            for ip in net::local_ipv4() {
                let o = ip.octets();
                for last in 1..=254u8 {
                    if last != o[3] {
                        targets.push((IpAddr::from([o[0], o[1], o[2], last]), port));
                    }
                }
            }
        }
        let d = self.clone();
        thread::spawn(move || {
            for chunk in targets.chunks(64) {
                let handles: Vec<_> = chunk
                    .iter()
                    .map(|(ip, port)| {
                        let (d, ip, port) = (d.clone(), *ip, *port);
                        thread::spawn(move || d.probe(ip, port))
                    })
                    .collect();
                for h in handles {
                    let _ = h.join();
                }
            }
        });
        thread::sleep(wait / 2);
        self.announce();
        thread::sleep(wait / 2);
        let mut list: Vec<Device> = self
            .devices
            .lock()
            .unwrap()
            .values()
            .filter(|d| d.seen + 1 >= start)
            .cloned()
            .collect();
        list.sort_by_key(|a| a.alias.to_lowercase());
        list
    }

    // ---- agents ----------------------------------------------------------

    fn agent(&self, uid: u32) -> Option<Arc<Agent>> {
        self.agents.lock().unwrap().get(&uid).cloned()
    }

    /// The agent of a user, started if it is not running (its own system
    /// service, xshare-agent@<uid>.service; polkit lets the user xshare
    /// start only that).
    fn ensure_agent(&self, uid: u32) -> Option<Arc<Agent>> {
        if let Some(a) = self.agent(uid) {
            return Some(a);
        }
        let unit = format!("xshare-agent@{uid}.service");
        let _ = std::process::Command::new("systemctl")
            .args(["start", "--no-block", "--no-ask-password", &unit])
            .status();
        for _ in 0..100 {
            thread::sleep(Duration::from_millis(150));
            if let Some(a) = self.agent(uid) {
                return Some(a);
            }
        }
        log!("no agent for user {uid} ({unit})");
        None
    }

    fn tell(&self, uid: u32, msg: Value) {
        if let Some(a) = self.agent(uid) {
            let _ = a.conn.send(&msg);
        }
    }

    fn request(&self, agent: &Agent, mut msg: Value, timeout: Duration) -> io::Result<AgentReply> {
        let id = self.next_id();
        msg["id"] = json!(id);
        let (tx, rx) = mpsc::channel();
        agent.waiting.lock().unwrap().insert(id, tx);
        let sent = agent.conn.send(&msg);
        let r = sent.and_then(|_| {
            rx.recv_timeout(timeout)
                .map_err(|_| io::Error::new(io::ErrorKind::TimedOut, "agent did not answer"))
        });
        agent.waiting.lock().unwrap().remove(&id);
        r
    }

    fn run_agent(self: &Arc<Self>, conn: Conn, uid: u32) {
        let agent = Arc::new(Agent {
            conn: conn.clone(),
            waiting: Mutex::new(HashMap::new()),
        });
        if let Some(old) = self.agents.lock().unwrap().insert(uid, agent.clone()) {
            old.conn.shutdown();
        }
        log!("agent of user {uid} connected");
        // Questions that were waiting for this user's agent.
        for ask in self.asks.lock().unwrap().iter().filter(|a| a.uid == uid) {
            let _ = conn.send(&ask_message(ask));
        }
        while let Ok(Some((msg, fds))) = conn.recv() {
            if let Some(id) = msg["reply"].as_u64() {
                if let Some(tx) = agent.waiting.lock().unwrap().remove(&id) {
                    let _ = tx.send((msg, fds));
                }
                continue;
            }
            match msg["op"].as_str() {
                Some("respond") => {
                    let accept = msg["accept"].as_bool().unwrap_or(false);
                    self.respond(uid, msg["ask"].as_u64(), accept, false);
                }
                Some("cancel") => {
                    if let Some(key) = msg["key"].as_str() {
                        self.cancel(key);
                    }
                }
                _ => {}
            }
        }
        let mut agents = self.agents.lock().unwrap();
        if agents.get(&uid).is_some_and(|a| Arc::ptr_eq(a, &agent)) {
            agents.remove(&uid);
        }
        log!("agent of user {uid} gone");
    }

    fn cancel(&self, key: &str) {
        if let Some(flag) = self.cancels.lock().unwrap().get(key) {
            flag.store(true, Ordering::SeqCst);
        }
    }

    /// An answer to a question: from the notification or the command line.
    /// Only the user who was asked (or root) answers it.
    fn respond(&self, uid: u32, ask: Option<u64>, accept: bool, trust: bool) -> usize {
        let asks = self.asks.lock().unwrap();
        let mut n = 0;
        for a in asks.iter() {
            if (uid == 0 || a.uid == uid) && ask.is_none_or(|id| id == a.id) {
                let mut answer = a.answer.lock().unwrap();
                if answer.is_none() {
                    a.trust.store(trust, Ordering::SeqCst);
                    *answer = Some(accept);
                    a.cond.notify_all();
                    n += 1;
                }
            }
        }
        n
    }

    // ---- the HTTPS server (receiving) ------------------------------------

    /// One connection on the port: HTTPS (LocalSend), or plain HTTP for
    /// the share via link (browsers refuse a self-signed certificate).
    fn serve(self: &Arc<Self>, tcp: TcpStream) -> io::Result<()> {
        let peer = tcp.peer_addr()?.ip().to_canonical();
        tcp.set_read_timeout(Some(Duration::from_secs(60)))?;
        tcp.set_write_timeout(Some(Duration::from_secs(60)))?;
        let mut first = [0u8; 1];
        // A TLS connection starts with a handshake record (0x16).
        if tcp.peek(&mut first)? == 1 && first[0] != 0x16 {
            let mut reader = BufReader::with_capacity(64 * 1024, tcp);
            let req = http::read_request(&mut reader)?;
            let reply = self.route(&req, &mut reader, peer, None);
            return self.write_reply(reader.get_mut(), reply);
        }
        let conn = ServerConnection::new(self.server_tls.clone()).map_err(io::Error::other)?;
        let stream = StreamOwned::new(conn, tcp);
        let mut reader = BufReader::with_capacity(256 * 1024, stream);
        let req = http::read_request(&mut reader)?;
        // The certificate the sender presented (the handshake is done once
        // the request is read): its fingerprint is proven.
        let proven = reader
            .get_ref()
            .conn
            .peer_certificates()
            .and_then(|c| c.first())
            .map(|c| tls::fingerprint(c));
        let reply = self.route(&req, &mut reader, peer, Some(proven));
        let stream = reader.get_mut();
        self.write_reply(stream, reply)?;
        stream.conn.send_close_notify();
        let _ = stream.flush();
        Ok(())
    }

    fn write_reply(&self, w: &mut impl Write, reply: Reply) -> io::Result<()> {
        match reply {
            Reply::Json(status, body) => http::write_response(w, status, body.as_ref()),
            Reply::Html(status, page) => {
                http::write_head(
                    w,
                    status,
                    "text/html; charset=utf-8",
                    page.len() as u64,
                    &[],
                )?;
                w.write_all(page.as_bytes())?;
                w.flush()
            }
            Reply::Download(share, i) => {
                let f = &share.files[i];
                let base = f.name.rsplit('/').next().unwrap_or(&f.name);
                let disposition = format!(
                    "attachment; filename=\"{}\"; filename*=UTF-8''{}",
                    base.replace(['"', '\\'], "_")
                        .replace(|c: char| !c.is_ascii(), "_"),
                    http::encode(base)
                );
                http::write_head(
                    w,
                    200,
                    mime(&f.name),
                    f.size,
                    &[("Content-Disposition", &disposition)],
                )?;
                let mut buf = vec![0u8; 256 * 1024];
                let mut at = 0u64;
                while at < f.size {
                    let want = buf.len().min((f.size - at) as usize);
                    let n = f.file.read_at(&mut buf[..want], at)?;
                    if n == 0 {
                        break;
                    }
                    w.write_all(&buf[..n])?;
                    at += n as u64;
                }
                w.flush()?;
                if at == f.size {
                    share.downloads.fetch_add(1, Ordering::SeqCst);
                    let _ = share.events.send(&share::state(&share));
                }
                Ok(())
            }
        }
    }

    fn route<R: io::BufRead>(
        self: &Arc<Self>,
        req: &http::Request,
        reader: &mut R,
        peer: IpAddr,
        // None: plain HTTP; Some(fingerprint proven by the sender's
        // certificate, if it presented one): HTTPS.
        tls: Option<Option<String>>,
    ) -> Reply {
        let route = req.path.strip_prefix(API).unwrap_or("");
        let len = req.body_len();
        let chunked = req.chunked();
        // Plain HTTP: only the share via link (its page and its files).
        let Some(proven) = tls else {
            return match (req.method.as_str(), req.path.as_str()) {
                ("GET", "/") => self.share_page(req, peer),
                ("GET", "/favicon.ico") => Reply::Json(404, None),
                _ if req.path.starts_with(API) => self.share_api(req, route, peer),
                _ => Reply::Html(404, String::new()),
            };
        };
        if req.path == "/" && req.method == "GET" {
            return self.share_page(req, peer);
        }
        let (status, body) = match (req.method.as_str(), route) {
            ("POST", "/register") => {
                let body = http::read_all(http::Body::new(reader, len, chunked), http::MAX_JSON);
                let port = self.config.lock().unwrap().port;
                if let Some(dev) = body
                    .ok()
                    .and_then(|b| serde_json::from_slice::<Value>(&b).ok())
                    .and_then(|v| Device::from_info(&v, peer, port, config::now()))
                {
                    self.remember(dev);
                }
                (200, Some(self.my_info(None)))
            }
            ("GET", "/info") => (200, Some(self.my_info(None))),
            ("POST", "/prepare-upload") => {
                match http::read_all(http::Body::new(reader, len, chunked), http::MAX_JSON)
                    .ok()
                    .and_then(|b| serde_json::from_slice::<Value>(&b).ok())
                {
                    Some(v) => {
                        self.prepare_upload(&v, req.query.get("pin"), peer, proven.as_deref())
                    }
                    None => (400, None),
                }
            }
            ("POST", "/upload") => {
                let q = |k: &str| req.query.get(k).cloned().unwrap_or_default();
                let body = http::Body::new(reader, len, chunked);
                (
                    self.upload(&q("sessionId"), &q("fileId"), &q("token"), peer, body),
                    None,
                )
            }
            ("POST", "/cancel") => {
                let id = req.query.get("sessionId").cloned().unwrap_or_default();
                self.cancel_incoming(&id, peer);
                (200, None)
            }
            ("POST", "/prepare-download") | ("GET", "/download") => {
                return self.share_api(req, route, peer);
            }
            _ => (404, None),
        };
        Reply::Json(status, body)
    }

    // ---- share via link (plain HTTP for browsers, the download API) ------

    fn web_text(req: &http::Request) -> Text {
        Text::new(
            req.headers
                .get("accept-language")
                .map(String::as_str)
                .unwrap_or(""),
        )
    }

    /// May this visitor download: the PIN, then (if asked) the user's yes.
    /// None: yes; Some(reply): the page or error to show instead.
    fn share_gate(
        self: &Arc<Self>,
        share: &Arc<Share>,
        req: &http::Request,
        peer: IpAddr,
        page: bool,
    ) -> Option<Reply> {
        let t = Self::web_text(req);
        let alias = self.config.lock().unwrap().alias.clone();
        let pin = share.pin.lock().unwrap().clone();
        if let Some(p) = &pin {
            let given = req.query.get("pin");
            if given != Some(p) {
                return Some(if page {
                    Reply::Html(401, share::pin_page(&t, &alias, given.is_some()))
                } else {
                    Reply::Json(401, None)
                });
            }
        }
        if share.refused.lock().unwrap().contains(&peer) {
            return Some(if page {
                Reply::Html(403, share::message_page(&t, &alias, t.web_refused()))
            } else {
                Reply::Json(403, None)
            });
        }
        if !share.confirm.load(Ordering::SeqCst) || share.approved.lock().unwrap().contains(&peer) {
            return None;
        }
        let who = share::visitor(
            req.headers
                .get("user-agent")
                .map(String::as_str)
                .unwrap_or(""),
        );
        self.ensure_agent(share.uid);
        let ask = Arc::new(Ask {
            id: self.next_id(),
            uid: share.uid,
            peer: format!("{who} · {peer}"),
            fingerprint: String::new(),
            kind: "web".into(),
            files: share
                .files
                .iter()
                .map(|f| (f.name.clone(), f.size))
                .collect(),
            download: true,
            answer: Mutex::new(None),
            trust: AtomicBool::new(false),
            cond: Condvar::new(),
        });
        let yes = self.wait_answer(&ask);
        if yes {
            share.approved.lock().unwrap().insert(peer);
            let mut v = share.visitors.lock().unwrap();
            if !v.contains(&who) {
                v.push(who);
            }
            drop(v);
            let _ = share.events.send(&share::state(share));
            None
        } else {
            share.refused.lock().unwrap().insert(peer);
            Some(if page {
                Reply::Html(403, share::message_page(&t, &alias, t.web_refused()))
            } else {
                Reply::Json(403, None)
            })
        }
    }

    fn share_page(self: &Arc<Self>, req: &http::Request, peer: IpAddr) -> Reply {
        let t = Self::web_text(req);
        let alias = self.config.lock().unwrap().alias.clone();
        let Some(share) = self.share.lock().unwrap().clone() else {
            return Reply::Html(404, share::message_page(&t, &alias, t.web_nothing()));
        };
        if let Some(r) = self.share_gate(&share, req, peer, true) {
            return r;
        }
        if !share.confirm.load(Ordering::SeqCst) {
            let who = share::visitor(
                req.headers
                    .get("user-agent")
                    .map(String::as_str)
                    .unwrap_or(""),
            );
            let mut v = share.visitors.lock().unwrap();
            if !v.contains(&who) {
                v.push(who);
                drop(v);
                let _ = share.events.send(&share::state(&share));
            }
        }
        Reply::Html(
            200,
            share::files_page(&t, &alias, &share, req.query.get("pin").map(String::as_str)),
        )
    }

    /// The download API of LocalSend (v2): prepare-download, download.
    fn share_api(self: &Arc<Self>, req: &http::Request, route: &str, peer: IpAddr) -> Reply {
        let Some(share) = self.share.lock().unwrap().clone() else {
            return Reply::Json(404, None);
        };
        if let Some(id) = req.query.get("sessionId")
            && *id != share.id
            && route == "/download"
        {
            return Reply::Json(403, None);
        }
        match (req.method.as_str(), route) {
            ("POST", "/prepare-download") => {
                if let Some(r) = self.share_gate(&share, req, peer, false) {
                    return r;
                }
                let files: serde_json::Map<String, Value> = (0..share.files.len())
                    .map(|i| (i.to_string(), share.file_dto(i)))
                    .collect();
                Reply::Json(
                    200,
                    Some(
                        json!({"info": self.my_info(None), "sessionId": share.id, "files": files}),
                    ),
                )
            }
            ("GET", "/download") => {
                if let Some(r) = self.share_gate(&share, req, peer, false) {
                    return r;
                }
                match req
                    .query
                    .get("fileId")
                    .and_then(|i| i.parse::<usize>().ok())
                    .filter(|i| *i < share.files.len())
                {
                    Some(i) => Reply::Download(share, i),
                    None => Reply::Json(404, None),
                }
            }
            _ => Reply::Json(404, None),
        }
    }

    /// Ask the user (notification, window) and wait for the answer.
    fn wait_answer(&self, ask: &Arc<Ask>) -> bool {
        self.asks.lock().unwrap().push(ask.clone());
        self.tell(ask.uid, ask_message(ask));
        let answer = {
            let guard = ask.answer.lock().unwrap();
            let (guard, _) = ask
                .cond
                .wait_timeout_while(guard, ASK_TIMEOUT, |a| a.is_none())
                .unwrap();
            guard.unwrap_or(false)
        };
        self.asks.lock().unwrap().retain(|a| a.id != ask.id);
        self.tell(
            ask.uid,
            json!({"op": "close", "key": format!("ask-{}", ask.id)}),
        );
        answer
    }

    /// The user at the computer, who receives (or the only one with an agent).
    fn receiver(&self) -> Option<u32> {
        active_uid().or_else(|| {
            let agents = self.agents.lock().unwrap();
            (agents.len() == 1).then(|| *agents.keys().next().unwrap())
        })
    }

    fn prepare_upload(
        self: &Arc<Self>,
        v: &Value,
        pin: Option<&String>,
        peer: IpAddr,
        proven: Option<&str>,
    ) -> (u16, Option<Value>) {
        let (visible, port, cfg_pin) = {
            let c = self.config.lock().unwrap();
            (c.visibility.open(), c.port, c.pin.clone())
        };
        if !visible {
            return (403, None);
        }
        let Some(mut dev) = Device::from_info(&v["info"], peer, port, config::now()) else {
            return (400, None);
        };
        // Trusted: the fingerprint it claims is on the list AND proven by
        // the certificate it presented in the handshake. A name or an
        // address proves nothing; without a certificate it asks as usual.
        let trusted = proven.is_some_and(|p| {
            p.eq_ignore_ascii_case(&dev.fingerprint) && self.config.lock().unwrap().is_trusted(p)
        });
        dev.seen = config::now();
        self.remember(dev.clone());
        if let Some(p) = &cfg_pin
            && !trusted
            && pin != Some(p)
        {
            return (401, None);
        }
        let Some(files) = v["files"].as_object() else {
            return (400, None);
        };
        if files.is_empty() {
            return (204, None);
        }
        // A text or a link: it arrives in a notification, nothing to accept
        // and no file made (LocalSend sends it as the preview of one file).
        if files.len() == 1 {
            let f = files.values().next().unwrap();
            if f["fileType"]
                .as_str()
                .is_some_and(|t| t.starts_with("text/"))
                && let Some(text) = f["preview"].as_str()
                && !text.is_empty()
                && f["size"].as_u64().unwrap_or(0) <= MAX_TEXT
            {
                let Some(uid) = self.receiver() else {
                    return (403, None);
                };
                let text: String = text.chars().take(MAX_TEXT as usize).collect();
                let entry = self.history.add(Entry {
                    uid,
                    direction: "in",
                    state: "text",
                    peer: &dev.alias,
                    names: vec![],
                    size: text.len() as u64,
                    paths: vec![],
                    text: Some(text.clone()),
                });
                self.ensure_agent(uid);
                self.tell(
                    uid,
                    json!({"op": "text", "key": format!("text-{}", entry["id"]), "peer": dev.alias,
                           "text": text, "history": entry["id"]}),
                );
                log!("text from {}", dev.alias);
                return (204, None);
            }
        }
        let mut list = HashMap::new();
        let mut summary = Vec::new();
        let mut total = 0u64;
        for (key, f) in files {
            let id = f["id"].as_str().unwrap_or(key).to_string();
            let name = f["fileName"].as_str().unwrap_or("file").to_string();
            let size = f["size"].as_u64().unwrap_or(0);
            total = total.saturating_add(size);
            summary.push((name.clone(), size));
            list.insert(
                id,
                InFile {
                    name,
                    size,
                    sha256: f["sha256"].as_str().map(|s| s.to_lowercase()),
                    token: random_token(),
                    done: false,
                },
            );
        }
        {
            let mut inc = self.incoming.lock().unwrap();
            if let Some(cur) = inc.as_ref() {
                if config::now().saturating_sub(cur.last) < SESSION_IDLE {
                    return (409, None);
                }
                self.cancels
                    .lock()
                    .unwrap()
                    .remove(&format!("recv-{}", cur.id));
                *inc = None;
            }
        }
        let Some(uid) = self.receiver() else {
            log!("{} wants to send, but nobody is at the computer", dev.alias);
            return (403, None);
        };
        if self.ensure_agent(uid).is_none() {
            return (403, None);
        }
        let names: Vec<String> = summary.iter().map(|f| f.0.clone()).collect();
        let accepted = if trusted {
            log!("{} is trusted: saved right away", dev.alias);
            true
        } else {
            let ask = Arc::new(Ask {
                id: self.next_id(),
                uid,
                peer: dev.alias.clone(),
                fingerprint: dev.fingerprint.clone(),
                kind: dev.kind.clone(),
                files: summary,
                download: false,
                answer: Mutex::new(None),
                trust: AtomicBool::new(false),
                cond: Condvar::new(),
            });
            let yes = self.wait_answer(&ask);
            // Trusted from now on, by the fingerprint its certificate
            // proved (the one it claims, when it presented none: then it
            // is asked again until it proves it).
            let fingerprint = proven.unwrap_or(&dev.fingerprint).to_string();
            if yes && ask.trust.load(Ordering::SeqCst) && !fingerprint.is_empty() {
                let _ = self.change(|c| {
                    if !c.is_trusted(&fingerprint) {
                        c.trusted.push(Trusted {
                            fingerprint,
                            alias: dev.alias.clone(),
                            address: None,
                        });
                    }
                });
            }
            yes
        };
        if !accepted {
            self.history.add(Entry {
                uid,
                direction: "in",
                state: "refused",
                peer: &dev.alias,
                names,
                size: total,
                paths: vec![],
                text: None,
            });
            return (403, None);
        }
        let id = random_token();
        let tokens: serde_json::Map<String, Value> = list
            .iter()
            .map(|(k, f)| (k.clone(), json!(f.token)))
            .collect();
        let cancel = Arc::new(AtomicBool::new(false));
        self.cancels
            .lock()
            .unwrap()
            .insert(format!("recv-{id}"), cancel.clone());
        let count = list.len();
        *self.incoming.lock().unwrap() = Some(Incoming {
            id: id.clone(),
            ip: peer,
            uid,
            peer: dev.alias.clone(),
            files: list,
            total,
            received: Arc::new(AtomicU64::new(0)),
            paths: Vec::new(),
            last: config::now(),
            cancel,
        });
        self.tell(
            uid,
            json!({"op": "notify", "key": format!("recv-{id}"), "state": "receiving",
                   "peer": dev.alias, "count": count, "done": 0, "total": total, "index": 0,
                   "sound": trusted}),
        );
        (200, Some(json!({"sessionId": id, "files": tokens})))
    }

    fn upload(
        self: &Arc<Self>,
        session: &str,
        file: &str,
        token: &str,
        peer: IpAddr,
        mut body: impl Read,
    ) -> u16 {
        let (uid, name, size, sha, received, total, peer_alias, cancel, count, index) = {
            let mut inc = self.incoming.lock().unwrap();
            let Some(s) = inc.as_mut().filter(|s| s.id == session) else {
                return 403;
            };
            if s.ip != peer {
                return 403;
            }
            let index = s.files.values().filter(|f| f.done).count();
            let Some(f) = s.files.get(file).filter(|f| f.token == token && !f.done) else {
                return 403;
            };
            s.last = config::now();
            (
                s.uid,
                f.name.clone(),
                f.size,
                f.sha256.clone(),
                s.received.clone(),
                s.total,
                s.peer.clone(),
                s.cancel.clone(),
                s.files.len(),
                index,
            )
        };
        let Some(agent) = self.agent(uid) else {
            return 500;
        };
        let Ok((reply, mut fds)) = self.request(
            &agent,
            json!({"op": "open", "name": name}),
            Duration::from_secs(20),
        ) else {
            return 500;
        };
        let (Some(path), Some(fd)) = (reply["path"].as_str().map(String::from), fds.pop()) else {
            log!("agent could not create {name}: {}", reply["error"]);
            return 500;
        };
        let mut out = File::from(fd);
        let mut hasher = Sha256::new();
        let mut buf = vec![0u8; 256 * 1024];
        let mut written = 0u64;
        let mut last = Instant::now();
        let key = format!("recv-{session}");
        let result: io::Result<()> = loop {
            if cancel.load(Ordering::SeqCst) {
                break Err(io::Error::other("cancelled"));
            }
            let n = match body.read(&mut buf) {
                Ok(0) => break Ok(()),
                Ok(n) => n,
                Err(e) => break Err(e),
            };
            if written + n as u64 > size {
                break Err(io::Error::other("more data than announced"));
            }
            if let Err(e) = out.write_all(&buf[..n]) {
                break Err(e);
            }
            if sha.is_some() {
                hasher.update(&buf[..n]);
            }
            written += n as u64;
            let done = received.fetch_add(n as u64, Ordering::SeqCst) + n as u64;
            if last.elapsed() >= PROGRESS_EVERY {
                last = Instant::now();
                if let Some(s) = self.incoming.lock().unwrap().as_mut() {
                    s.last = config::now();
                }
                self.tell(
                    uid,
                    json!({"op": "notify", "key": key, "state": "receiving", "peer": peer_alias,
                           "count": count, "done": done, "total": total, "index": index}),
                );
            }
        };
        let ok_size = written == size;
        let ok_hash = sha
            .as_ref()
            .is_none_or(|h| *h == tls::hex(&hasher.finalize()).to_lowercase());
        drop(out);
        if result.is_err() || !ok_size || !ok_hash {
            let _ = agent.conn.send(&json!({"op": "remove", "path": path}));
            received.fetch_sub(written, Ordering::SeqCst);
            if cancel.load(Ordering::SeqCst) {
                self.finish_incoming(session, "cancelled");
                return 500;
            }
            let code = if !ok_hash && result.is_ok() && ok_size {
                log!("receiving {name}: checksum does not match");
                422
            } else {
                if let Err(e) = &result {
                    log!("receiving {name}: {e}");
                }
                500
            };
            // A broken file ends its own transfer, never the whole session:
            // the others still arrive, and the session closes with the last one.
            self.file_done(session, file, None);
            return code;
        }
        self.file_done(session, file, Some(path));
        200
    }

    /// Marks a file finished (`path` when it was saved) and closes the
    /// session once every file is finished.
    fn file_done(&self, session: &str, file: &str, path: Option<String>) {
        let (all_done, saved) = {
            let mut inc = self.incoming.lock().unwrap();
            let Some(s) = inc.as_mut().filter(|s| s.id == session) else {
                return;
            };
            if let Some(f) = s.files.get_mut(file) {
                f.done = true;
            }
            s.paths.extend(path);
            s.last = config::now();
            (s.files.values().all(|f| f.done), !s.paths.is_empty())
        };
        if all_done {
            self.finish_incoming(session, if saved { "received" } else { "failed" });
        }
    }

    fn finish_incoming(&self, session: &str, state: &str) {
        let Some(s) = ({
            let mut inc = self.incoming.lock().unwrap();
            if inc.as_ref().is_some_and(|s| s.id == session) {
                inc.take()
            } else {
                None
            }
        }) else {
            return;
        };
        self.cancels
            .lock()
            .unwrap()
            .remove(&format!("recv-{}", s.id));
        if state == "received" {
            log!("received {} files from {}", s.paths.len(), s.peer);
        }
        let mut names: Vec<String> = s.files.values().map(|f| f.name.clone()).collect();
        names.sort();
        self.history.add(Entry {
            uid: s.uid,
            direction: "in",
            state,
            peer: &s.peer,
            names,
            size: s.received.load(Ordering::SeqCst),
            paths: s.paths.clone(),
            text: None,
        });
        self.tell(
            s.uid,
            json!({"op": "notify", "key": format!("recv-{}", s.id), "state": state,
                   "peer": s.peer, "count": s.files.len(), "done": s.received.load(Ordering::SeqCst),
                   "total": s.total, "paths": s.paths}),
        );
    }

    fn cancel_incoming(&self, session: &str, peer: IpAddr) {
        let ok = self
            .incoming
            .lock()
            .unwrap()
            .as_ref()
            .is_some_and(|s| s.id == session && s.ip == peer);
        if ok {
            self.cancel(&format!("recv-{session}"));
            self.finish_incoming(session, "cancelled");
        }
    }

    // ---- the local socket (agents and command line) ----------------------

    fn local(self: Arc<Self>, conn: Conn) {
        let Ok(uid) = conn.peer_uid() else {
            return;
        };
        let (msg, fds) = match conn.recv_request() {
            Ok(Some(x)) => x,
            Ok(None) => return,
            // Say why, rather than hang up (the window would only know
            // "the service closed the connection").
            Err(e) => {
                log!("a local request could not be read: {e}");
                let _ = conn.send(&json!({"ok": false, "error": e.to_string()}));
                return;
            }
        };
        if msg["hello"].as_str() == Some("agent") {
            self.run_agent(conn, uid);
            return;
        }
        let answer = match self.command(&conn, uid, &msg, fds) {
            Ok(v) => v,
            Err(e) => json!({"ok": false, "error": e.to_string()}),
        };
        let _ = conn.send(&answer);
    }

    fn may_change(&self, uid: u32) -> io::Result<()> {
        if uid == 0 || Some(uid) == active_uid() {
            Ok(())
        } else {
            Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "only the user at the computer (or root) can change the settings",
            ))
        }
    }

    fn status(&self, uid: u32) -> Value {
        let c = self.config.lock().unwrap();
        let until = match c.visibility.now() {
            Visibility::Temporary(u) => Some(u),
            _ => None,
        };
        let asks: Vec<Value> = self
            .asks
            .lock()
            .unwrap()
            .iter()
            .filter(|a| uid == 0 || a.uid == uid)
            .map(|a| ask_json(a))
            .collect();
        let mut devices: Vec<Device> = self.devices.lock().unwrap().values().cloned().collect();
        devices.sort_by_key(|a| a.alias.to_lowercase());
        json!({
            "ok": true,
            "alias": c.alias,
            "fingerprint": self.id.fingerprint,
            "port": c.port,
            "visibility": c.visibility.now().name(),
            "until": until,
            "pin": c.pin.is_some(),
            // The PIN itself only for who may change it (the user at the computer).
            "pinValue": if uid == 0 || Some(uid) == active_uid() { c.pin.clone() } else { None },
            "trusted": c.trusted_json(),
            "scanSubnet": c.scan_subnet,
            "sharing": self.share.lock().unwrap().is_some(),
            "requests": asks,
            "devices": devices.iter().map(Device::to_json).collect::<Vec<_>>(),
        })
    }

    fn change(&self, f: impl FnOnce(&mut Config)) -> io::Result<Value> {
        let mut c = self.config.lock().unwrap();
        let was_open = c.visibility.open();
        f(&mut c);
        c.save(&self.dir)?;
        let open = c.visibility.open();
        drop(c);
        if open && !was_open {
            self.announce();
        }
        Ok(json!({"ok": true}))
    }

    fn find_device(self: &Arc<Self>, to: &str) -> io::Result<Device> {
        {
            let devices = self.devices.lock().unwrap();
            let lower = to.to_lowercase();
            let found: Vec<&Device> = devices
                .values()
                .filter(|d| d.fingerprint == to || d.alias.to_lowercase() == lower)
                .collect();
            if found.len() == 1 {
                return Ok(found[0].clone());
            }
            if found.len() > 1 {
                return Err(io::Error::other(format!(
                    "more than one device is called {to}: use its address"
                )));
            }
        }
        // An address: 192.168.1.40, 192.168.1.40:53317, [fe80::1]:53317.
        let port = self.config.lock().unwrap().port;
        let (ip, p) = if let Ok(sa) = to.parse::<std::net::SocketAddr>() {
            (sa.ip(), sa.port())
        } else if let Ok(ip) = to.parse::<IpAddr>() {
            (ip, port)
        } else {
            // Not seen yet: look once more, the device may have just come.
            let devices = self.scan(Duration::from_secs(2));
            let lower = to.to_lowercase();
            return devices
                .into_iter()
                .find(|d| d.alias.to_lowercase() == lower || d.fingerprint == to)
                .ok_or_else(|| io::Error::other(format!("no device called {to} nearby")));
        };
        self.register_at(ip, p)
    }

    fn command(
        self: &Arc<Self>,
        conn: &Conn,
        uid: u32,
        msg: &Value,
        fds: Vec<OwnedFd>,
    ) -> io::Result<Value> {
        match msg["op"].as_str().unwrap_or("") {
            "status" => Ok(self.status(uid)),
            "scan" => {
                let ms = msg["ms"].as_u64().unwrap_or(3000).clamp(500, 20000);
                let list = self.scan(Duration::from_millis(ms));
                Ok(
                    json!({"ok": true, "devices": list.iter().map(Device::to_json).collect::<Vec<_>>()}),
                )
            }
            "respond" => {
                let n = self.respond(
                    uid,
                    msg["id"].as_u64(),
                    msg["accept"].as_bool().unwrap_or(false),
                    msg["trust"].as_bool().unwrap_or(false),
                );
                Ok(
                    json!({"ok": n > 0, "answered": n, "error": if n == 0 { "no request waiting" } else { "" }}),
                )
            }
            "visibility" => {
                self.may_change(uid)?;
                let v = match msg["value"].as_str() {
                    Some("off") => Visibility::Off,
                    Some("everyone") => Visibility::Everyone,
                    Some("temporary") => {
                        Visibility::Temporary(config::now() + config::TEMPORARY_SECS)
                    }
                    _ => return Err(io::Error::other("visibility: off, temporary or everyone")),
                };
                self.change(|c| c.visibility = v)
            }
            "alias" => {
                self.may_change(uid)?;
                let a = proto::clean_text(msg["value"].as_str().unwrap_or("").trim(), 64);
                if a.is_empty() {
                    return Err(io::Error::other("the name is empty"));
                }
                self.change(|c| c.alias = a)
            }
            "pin" => {
                self.may_change(uid)?;
                let p = msg["value"].as_str().map(String::from);
                if p.as_deref().is_some_and(|p| !config::valid_pin(p)) {
                    return Err(io::Error::other("a PIN is 4 to 12 digits"));
                }
                self.change(|c| c.pin = p)
            }
            "trust-add" => {
                self.may_change(uid)?;
                let to = msg["value"].as_str().unwrap_or("").trim();
                let dev = self.find_device(to)?;
                if dev.fingerprint.is_empty() {
                    return Err(io::Error::other("this device has no fingerprint"));
                }
                // Added by its address: looked up there from now on.
                let by_address = is_address(to);
                let address = by_address.then(|| format!("{}:{}", dev.ip, dev.port));
                self.change(|c| {
                    c.trusted
                        .retain(|f| !f.fingerprint.eq_ignore_ascii_case(&dev.fingerprint));
                    c.trusted.push(Trusted {
                        fingerprint: dev.fingerprint.clone(),
                        alias: dev.alias.clone(),
                        address,
                    });
                })?;
                Ok(json!({"ok": true, "device": dev.to_json()}))
            }
            "add-device" => {
                // A device by its address, only to see it in the list.
                let dev = self.find_device(msg["value"].as_str().unwrap_or("").trim())?;
                Ok(json!({"ok": true, "device": dev.to_json()}))
            }
            "scan-subnet" => {
                self.may_change(uid)?;
                let on = msg["value"].as_bool().unwrap_or(false);
                self.change(|c| c.scan_subnet = on)
            }
            "history" => Ok(json!({"ok": true, "entries": self.history.of(uid)})),
            "history-clear" => {
                self.history.clear(uid)?;
                Ok(json!({"ok": true}))
            }
            "share" => self.share_files(conn, uid, msg, fds),
            "trust-remove" => {
                self.may_change(uid)?;
                let v = msg["value"].as_str().unwrap_or("").to_lowercase();
                self.change(|c| {
                    c.trusted.retain(|f| {
                        f.fingerprint.to_lowercase() != v && f.alias.to_lowercase() != v
                    })
                })
            }
            "send" if msg["text"].is_string() => self.send_text(conn, uid, msg),
            "send" => self.send(conn, uid, msg, fds),
            other => Err(io::Error::other(format!("unknown command {other}"))),
        }
    }

    // ---- sending ---------------------------------------------------------

    /// Send files (descriptors opened by the user's own command) to a
    /// device; events go to the command and to the user's notifications.
    fn send(
        self: &Arc<Self>,
        conn: &Conn,
        uid: u32,
        msg: &Value,
        fds: Vec<OwnedFd>,
    ) -> io::Result<Value> {
        let names: Vec<String> = msg["files"]
            .as_array()
            .map(|a| {
                a.iter()
                    .filter_map(|n| n.as_str().map(String::from))
                    .collect()
            })
            .unwrap_or_default();
        if names.is_empty() || names.len() != fds.len() {
            return Err(io::Error::other("no files"));
        }
        let mut files = Vec::new();
        for (name, fd) in names.iter().cloned().zip(fds) {
            let f = File::from(fd);
            let meta = f.metadata()?;
            if !meta.is_file() {
                return Err(io::Error::other(format!("{name} is not a file")));
            }
            files.push((name, meta.len(), f));
        }
        let total: u64 = files.iter().map(|f| f.1).sum();
        let to = msg["to"].as_str().unwrap_or("");
        let dev = self.find_device(to)?;
        let key = format!("send-{}", self.next_id());
        let cancel = Arc::new(AtomicBool::new(false));
        self.cancels
            .lock()
            .unwrap()
            .insert(key.clone(), cancel.clone());
        let quiet = msg["quiet"].as_bool().unwrap_or(false);
        if !quiet {
            self.ensure_agent(uid);
        }
        let result = self.send_to(
            conn,
            uid,
            &dev,
            files,
            msg["pin"].as_str(),
            &key,
            &cancel,
            quiet,
        );
        self.cancels.lock().unwrap().remove(&key);
        let (state, error) = match &result {
            Ok(s) => (s.as_str(), String::new()),
            Err(e) => ("failed", e.to_string()),
        };
        if !quiet {
            self.tell(
                uid,
                json!({"op": "notify", "key": key, "state": state, "peer": dev.alias, "error": error,
                       "count": names.len(), "total": 0, "done": 0}),
            );
        }
        if state != "pin" {
            self.history.add(Entry {
                uid,
                direction: "out",
                state,
                peer: &dev.alias,
                names,
                size: total,
                paths: msg["paths"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|p| p.as_str().map(String::from))
                    .collect(),
                text: None,
            });
        }
        Ok(json!({"ok": state == "sent", "state": state, "error": error, "to": dev.alias}))
    }

    /// A text or a link: one "file" whose content is also its preview, as
    /// LocalSend sends it; most receivers show it at once (204).
    fn send_text(self: &Arc<Self>, conn: &Conn, uid: u32, msg: &Value) -> io::Result<Value> {
        let text = msg["text"].as_str().unwrap_or("").to_string();
        if text.is_empty() || text.len() as u64 > MAX_TEXT {
            return Err(io::Error::other("the text is empty or too long"));
        }
        let dev = self.find_device(msg["to"].as_str().unwrap_or(""))?;
        let _ = conn.send(&json!({"event": "waiting", "done": 0, "total": text.len()}));
        let id = "text".to_string();
        let name = format!("{}.txt", random_token());
        let body = json!({"info": self.my_info(None), "files": {
            &id: {"id": id, "fileName": name, "size": text.len(), "fileType": "text/plain",
                  "sha256": null, "preview": text}}});
        let mut target = format!("{API}/prepare-upload");
        if let Some(p) = msg["pin"].as_str() {
            target.push_str(&format!("?pin={}", http::encode(p)));
        }
        let r = net::post_json(
            &self.client_tls,
            dev.ip,
            dev.port,
            dev.https,
            expected(&dev),
            &target,
            Some(&body),
            ASK_TIMEOUT + Duration::from_secs(60),
        );
        let state: io::Result<&str> = match r {
            Err(e) => Err(e),
            Ok(r) => match r.status {
                204 => Ok("sent"),
                401 => Ok("pin"),
                403 => Ok("refused"),
                409 => Ok("busy"),
                200 => {
                    // It wants the content too (as a file).
                    let v: Value = serde_json::from_slice(&r.body).unwrap_or(Value::Null);
                    match (v["sessionId"].as_str(), v["files"][&id].as_str()) {
                        (Some(session), Some(token)) => {
                            let target = format!(
                                "{API}/upload?sessionId={}&fileId={}&token={}",
                                http::encode(session),
                                http::encode(&id),
                                http::encode(token)
                            );
                            let bytes = text.as_bytes();
                            net::exchange(
                                &self.client_tls,
                                dev.ip,
                                dev.port,
                                dev.https,
                                expected(&dev),
                                &target,
                                "text/plain",
                                bytes.len() as u64,
                                &mut |w| w.write_all(bytes),
                                Duration::from_secs(30),
                            )
                            .map(|r| if r.status == 200 { "sent" } else { "failed" })
                        }
                        _ => Ok("sent"),
                    }
                }
                s => Err(io::Error::other(format!("{} answered {s}", dev.alias))),
            },
        };
        let (state, error) = match state {
            Ok(s) => (s, String::new()),
            Err(e) => ("failed", e.to_string()),
        };
        if msg["quiet"].as_bool() != Some(true) && state != "pin" {
            self.ensure_agent(uid);
            self.tell(
                uid,
                json!({"op": "notify", "key": format!("send-{}", self.next_id()), "state": state,
                       "peer": dev.alias, "error": error, "count": 1, "total": 0, "done": 0, "text": true}),
            );
        }
        if state != "pin" {
            self.history.add(Entry {
                uid,
                direction: "out",
                state,
                peer: &dev.alias,
                names: vec![],
                size: text.len() as u64,
                paths: vec![],
                text: Some(text),
            });
        }
        Ok(json!({"ok": state == "sent", "state": state, "error": error, "to": dev.alias}))
    }

    /// Share via link: the files stay offered while this connection (the
    /// window, or `xshare share`) is open; it gets the downloads as events.
    fn share_files(
        self: &Arc<Self>,
        conn: &Conn,
        uid: u32,
        msg: &Value,
        fds: Vec<OwnedFd>,
    ) -> io::Result<Value> {
        let names: Vec<String> = msg["files"]
            .as_array()
            .map(|a| {
                a.iter()
                    .filter_map(|n| n.as_str().map(String::from))
                    .collect()
            })
            .unwrap_or_default();
        if names.is_empty() || names.len() != fds.len() {
            return Err(io::Error::other("no files"));
        }
        let mut files = Vec::new();
        for (name, fd) in names.into_iter().zip(fds) {
            let file = File::from(fd);
            let meta = file.metadata()?;
            if !meta.is_file() {
                return Err(io::Error::other(format!("{name} is not a file")));
            }
            files.push(SharedFile {
                name,
                size: meta.len(),
                file,
            });
        }
        let pin = msg["pin"]
            .as_str()
            .filter(|p| config::valid_pin(p))
            .map(String::from);
        let new = Arc::new(Share {
            id: random_token(),
            uid,
            files,
            pin: Mutex::new(pin),
            confirm: AtomicBool::new(msg["confirm"].as_bool().unwrap_or(true)),
            approved: Mutex::new(HashSet::new()),
            refused: Mutex::new(HashSet::new()),
            downloads: AtomicU64::new(0),
            visitors: Mutex::new(Vec::new()),
            events: conn.clone(),
        });
        {
            let mut cur = self.share.lock().unwrap();
            if let Some(old) = cur.as_ref() {
                // One share at a time: the newest replaces the older one.
                old.events.shutdown();
            }
            *cur = Some(new.clone());
        }
        let port = self.config.lock().unwrap().port;
        let urls: Vec<String> = net::local_ipv4()
            .iter()
            .map(|ip| format!("http://{ip}:{port}"))
            .collect();
        log!("sharing {} files via link", new.files.len());
        conn.send(&json!({"ok": true, "urls": urls, "id": new.id}))?;
        // Changes from the window until it closes.
        while let Ok(Some((m, _))) = conn.recv() {
            match m["op"].as_str() {
                Some("share-pin") => {
                    *new.pin.lock().unwrap() = m["value"]
                        .as_str()
                        .filter(|p| config::valid_pin(p))
                        .map(String::from);
                    new.approved.lock().unwrap().clear();
                }
                Some("share-confirm") => {
                    new.confirm
                        .store(m["value"].as_bool().unwrap_or(true), Ordering::SeqCst);
                }
                _ => {}
            }
        }
        let mut cur = self.share.lock().unwrap();
        if cur.as_ref().is_some_and(|s| Arc::ptr_eq(s, &new)) {
            *cur = None;
        }
        log!("share via link ended");
        Ok(json!({"ok": true, "state": "ended"}))
    }

    #[allow(clippy::too_many_arguments)]
    fn send_to(
        &self,
        conn: &Conn,
        uid: u32,
        dev: &Device,
        mut files: Vec<(String, u64, File)>,
        pin: Option<&str>,
        key: &str,
        cancel: &AtomicBool,
        quiet: bool,
    ) -> io::Result<String> {
        let total: u64 = files.iter().map(|f| f.1).sum();
        let count = files.len();
        let event = |state: &str, done: u64| {
            let _ = conn.send(&json!({"event": state, "done": done, "total": total}));
            if !quiet {
                self.tell(
                    uid,
                    json!({"op": "notify", "key": key, "state": state, "peer": dev.alias,
                           "count": count, "done": done, "total": total}),
                );
            }
        };
        event("waiting", 0);
        let mut meta = serde_json::Map::new();
        for (i, (name, size, _)) in files.iter().enumerate() {
            let id = format!("f{i}");
            meta.insert(
                id.clone(),
                json!({"id": id, "fileName": name, "size": size,
                       "fileType": mime(name), "sha256": null, "preview": null}),
            );
        }
        let body = json!({"info": self.my_info(None), "files": meta});
        let mut target = format!("{API}/prepare-upload");
        if let Some(p) = pin {
            target.push_str(&format!("?pin={}", http::encode(p)));
        }
        let r = net::post_json(
            &self.client_tls,
            dev.ip,
            dev.port,
            dev.https,
            expected(dev),
            &target,
            Some(&body),
            ASK_TIMEOUT + Duration::from_secs(60),
        )?;
        match r.status {
            200 => {}
            204 => return Ok("sent".into()),
            401 => return Ok("pin".into()),
            403 => return Ok("refused".into()),
            409 => return Ok("busy".into()),
            s => return Err(io::Error::other(format!("{} answered {s}", dev.alias))),
        }
        let v: Value = serde_json::from_slice(&r.body).map_err(io::Error::other)?;
        let session = v["sessionId"].as_str().unwrap_or("").to_string();
        let mut done = 0u64;
        let mut last = Instant::now();
        event("sending", 0);
        for (i, (_, size, file)) in files.iter_mut().enumerate() {
            let id = format!("f{i}");
            let Some(token) = v["files"][&id].as_str() else {
                // not wanted (partially accepted)
                done += *size;
                continue;
            };
            let target = format!(
                "{API}/upload?sessionId={}&fileId={}&token={}",
                http::encode(&session),
                http::encode(&id),
                http::encode(token)
            );
            let r = net::exchange(
                &self.client_tls,
                dev.ip,
                dev.port,
                dev.https,
                expected(dev),
                &target,
                "application/octet-stream",
                *size,
                &mut |w| {
                    let mut buf = vec![0u8; 256 * 1024];
                    let mut left = *size;
                    while left > 0 {
                        if cancel.load(Ordering::SeqCst) {
                            return Err(io::Error::other("cancelled"));
                        }
                        let want = buf.len().min(left as usize);
                        let n = file.read(&mut buf[..want])?;
                        if n == 0 {
                            return Err(io::Error::other("the file got shorter"));
                        }
                        w.write_all(&buf[..n])?;
                        left -= n as u64;
                        done += n as u64;
                        if last.elapsed() >= PROGRESS_EVERY {
                            last = Instant::now();
                            event("sending", done);
                        }
                    }
                    Ok(())
                },
                Duration::from_secs(120),
            );
            if cancel.load(Ordering::SeqCst) {
                let _ = net::post_json(
                    &self.client_tls,
                    dev.ip,
                    dev.port,
                    dev.https,
                    expected(dev),
                    &format!("{API}/cancel?sessionId={}", http::encode(&session)),
                    None,
                    Duration::from_secs(5),
                );
                return Ok("cancelled".into());
            }
            let r = r?;
            if r.status != 200 {
                return Err(io::Error::other(format!(
                    "{} answered {}",
                    dev.alias, r.status
                )));
            }
        }
        event("sending", total);
        Ok("sent".into())
    }
}

/// An address typed by hand ("192.168.1.40", "192.168.1.40:53317").
fn is_address(s: &str) -> bool {
    s.parse::<IpAddr>().is_ok() || s.parse::<std::net::SocketAddr>().is_ok()
}

fn ask_json(ask: &Ask) -> Value {
    json!({"id": ask.id, "from": ask.peer, "fingerprint": ask.fingerprint, "deviceType": ask.kind,
           "download": ask.download,
           "files": ask.files.iter().map(|(n, s)| json!({"name": n, "size": s})).collect::<Vec<_>>()})
}

fn ask_message(ask: &Ask) -> Value {
    let mut v = ask_json(ask);
    v["op"] = json!("ask");
    v["ask"] = json!(ask.id);
    v["key"] = json!(format!("ask-{}", ask.id));
    v["peer"] = json!(ask.peer);
    v
}

/// The type of a file by its extension, for the other side's icons.
pub fn mime(name: &str) -> &'static str {
    let ext = name.rsplit('.').next().unwrap_or("").to_ascii_lowercase();
    match ext.as_str() {
        "jpg" | "jpeg" => "image/jpeg",
        "png" => "image/png",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "heic" => "image/heic",
        "svg" => "image/svg+xml",
        "mp4" => "video/mp4",
        "mov" => "video/quicktime",
        "mkv" => "video/x-matroska",
        "webm" => "video/webm",
        "mp3" => "audio/mpeg",
        "ogg" | "opus" => "audio/ogg",
        "flac" => "audio/flac",
        "wav" => "audio/wav",
        "pdf" => "application/pdf",
        "zip" => "application/zip",
        "txt" => "text/plain",
        "apk" => "application/vnd.android.package-archive",
        _ => "application/octet-stream",
    }
}

// Keep a reference so the descriptor type is used in signatures above.

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn types_by_extension() {
        assert_eq!(mime("IMG_2041.JPG"), "image/jpeg");
        assert_eq!(mime("notes.txt"), "text/plain");
        assert_eq!(mime("noext"), "application/octet-stream");
    }

    #[test]
    fn tokens_are_random_hex() {
        let a = random_token();
        assert_eq!(a.len(), 32);
        assert_ne!(a, random_token());
    }
}
