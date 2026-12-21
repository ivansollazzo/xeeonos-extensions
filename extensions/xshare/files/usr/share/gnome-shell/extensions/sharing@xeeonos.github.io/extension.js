// Sharing in the GNOME quick settings (part of the XeeonOS extension
// xshare): a button that shows who can send files to this computer, with a
// menu to change it (No One, Everyone for 10 Minutes, Everyone on This
// Network) and to open the Sharing window.
//
// It talks to the service with the command line (`xshare status --json`,
// `xshare visibility ...`), like any other client. It also offers the agent
// a way to copy a received text to the clipboard (D-Bus
// org.xeeonos.Sharing.Shell.Copy): on Wayland only the shell can set the
// clipboard without a window of its own.

import Clutter from 'gi://Clutter';
import Gio from 'gi://Gio';
import GLib from 'gi://GLib';
import GObject from 'gi://GObject';
import St from 'gi://St';

import * as Main from 'resource:///org/gnome/shell/ui/main.js';
import * as PopupMenu from 'resource:///org/gnome/shell/ui/popupMenu.js';
import {Extension} from 'resource:///org/gnome/shell/extensions/extension.js';
import {QuickMenuToggle, SystemIndicator} from 'resource:///org/gnome/shell/ui/quickSettings.js';

const ICON = '/usr/share/xshare/icons/hicolor/scalable/actions/xshare-share-symbolic.svg';
const WINDOW = 'xshare-window';

// The words of the button, in the languages of XeeonOS.
const WORDS = {
    en: {
        sharing: 'Sharing', who: 'Who can send you files', off: 'No One', '10min': 'Everyone for 10 Minutes',
        everyone: 'Everyone on This Network', everyoneShort: 'Everyone', open: 'Open Sharing', left: '%d min left',
    },
    it: {
        sharing: 'Condivisione', who: 'Chi può inviarti file', off: 'Nessuno', '10min': 'Tutti per 10 minuti',
        everyone: 'Tutti su questa rete', everyoneShort: 'Tutti', open: 'Apri Condivisione', left: 'ancora %d min',
    },
    de: {
        sharing: 'Freigabe', who: 'Wer dir Dateien senden kann', off: 'Niemand', '10min': 'Alle für 10 Minuten',
        everyone: 'Alle in diesem Netzwerk', everyoneShort: 'Alle', open: 'Freigabe öffnen', left: 'noch %d Min.',
    },
    fr: {
        sharing: 'Partage', who: 'Qui peut vous envoyer des fichiers', off: 'Personne', '10min': 'Tout le monde pendant 10 minutes',
        everyone: 'Tout le monde sur ce réseau', everyoneShort: 'Tout le monde', open: 'Ouvrir Partage', left: 'encore %d min',
    },
    es: {
        sharing: 'Compartir', who: 'Quién puede enviarte archivos', off: 'Nadie', '10min': 'Todos durante 10 minutos',
        everyone: 'Todos en esta red', everyoneShort: 'Todos', open: 'Abrir Compartir', left: 'quedan %d min',
    },
    // pt_BR (GLib also gives "pt").
    pt: {
        sharing: 'Compartilhamento', who: 'Quem pode enviar arquivos para você', off: 'Ninguém', '10min': 'Todos por 10 minutos',
        everyone: 'Todos nesta rede', everyoneShort: 'Todos', open: 'Abrir Compartilhamento', left: 'faltam %d min',
    },
};

function words() {
    for (const name of GLib.get_language_names()) {
        const lang = name.split(/[_.@]/)[0];
        if (WORDS[lang])
            return WORDS[lang];
    }
    return WORDS.en;
}

const W = words();

const CHOICES = [
    ['off', W.off],
    ['10min', W['10min']],
    ['everyone', W.everyone],
];

const SHELL_XML = `
<node>
  <interface name="org.xeeonos.Sharing.Shell">
    <method name="Copy">
      <arg type="s" direction="in" name="text"/>
    </method>
  </interface>
</node>`;

// Runs `xshare ARGS`; resolves with its standard output.
function xshare(args) {
    return new Promise((resolve, reject) => {
        try {
            const proc = Gio.Subprocess.new(['xshare', ...args],
                Gio.SubprocessFlags.STDOUT_PIPE | Gio.SubprocessFlags.STDERR_SILENCE);
            proc.communicate_utf8_async(null, null, (p, res) => {
                try {
                    const [, out] = p.communicate_utf8_finish(res);
                    if (p.get_successful())
                        resolve(out);
                    else
                        reject(new Error(`xshare ${args.join(' ')} failed`));
                } catch (e) {
                    reject(e);
                }
            });
        } catch (e) {
            reject(e);
        }
    });
}

function minutesLeft(until) {
    const left = until - Math.floor(Date.now() / 1000);
    return Math.max(1, Math.ceil(left / 60));
}

const SharingToggle = GObject.registerClass(
class SharingToggle extends QuickMenuToggle {
    constructor() {
        super({
            title: W.sharing,
            gicon: Gio.icon_new_for_string(ICON),
            toggleMode: false,
        });
        this._state = {visibility: 'off', until: null};

        this.menu.setHeader(Gio.icon_new_for_string(ICON), W.sharing, W.who);
        this._items = {};
        for (const [value, label] of CHOICES) {
            const item = new PopupMenu.PopupMenuItem(label);
            const left = new St.Label({
                style_class: 'sharing-left',
                y_align: Clutter.ActorAlign.CENTER,
                x_expand: true,
                x_align: Clutter.ActorAlign.END,
            });
            item.add_child(left);
            item._left = left;
            item.connect('activate', () => this._set(value));
            this.menu.addMenuItem(item);
            this._items[value] = item;
        }
        this.menu.addMenuItem(new PopupMenu.PopupSeparatorMenuItem());
        this.menu.addAction(W.open, () => {
            Main.panel.closeQuickSettings();
            try {
                Gio.Subprocess.new([WINDOW], Gio.SubprocessFlags.NONE);
            } catch (e) {
                logError(e, 'Sharing: cannot open the window');
            }
        });

        // The button itself: on (everyone) or off.
        this.connect('clicked', () =>
            this._set(this._state.visibility === 'off' ? 'everyone' : 'off'));
        this.menu.connect('open-state-changed', (_m, open) => {
            if (open)
                this.refresh();
        });
    }

    async refresh() {
        try {
            const out = await xshare(['status', '--json']);
            const s = JSON.parse(out);
            this._state = {visibility: s.visibility, until: s.until};
            this.visible = true;
        } catch {
            // The service is off (the extension disabled): no button.
            this.visible = false;
            return;
        }
        this._sync();
    }

    _sync() {
        const {visibility, until} = this._state;
        const temporary = visibility === 'temporary' && until;
        this.checked = visibility !== 'off';
        if (temporary)
            this.subtitle = W.left.replace('%d', minutesLeft(until));
        else if (visibility === 'everyone')
            this.subtitle = W.everyoneShort;
        else
            this.subtitle = W.off;
        const current = temporary ? '10min' : visibility;
        for (const [value, item] of Object.entries(this._items)) {
            item.setOrnament(value === current
                ? PopupMenu.Ornament.CHECK : PopupMenu.Ornament.NONE);
            item._left.text = value === '10min' && temporary
                ? W.left.replace('%d', minutesLeft(until)) : '';
        }
    }

    async _set(value) {
        try {
            await xshare(['visibility', value]);
        } catch (e) {
            logError(e, 'Sharing');
        }
        await this.refresh();
    }
});

const SharingIndicator = GObject.registerClass(
class SharingIndicator extends SystemIndicator {
    constructor() {
        super();
        this._toggle = new SharingToggle();
        this.quickSettingsItems.push(this._toggle);
        this._toggle.refresh();
        // The 10 minutes run out on their own: keep the subtitle current.
        this._timer = GLib.timeout_add_seconds(GLib.PRIORITY_DEFAULT, 30, () => {
            this._toggle.refresh();
            return GLib.SOURCE_CONTINUE;
        });
    }

    destroy() {
        GLib.source_remove(this._timer);
        this.quickSettingsItems.forEach(item => item.destroy());
        super.destroy();
    }
});

export default class SharingExtension extends Extension {
    enable() {
        this._indicator = new SharingIndicator();
        Main.panel.statusArea.quickSettings.addExternalIndicator(this._indicator);

        this._dbus = Gio.DBusExportedObject.wrapJSObject(SHELL_XML, {
            Copy(text) {
                St.Clipboard.get_default().set_text(St.ClipboardType.CLIPBOARD, text);
            },
        });
        this._dbus.export(Gio.DBus.session, '/org/xeeonos/Sharing/Shell');
        this._name = Gio.bus_own_name(Gio.BusType.SESSION, 'org.xeeonos.Sharing.Shell',
            Gio.BusNameOwnerFlags.NONE, null, null, null);
    }

    disable() {
        Gio.bus_unown_name(this._name);
        this._dbus.unexport();
        this._indicator.destroy();
        this._indicator = this._dbus = this._name = null;
    }
}
