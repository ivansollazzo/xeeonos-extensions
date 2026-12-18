# Sharing (xshare)

Sharing ("Condivisione" in Italian) sends files and folders between
the devices nearby, like AirDrop, with the
[LocalSend](https://localsend.org) v2 protocol: it works with LocalSend on
Android, iPhone, iPad, Windows, macOS and Linux, and with any other XeeonOS.
`xshare` is the name of the sources, the program, the extension and the
package; the user only ever sees "Sharing".

It is the optional extension `xshare` (`sudo xctl extensions enable xshare`).
It is written for XeeonOS but depends on nothing of it beyond the firewall
hooks: any Linux distribution with systemd, polkit and a desktop that shows
freedesktop notifications (GNOME, KDE Plasma, Cinnamon, Xfce, MATE...) can run it.

This first step brings the service, the notifications and the command line.
The window to pick a device, "Share" in the file managers, text and links,
share via link, history and the GNOME quick settings tile come in the next
steps (the approved mockups are in the project).

## How it works

```
 phone / other PC  ── LocalSend (HTTPS 53317/tcp, multicast 53317/udp) ──┐
                                                                         │
 xshared.service (system, user "xshare", no access to /home) ◄───────────┘
      │  /run/xshare/socket (unix, SOCK_SEQPACKET, open files passed as fds)
      ├── xshare-agent@<uid>.service (system template, runs as the user)
      │      notifications Accept/Decline, progress, Open / Show in folder;
      │      creates the files received in the user's Downloads
      └── xshare (command line, any user)
             opens the files to send and passes them to the service
```

- **Always in the background.** `xshared.service` starts at boot; nothing
  has to be opened.
- **The network side has no access to homes.** The service runs as the
  system user `xshare` (systemd-sysusers) with `ProtectHome=yes` and a strict
  sandbox. It never opens a user's file itself: whoever owns the file opens
  it and hands over the open descriptor (`SCM_RIGHTS`).
- **One agent per user at the computer.** When something arrives, the
  service starts `xshare-agent@<uid>.service` for the active user of seat0
  (polkit rule `50-xshare.rules`: the user `xshare` may start only these
  units). The agent runs as that user, with their session bus, and stops
  with their session.
- **Receiving.** A request shows a notification with Accept and Decline.
  Accept, and the transfer goes on in the background with one notification
  that updates itself (receiving, %, received with Open and Show in folder).
  Files go to the XDG Downloads folder (`~/.config/user-dirs.dirs`), never
  over an existing file (`photo (2).jpg`); a name that tries to leave
  Downloads (`../`, absolute paths) is kept inside it. A file whose SHA-256
  does not match is deleted and refused (422).
- **Sending.** `xshare send` (and later the window) hands the open files to
  the service and returns at once unless asked to wait; one notification
  follows the transfer (waiting, %, sent, declined).
- **Who can send.** Visibility: off, 10 minutes, everyone (the default, as
  LocalSend). Optional PIN (4 to 12 digits). Favorites can be accepted
  without a question; since a LocalSend sender has no client certificate, a
  favorite is recognised by its fingerprint *and* the address it was last
  seen at.
- **Identity.** A self-signed certificate made at the first start
  (`/var/lib/xshare/cert.pem`); the fingerprint other devices see is its
  SHA-256, as in LocalSend. Settings: `/var/lib/xshare/config.json`, shared
  by the users of the computer; only root or the user at the computer may
  change them.
- **Firewall.** Turning the extension on opens 53317/tcp and 53317/udp
  (`xctl firewall allow`); turning it off closes them again.

## Protocol

LocalSend v2 ([spec](https://github.com/localsend/protocol)): multicast
announcements on 224.0.0.167:53317, `register`, `info`, `prepare-upload`,
`upload`, `cancel` under `/api/localsend/v2`, over HTTPS. One incoming
transfer at a time (409 for others while it is active), like LocalSend.
Not yet: the download API (share via link) and the HTTP fallback scan of
the whole subnet.

## Command line

```
xshare list [SECONDS]              devices nearby (looks for 3 seconds)
xshare send DEVICE FILE|FOLDER...  send to a device: its name, or an address
       [--pin PIN] [--quiet]
xshare status                      this device, settings, requests waiting
xshare accept [ID] | reject [ID]   answer a request
xshare visibility off|10min|everyone
xshare name NEW NAME               the name the others see
xshare pin off|NUMBER
xshare favorites [add DEVICE | remove NAME | auto on|off]
```

## The code

`extensions/xshare/source/` (Rust, no async runtime: one thread per
connection):

| File | What |
| --- | --- |
| `main.rs` | the command line |
| `daemon.rs` | the service: discovery, the LocalSend server and client, sessions, the local socket |
| `agent.rs` | the agent: notifications (D-Bus), files in Downloads, open / show in folder |
| `proto.rs` | LocalSend messages, safe file names |
| `net.rs` | multicast, HTTPS requests to other devices |
| `http.rs` | minimal HTTP/1.1 (bodies with length or chunked, size limits) |
| `tls.rs` | certificate, fingerprint, rustls configuration |
| `ipc.rs` | the unix socket with file descriptors |
| `config.rs` | settings |
| `i18n.rs` | Italian and English texts of the notifications |

`build.sh` checks format, clippy and unit tests and builds it in the Arch
container of the snapshot. The extension's `test` runs in a XeeonOS virtual
machine with a GNOME session: a LocalSend client made of curl (hidden,
accept, decline, PIN, damaged file, names leaving Downloads) and
`xshare send` to itself with a folder.
