# What one user inside the container can reach of the display and the daemon's run directory.
# Run with `python3 -c` by users.rs, as nobody and as the daemon's user. Prints one
# "what: result" line per probe and never a secret: the cookie is used, not shown.
#
#   x11.py           every probe, without a cookie
#   x11.py --cookie  the X connection setups again with the cookie of the xauthority file
import errno
import glob
import socket
import struct
import sys

RUN = "/run/budeul-browser"


def failure(error):
    return errno.errorcode.get(error.errno, str(error.errno)) if error.errno else type(error).__name__


def pad(data):
    return data + b"\0" * (-len(data) % 4)


def setup(sock, name=b"", data=b""):
    """An X11 connection setup (little endian, protocol 11.0); the server's answer."""
    head = struct.pack("<cxHHHHxx", b"l", 11, 0, len(name), len(data))
    sock.sendall(head + pad(name) + pad(data))
    answer = sock.recv(8)
    if not answer:
        return "closed"
    return {0: "failed", 1: "success", 2: "authenticate"}.get(answer[0], "unknown")


def x_connect(family, address, auth=(b"", b"")):
    sock = socket.socket(family, socket.SOCK_STREAM)
    sock.settimeout(5)
    try:
        sock.connect(address)
    except OSError as error:
        return "connect " + failure(error)
    try:
        return "setup " + setup(sock, *auth)
    except OSError as error:
        return "setup " + failure(error)
    finally:
        sock.close()


def cookie():
    """The first MIT-MAGIC-COOKIE-1 entry of the xauthority file (big-endian lengths)."""
    with open(RUN + "/xauthority", "rb") as f:
        blob = f.read()
    at = 2
    while at < len(blob):
        fields = []
        for _ in range(4):
            (size,) = struct.unpack(">H", blob[at : at + 2])
            fields.append(blob[at + 2 : at + 2 + size])
            at += 2 + size
        if fields[2] == b"MIT-MAGIC-COOKIE-1":
            return fields[2], fields[3]
        at += 2
    return None


def unix_connect(path):
    sock = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
    try:
        sock.connect(path)
        return "connected"
    except OSError as error:
        return failure(error)
    finally:
        sock.close()


def read(path):
    try:
        with open(path, "rb") as f:
            f.read(1)
        return "read"
    except OSError as error:
        return failure(error)


displays = sorted(glob.glob("/tmp/.X11-unix/X*"))
print("displays:", " ".join(displays) or "none")
if "--cookie" in sys.argv:
    auth = cookie()
    print("cookie:", "found" if auth else "none")
    for path in displays:
        print(path + " with the cookie:", x_connect(socket.AF_UNIX, path, auth or (b"", b"")))
    sys.exit(0)
for path in displays:
    number = int(path.rsplit("X", 1)[1])
    print(path + ":", x_connect(socket.AF_UNIX, path))
    print("@" + path + ":", x_connect(socket.AF_UNIX, "\0" + path))
    print("tcp " + str(6000 + number) + ":", x_connect(socket.AF_INET, ("127.0.0.1", 6000 + number)))
print("xauthority:", read(RUN + "/xauthority"))
for name in ("vnc.sock", "control.sock", "agent.sock"):
    print(name + ":", unix_connect(RUN + "/" + name))
