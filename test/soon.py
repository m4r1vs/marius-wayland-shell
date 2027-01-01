"""Opens a menu and presses keys in its first moment, for check.sh: soon.py SHELL MENU SECONDS KEY…

The power menu only waits 300 ms for logind. On a busy machine a process for each key takes longer than that, so there
is one for all of them, and it runs before the menu opens. SECONDS begin with the first frame of the window: before it,
the window below still has the keyboard."""
import os
import subprocess
import sys
import time

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), "../sandbox"))
import inputd  # noqa: E402

shell, menu, seconds, *keys = sys.argv[1:]
subprocess.run([shell, "menu", menu], check=True)
until = time.monotonic() + 3
while subprocess.check_output([shell, "stats"]) == b"nothing shown\n" and time.monotonic() < until:
    time.sleep(0.002)
time.sleep(float(seconds))
for key in keys:
    inputd.client(["combo", key])
