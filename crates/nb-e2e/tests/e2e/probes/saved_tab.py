"""Wait for the test tab's URL in Chromium's latest session before the crash test."""

import sys
import time
from pathlib import Path

url = sys.argv[1].encode("ascii")
sessions = Path("/data/profile/Default/Sessions")
deadline = time.monotonic() + 15
while time.monotonic() < deadline:
    latest = max(sessions.glob("Session_*"), default=None)
    if latest is not None:
        try:
            if url in latest.read_bytes():
                break
        except FileNotFoundError:
            pass  # The session rotated while it was being read.
    time.sleep(0.2)
else:
    sys.exit("Chromium did not persist the test tab before the crash")
