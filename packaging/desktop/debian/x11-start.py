"""Ask the X11 window manager to map the browser initially minimized."""
import os
import sys

from Xlib import X, Xatom, Xutil, display


def request_minimized(connection, xid):
    window = connection.create_resource_object("window", xid)
    pid = window.get_full_property(connection.intern_atom("_NET_WM_PID"), Xatom.CARDINAL)
    if pid is None or pid.format != 32 or list(pid.value) != [os.getppid()]:
        return False
    if window.get_attributes().map_state != X.IsUnmapped:
        return False

    # Preserve Chromium's other hints, in particular input and window group.
    hints = window.get_wm_hints() or {"flags": 0}
    hints["flags"] |= Xutil.StateHint
    hints["initial_state"] = Xutil.IconicState
    window.set_wm_hints(hints)
    applied = window.get_wm_hints()
    return bool(applied and applied.flags & Xutil.StateHint and applied.initial_state == Xutil.IconicState)


if __name__ == "__main__":
    server = display.Display()
    try:
        sys.exit(0 if request_minimized(server, int(sys.argv[1])) else 1)
    finally:
        server.close()
