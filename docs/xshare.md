# Sharing (xshare)

Sharing sends files, folders, text and links between the devices nearby, like AirDrop, with the
[LocalSend](https://localsend.org) v2 protocol: it works with LocalSend on
Android, iPhone, iPad, Windows, macOS and Linux, and with any other XeeonOS.
`xshare` is the name of the sources, the program, the extension and the
package; the user only ever sees "Sharing".

It is the optional extension `xshare` (`sudo xctl extensions enable xshare`,
then restart: GNOME Shell and the file managers load its button and menus
only when they start).
It is written for XeeonOS but depends on nothing of it beyond the firewall
hooks: any Linux distribution with systemd, polkit and a desktop that shows
freedesktop notifications (GNOME, KDE Plasma, Cinnamon, Xfce, MATE...) can run it.

The interface speaks the languages of XeeonOS: English, Italian, German,
French, Spanish and Portuguese (Brazil); "Sharing" is "Condivisione",
"Freigabe", "Partage", "Compartir", "Compartilhamento". The translations
are `source/po/<language>.po`, built into the program (no files to install).
After changing texts, in the XeeonOS repository:
`tools/po-extract.py xshare po/xshare.pot src/*.rs window/src/*.rs` (from
`source/`), then `msgmerge --update` each `.po`. The GNOME Shell button and the
Files menu have their own small tables (`WORDS`).

## What the user sees

- **"Share…" in the file manager** (right click on files or folders):
  Files (Nautilus, through `python-nautilus`). It opens
  the **Sharing window**: what is being sent (thumbnails, "+" to add files,
  folders, a text or link, or the clipboard; drag and drop works too) and
  the devices nearby. A click on a device sends; the window closes and one
  notification follows the transfer (waiting, %, sent or declined). If the
  other device asks for a PIN, a small dialog asks for it. "Add…" reaches a
  device by its IP address (and can trust it).
- **"Share via Link…"** (also the QR button of the window): a QR code and
  a link (`http://<address>:53317`) for any browser on the network, no app
  needed. Optional confirmation for each download and PIN; it shows how
  many times it was downloaded and by what (e.g. "iPhone (Safari)"). The
  share ends when the window is closed.
- **Receiving**: a notification with Accept and Decline (or Allow for a
  download from the link page). A click on the notification itself opens
  the request window (who, the files, "Trust this device"). A received text
  or link gets Copy and Open in Browser.
- **History** (clock button of the window): sent and received, by day, with
  Show in Folder and Copy.
- **Preferences** (menu of the window): name, folder for received files,
  who can send you files, PIN, trusted devices (+ adds one: the devices
  nearby, or by IP address), port, search address by address.
- **GNOME quick settings**: a "Sharing" button (symbolic icon) with a menu
  No One / Everyone for 10 Minutes (minutes left) / Everyone on This
  Network / Open Sharing. The GNOME Shell extension
  `sharing@xeeonos.github.io` is installed system-wide and turned on by
  the agent at the first login after the extension is enabled: it waits
  for GNOME Shell, adds it to the user's `org.gnome.shell
  enabled-extensions` and checks it; turning it off in Extensions is
  respected afterwards.
- **Sharing** in the app grid opens the window to pick files.

## How it works

```
 phone / other PC  ── LocalSend (HTTPS 53317/tcp, multicast 53317/udp) ──┐
                                                                         │
 xshared.service (system, user "xshare", no access to /home) ◄───────────┘
      │  /run/xshare/socket (unix, SOCK_SEQPACKET, open files passed as fds)
      ├── xshare-agent@<uid>.service (system template, runs as the user)
      │      notifications Accept/Decline, progress, Open / Show in folder;
      │      creates the files received in the user's Downloads
      ├── xshare-window (GTK 4 / libadwaita, any user)
      │      the window, the file manager menus and the quick settings
      │      open it; it talks to the service like the command line
      └── xshare (command line, any user)
             opens the files to send and passes them to the service
```

- **Always in the background.** `xshared.service` starts at boot; nothing
  has to be opened.
- **The network side has no access to homes.** The service runs as the
  system user `xshare` (systemd-sysusers) with `ProtectHome=yes` and a strict
  sandbox. It never opens a user's file itself: whoever owns the file opens
  it and hands over the open descriptor (`SCM_RIGHTS`).
  A folder can be thousands of files (up to 10,000): the command line and
  the window send them 100 per message on the local socket (names and
  descriptors together), and the service puts the request back together.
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
- **Sound.** Something arriving (the question, what a trusted device
  sends, a text) plays a short sound once, when its notification appears
  (`extensions/xshare/sounds/`): silent with the system sounds off or Do
  Not Disturb on.
- **Sending.** The window and `xshare send` hand the open files to
  the service and returns at once unless asked to wait; one notification
  follows the transfer (waiting, %, sent, declined).
- **Who can send.** Visibility: off, 10 minutes, everyone (the default, as
  LocalSend). Optional PIN (4 to 12 digits).
- **Trusted devices**, as AirDrop does between one's own devices: what they
  send is saved right away in the received folder, without a question and
  without the PIN (a notification says it arrived). A trusted device is
  known by its fingerprint (SHA-256 of its certificate), never by its name
  or address: the service asks every sender for its certificate during
  the TLS handshake (optional, as LocalSend does; xshare and LocalSend send
  it), and trusts only a sender whose certificate has a trusted
  fingerprint. A sender that claims a trusted fingerprint without proving
  it is asked like anyone else. Added from the preferences (devices nearby
  or by IP address), with "Trust this device" on a request, or with
  `xshare trusted add`. A device added by address is also looked for at
  that address.
- **History** is kept by the service (`/var/lib/xshare/history.json`, the
  last 300 entries); each user sees their own.
- **Received folder**: Downloads by default, per user
  (`~/.config/xshare/settings.json`).
- **Identity.** A self-signed certificate made at the first start, also
  presented as client certificate when sending (LocalSend on iPhone requires
  it and checks it against the announced fingerprint)
  (`/var/lib/xshare/cert.pem`); the fingerprint other devices see is its
  SHA-256, as in LocalSend. Sending checks the other side the same way:
  every connection that sends something (the request, each file, a text)
  must show the certificate whose fingerprint the device announced, or
  nothing is sent ("answered with another certificate than the device's").
  Settings: `/var/lib/xshare/config.json`, shared
  by the users of the computer; only root or the user at the computer may
  change them.
- **Firewall.** Turning the extension on opens 53317/tcp and 53317/udp
  (`xctl firewall allow`); turning it off closes them again.

## Protocol

LocalSend v2 ([spec](https://github.com/localsend/protocol)): multicast
announcements on 224.0.0.167:53317, `register`, `info`, `prepare-upload`,
`upload`, `cancel`, `prepare-download`, `download` under
`/api/localsend/v2`, over HTTPS. One incoming transfer at a time (409 for
others while it is active), like LocalSend. A text or link arrives as one
`text/plain` file with the text in `preview` and is answered 204 (no
upload), as LocalSend does. The same port also answers plain HTTP (the
first byte tells TLS from HTTP), only for the share-via-link page and its
downloads, so browsers open it without a certificate warning.
"Search address by address" (off by default) also asks every address of
the local /24 networks, for networks that block multicast.

## Command line

```
xshare list [SECONDS]              devices nearby (looks for 3 seconds)
xshare send DEVICE FILE|FOLDER...  send to a device: its name, or an address
       [--pin PIN] [--quiet]
xshare send DEVICE --text TEXT     send a text or a link
xshare share FILE|FOLDER...        share via link until Ctrl+C
       [--pin PIN] [--no-confirm]
xshare status [--json]             this device, settings, requests waiting
xshare history [--json] | history clear
xshare accept [ID] | reject [ID]   answer a request
xshare visibility off|10min|everyone
xshare name NEW NAME               the name the others see
xshare pin off|NUMBER
xshare trusted [add DEVICE | remove NAME|FINGERPRINT]
xshare search-by-address on|off

xshare-window [FILE|FOLDER...]     the Sharing window
xshare-window --link FILE...       share via link
xshare-window --request ID         an incoming request
xshare-window --text ID            a text or link received
xshare-window --history | --preferences
```

## The code

`extensions/xshare/source/` (Rust workspace, no async runtime in the
service: one thread per connection):

| File | What |
| --- | --- |
| `main.rs` | the command line |
| `client.rs` | talking to the service (command line and window) |
| `daemon.rs` | the service: discovery, the LocalSend server and client, sessions, the local socket |
| `agent.rs` | the agent: notifications (D-Bus), files in Downloads, open / show in folder |
| `proto.rs` | LocalSend messages, safe file names |
| `net.rs` | multicast, HTTPS requests to other devices |
| `http.rs` | minimal HTTP/1.1 (bodies with length or chunked, size limits) |
| `tls.rs` | certificate, fingerprint, rustls configuration |
| `ipc.rs` | the unix socket with file descriptors |
| `config.rs` | settings |
| `history.rs` | the history |
| `share.rs` | share via link: the shared files and the browser pages |
| `user.rs` | per-user settings (received folder) |
| `i18n.rs` | the translations (po/), the texts of the notifications and pages |
| `window/` | `xshare-window`: the GTK 4 / libadwaita windows |

Outside the code, in `files/`: the GNOME Shell extension
(`usr/share/gnome-shell/extensions/sharing@xeeonos.github.io/`), the file
manager menu (`nautilus-python/`),
the app entry and the icons (`usr/share/xshare/icons/`).

`build.sh` checks format, clippy and unit tests and builds it in the Arch
container of the snapshot. The extension's `test` runs in a XeeonOS virtual
machine with a GNOME session: a LocalSend client made of curl (hidden,
accept, decline, PIN, damaged file, names leaving Downloads),
`xshare send` to itself with a folder, a text, share via link from a
browser, then screenshots of the quick settings, every window, the
notification and the Files menu (printed in the job log as `PNG64 <name>`
base64 lines: `grep '^PNG64 share ' log | cut -d' ' -f3 | base64 -d >
share.png`).

## Credits

- **[LocalSend](https://localsend.org)** by the LocalSend project
  ([github.com/localsend](https://github.com/localsend)): xshare speaks the
  LocalSend protocol v2 as its
  [specification](https://github.com/localsend/protocol) describes it
  (discovery, `register`, `prepare-upload`, `upload`, `cancel`, the
  download API, the certificate fingerprint as identity), so it works with
  the LocalSend apps. xshare is a new implementation in Rust: it contains
  no LocalSend code.
- The arrival sound is drawn with the generator of Duetto, the XeeonOS
  sound theme (github.com/xeeonos/core, `desktop/sounds`).
- The Rust crates in `source/Cargo.toml` (each under its own license),
  GTK 4 and libadwaita for the window.
