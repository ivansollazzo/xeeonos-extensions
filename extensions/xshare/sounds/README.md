# The sound of Sharing

`files/usr/share/xshare/sounds/receive.oga` plays once when something
arrives: the question Accept / Decline, the first notification of what a
trusted device sends, a text or a link. Updates of the same notification
(the progress) stay silent. The agent passes it as the `sound-file` hint of
the notification; the notification server plays it, so it is silent when
the system sounds are off (Settings > Sound > Alert Sound "None", that is
`org.gnome.desktop.sound event-sounds`) or the app's sounds are off
(Settings > Notifications > Sharing). With Do Not Disturb on, the agent
leaves the sound out (GNOME would still play it with the urgent question).

It is original, drawn by `generate.py` with the instruments of Duetto, the
XeeonOS sound theme (`desktop/sounds/generate.py` in
<https://github.com/xeeonos/core>): four notes going up step by step, as
every "yes" in Duetto, like an antenna picking up a signal; the last one
rings longer.
