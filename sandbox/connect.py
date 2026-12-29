"""connect.py SOCKET cmd...   runs cmd with WAYLAND_SOCKET, an open connection to SOCKET."""
import os
import socket
import sys

s = socket.socket(socket.AF_UNIX)
s.connect(sys.argv[1])
s.set_inheritable(True)
os.environ["WAYLAND_SOCKET"] = str(s.fileno())
os.execvp(sys.argv[2], sys.argv[2:])
