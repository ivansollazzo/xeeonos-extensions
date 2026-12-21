# "Share…" in the right-click menu of Files (Nautilus): opens the Sharing
# window (xshare-window) with the selected files and folders. Part of the
# XeeonOS extension xshare.
import locale
import os
import subprocess

from gi.repository import GObject, Nautilus

# The menu's words, in the languages of XeeonOS.
WORDS = {
    "en": ("Share…", "Send to a device nearby", "Share via Link…",
           "A link and QR code for any browser on your network"),
    "it": ("Condividi…", "Invia a un dispositivo vicino", "Condividi tramite link…",
           "Un link e un codice QR per qualsiasi browser della tua rete"),
    "de": ("Teilen…", "An ein Gerät in der Nähe senden", "Über Link teilen…",
           "Ein Link und QR-Code für jeden Browser in deinem Netzwerk"),
    "fr": ("Partager…", "Envoyer à un appareil à proximité", "Partager par lien…",
           "Un lien et un code QR pour tout navigateur de votre réseau"),
    "es": ("Compartir…", "Enviar a un dispositivo cercano", "Compartir con un enlace…",
           "Un enlace y un código QR para cualquier navegador de tu red"),
    "pt": ("Compartilhar…", "Enviar para um dispositivo próximo", "Compartilhar por link…",
           "Um link e um código QR para qualquer navegador da sua rede"),
}


def _words():
    for var in ("LANGUAGE", "LC_ALL", "LC_MESSAGES", "LANG"):
        value = os.environ.get(var)
        if value:
            lang = value.split(":")[0].split("_")[0].split(".")[0]
            return WORDS.get(lang, WORDS["en"])
    return WORDS.get((locale.getlocale()[0] or "en").split("_")[0], WORDS["en"])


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
        share_label, share_tip, link_label, link_tip = _words()
        share = Nautilus.MenuItem(name="XShare::Share", label=share_label, tip=share_tip)
        share.connect("activate", self._share, files)
        link = Nautilus.MenuItem(
            name="XShare::Link",
            label=link_label,
            tip=link_tip,
        )
        link.connect("activate", self._share, files, True)
        return [share, link]
