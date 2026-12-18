# "Share…" in the right-click menu of Files (Nautilus): opens the Sharing
# window (xshare-window) with the selected files and folders. Part of the
# XeeonOS extension xshare.
import subprocess

from gi.repository import GObject, Nautilus


class SharingMenu(GObject.GObject, Nautilus.MenuProvider):
    def _share(self, _item, files, link=False):
        paths = [f.get_location().get_path() for f in files]
        paths = [p for p in paths if p]
        if paths:
            args = ["xshare-window"] + (["--link"] if link else []) + paths
            subprocess.Popen(args, start_new_session=True)

    def get_file_items(self, files):
        # Only local files: the service sends what the user can open.
        if not files or any(f.get_location().get_path() is None for f in files):
            return []
        share = Nautilus.MenuItem(
            name="XShare::Share", label="Share…", tip="Send to a device nearby"
        )
        share.connect("activate", self._share, files)
        link = Nautilus.MenuItem(
            name="XShare::Link",
            label="Share via Link…",
            tip="A link and QR code for any browser on your network",
        )
        link.connect("activate", self._share, files, True)
        return [share, link]
