# Gaming

Optional system extension `gaming` (see [extensions.md](https://github.com/xeeonos/core/blob/testing/docs/extensions.md)):
better performance in games. The games themselves come from Flathub
(Steam, Heroic, Lutris in GNOME Software), and so do MangoHud and
Gamescope (as Flatpak extensions of those apps).

```
sudo xctl extensions enable gaming
```

What it adds:

- **GameMode**: while a game runs, the CPU and the GPU run at full power
  and the game comes first. Steam from Flathub asks for it by itself
  through the desktop portal; for other games, start them with
  `gamemoderun <game>` (in Steam: launch options `gamemoderun %command%`).
  Any user at the computer may use it (no group needed).
- **No split-lock slowdown**: some games (mostly Windows games on Proton)
  use "split locks", which the kernel slows down on purpose on recent
  processors; `kernel.split_lock_mitigate=0` turns that off. Turned off,
  the extension puts the kernel's default back.

The CPU scheduler scx_lavd, made for games and interactive use, is not
part of the extension any more: XeeonOS runs it on every installed system
(`xeeonos-scheduler.service`, see
[performance.md](https://github.com/xeeonos/core/blob/testing/docs/performance.md)).

Turning it off (`sudo xctl extensions disable gaming`) leaves the system as
it was.

## Test

`extensions/gaming/test`, in a XeeonOS virtual machine: GameMode is there, split locks are not slowed down.
