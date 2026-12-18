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

const CHOICES = [
    ['off', 'No One'],
    ['10min', 'Everyone for 10 Minutes'],
    ['everyone', 'Everyone on This Network'],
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
            title: 'Sharing',
            gicon: Gio.icon_new_for_string(ICON),
            toggleMode: false,
        });
        this._state = {visibility: 'off', until: null};

        this.menu.setHeader(Gio.icon_new_for_string(ICON), 'Sharing', 'Who can send you files');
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
        this.menu.addAction('Open Sharing', () => {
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
            this.subtitle = `${minutesLeft(until)} min left`;
        else if (visibility === 'everyone')
            this.subtitle = 'Everyone';
        else
            this.subtitle = 'No One';
        const current = temporary ? '10min' : visibility;
        for (const [value, item] of Object.entries(this._items)) {
            item.setOrnament(value === current
                ? PopupMenu.Ornament.CHECK : PopupMenu.Ornament.NONE);
            item._left.text = value === '10min' && temporary
                ? `${minutesLeft(until)} min left` : '';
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
