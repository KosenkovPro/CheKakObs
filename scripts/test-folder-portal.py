"""Private desktop portal for the synthetic MCP folder-picker scenario."""

import os
import sys
from pathlib import Path

import dbus.service
from dbus.mainloop.glib import DBusGMainLoop
from gi.repository import GLib

base = Path(sys.argv[1]).resolve(strict=True)
other = base / "Other"
if (base.parent != Path("target/checks").resolve() or not base.name.startswith("interop-")
        or not other.is_dir() or other.is_symlink() or any(other.iterdir())
        or os.environ.get("CK_SYNTHETIC_CI") != "1"):
    raise SystemExit("Synthetic test directories required")

DBusGMainLoop(set_as_default=True)
bus = dbus.SessionBus()
name = dbus.service.BusName("org.freedesktop.portal.Desktop", bus, do_not_queue=True)
loop = GLib.MainLoop()
requests = []


class Request(dbus.service.Object):
    @dbus.service.signal("org.freedesktop.portal.Request", signature="ua{sv}")
    def Response(self, status, data):
        pass


class Portal(dbus.service.Object):
    @dbus.service.method("org.freedesktop.DBus.Properties", in_signature="ss", out_signature="v")
    def Get(self, interface, prop):
        if interface == "org.freedesktop.portal.FileChooser" and prop == "version":
            return dbus.UInt32(4)
        raise dbus.exceptions.DBusException("Unsupported portal property")

    @dbus.service.method("org.freedesktop.portal.FileChooser", in_signature="ssa{sv}",
                         out_signature="o", sender_keyword="sender")
    def OpenFile(self, parent, title, options, sender=None):
        if not options.get("directory") or options.get("multiple") or len(requests) >= 2:
            raise dbus.exceptions.DBusException("Expected one folder")
        caller = sender[1:].replace(".", "_")
        path = f"/org/freedesktop/portal/desktop/request/{caller}/{options['handle_token']}"
        request = Request(bus, path)
        requests.append(request)
        cancel = len(requests) == 1
        data = {} if cancel else {"uris": dbus.Array([other.as_uri()], signature="s")}
        GLib.timeout_add(100, request.Response, int(cancel), data)
        return path


portal = Portal(bus, "/org/freedesktop/portal/desktop")
GLib.io_add_watch(sys.stdin, GLib.IO_HUP, lambda *_: loop.quit())
GLib.timeout_add_seconds(90, loop.quit)
print(os.environ["DBUS_SESSION_BUS_ADDRESS"], flush=True)
loop.run()
