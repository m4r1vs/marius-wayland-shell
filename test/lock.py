"""Locks the session of a sandbox for some seconds and unlocks it again: lock.py SECONDS. It is the protocol of every lock
screen (ext-session-lock-v1) without a screen, so nothing asks for a password. Only in a sandbox"""
import os
import sys
import time

if os.environ.get("XDG_RUNTIME_DIR") != "/tmp/sbx" or not os.path.exists("/tmp/sbx/hypr"):
    sys.exit("only in a sandbox")
sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", "sandbox"))
from inputd import Wayland  # noqa: E402

wl = Wayland()
manager = wl.bind("ext_session_lock_manager_v1", 1)
lock = wl.new()
wl.send(manager, 1, "u", lock)
wl.sync()
try:
    time.sleep(float(sys.argv[1]))
finally:
    wl.send(lock, 2)
    wl.sync()
