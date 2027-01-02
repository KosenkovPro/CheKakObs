"""Supply the missing window manager focus step only for the SDK's own Xvfb child."""

import ctypes as c
import os
from pathlib import Path
import sys


def focus(pid):
    if os.getenv("CK_SYNTHETIC_CI") != "1" or os.getenv("CK_SECOND") != "1":
        raise RuntimeError("Only for an isolated two-screen CI display")
    args = Path(f"/proc/{pid}/cmdline").read_bytes().split(b"\0")
    if args[1:3] != [b"--mcp-stdio", b"--vault"] or b"/target/checks/interop-" not in args[3]:
        raise RuntimeError("Expected the synthetic desktop SDK child")

    x = c.CDLL("libX11.so.6")
    ptr, xid, uint = c.c_void_p, c.c_ulong, c.c_uint
    x.XOpenDisplay.restype = ptr
    display = ptr(x.XOpenDisplay(None))
    if not display or x.XScreenCount(display) < 2:
        raise RuntimeError("No second X screen")
    x.XRootWindow.restype = xid
    x.XInternAtom.restype = xid
    root = xid(x.XRootWindow(display, 1))
    atom = xid(x.XInternAtom(display, b"_NET_WM_PID", 1))
    windows, count = c.POINTER(xid)(), uint()
    parent, actual = xid(), xid()
    if not atom or not x.XQueryTree(display, root, c.byref(actual), c.byref(parent),
                                   c.byref(windows), c.byref(count)):
        raise RuntimeError("Cannot inspect the secondary root")
    matches = []
    for i in range(count.value):
        w = xid(windows[i])
        kind, fmt, size, rest = xid(), c.c_int(), xid(), xid()
        data = c.POINTER(xid)()
        result = x.XGetWindowProperty(display, w, atom, c.c_long(0), c.c_long(1),
                                      0, xid(6), c.byref(kind), c.byref(fmt), c.byref(size),
                                      c.byref(rest), c.byref(data))
        if not result and data and fmt.value == 32 and size.value == 1 and data[0] == pid:
            matches.append(w)
        if data:
            x.XFree(data)
    x.XFree(windows)
    if len(matches) != 1:
        raise RuntimeError(f"Expected one SDK window on screen 2, got {len(matches)}")
    x.XSetInputFocus(display, matches[0], 2, xid(0))
    x.XSync(display, 0)
    x.XCloseDisplay(display)


if __name__ == "__main__":
    focus(int(sys.argv[1]))
