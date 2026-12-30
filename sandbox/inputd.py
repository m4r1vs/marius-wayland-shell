"""Virtual pointer and keyboard of a sandbox, kept for as long as the instance runs.

A tool like wlrctl creates its pointer for one command. The seat then has no pointer in
between, clients release theirs and lose the click. This one stays, so hover, enter/leave
and clicks behave like with real hardware. It speaks the Wayland wire protocol itself
(wlr-virtual-pointer-unstable-v1, virtual-keyboard-unstable-v1) and needs only Python.

  inputd.py serve WxH          (logical size of the output)
  inputd.py combo SUPER+SHIFT+d [MS]  (physical keys of a US keyboard, for binds; MS keeps it down)
  inputd.py move X Y [MS] | down BTN | up BTN | click BTN [COUNT] | scroll DY [DX]
"""
import array
import os
import socket
import struct
import sys
import time

CTL = os.path.join(os.environ["XDG_RUNTIME_DIR"], "input.sock")
BTN = {"left": 0x110, "right": 0x111, "middle": 0x112, "back": 0x113, "forward": 0x114}
# Evdev code and bit in the modifier mask
MODS = {"shift": (42, 1), "ctrl": (29, 4), "alt": (56, 8), "super": (125, 64)}
KEYS = {"esc": 1, "escape": 1, "backspace": 14, "tab": 15, "enter": 28, "return": 28, "space": 57,
        "home": 102, "up": 103, "pageup": 104, "left": 105, "right": 106, "end": 107,
        "down": 108, "pagedown": 109, "delete": 111, "f11": 87, "f12": 88}
KEYS |= {f"f{i}": 58 + i for i in range(1, 11)}
for first, row in ((2, "1234567890-="), (16, "qwertyuiop[]"), (30, "asdfghjkl;'`"),
                   (43, "\\zxcvbnm,./")):
    KEYS |= {c: first + i for i, c in enumerate(row)}
KEYMAP = b"""xkb_keymap {
  xkb_keycodes { include "evdev+aliases(qwerty)" };
  xkb_types { include "complete" };
  xkb_compat { include "complete" };
  xkb_symbols { include "pc+us+inet(evdev)" };
};\0"""


def client(args):
    s = socket.socket(socket.AF_UNIX)
    s.connect(CTL)
    s.sendall((" ".join(args) + "\n").encode())
    answer = s.makefile().readline().strip()
    if answer != "ok":
        sys.exit(f"input: {answer or 'no answer'}")


class Wayland:
    def __init__(self):
        self.s = socket.socket(socket.AF_UNIX)
        self.s.connect(os.path.join(os.environ["XDG_RUNTIME_DIR"], os.environ["WAYLAND_DISPLAY"]))
        self.next, self.buf, self.globals = 2, b"", {}
        self.registry = self.new()
        self.send(1, 1, "u", self.registry)
        self.sync()

    def new(self):
        self.next += 1
        return self.next - 1

    def send(self, obj, op, fmt="", *args, fd=None):
        body = b""
        for f, v in zip(fmt, args):
            if f == "s":
                raw = v.encode() + b"\0"
                body += struct.pack("=I", len(raw)) + raw + b"\0" * (-len(raw) % 4)
            else:
                body += struct.pack("=" + {"u": "I", "i": "i"}[f], v)
        msg = struct.pack("=II", obj, (8 + len(body)) << 16 | op) + body
        anc = [] if fd is None else [(socket.SOL_SOCKET, socket.SCM_RIGHTS, array.array("i", [fd]))]
        self.s.sendmsg([msg], anc)

    def sync(self):
        cb = self.new()
        self.send(1, 0, "u", cb)
        while True:
            while len(self.buf) >= 8:
                obj, so = struct.unpack_from("=II", self.buf)
                size, op = so >> 16, so & 0xFFFF
                if len(self.buf) < size:
                    break
                body, self.buf = self.buf[8:size], self.buf[size:]
                if obj == 1 and op == 0:
                    sys.exit(f"wayland error {body!r}")
                if obj == self.registry and op == 0:
                    name, n = struct.unpack_from("=II", body)
                    iface = body[8:8 + n - 1].decode()
                    self.globals[iface] = (name, struct.unpack("=I", body[-4:])[0])
                if obj == cb:
                    return
            data = self.s.recv(65536)
            if not data:
                sys.exit("compositor is gone")
            self.buf += data

    def bind(self, iface, version):
        name, have = self.globals[iface]
        i = self.new()
        self.send(self.registry, 0, "usuu", name, iface, min(version, have), i)
        return i


def now():
    return int(time.monotonic() * 1000) & 0xFFFFFFFF


def serve(size):
    w, h = (round(float(v)) for v in size.split("x"))
    wl = Wayland()
    seat = wl.bind("wl_seat", 5)
    pm = wl.bind("zwlr_virtual_pointer_manager_v1", 1)
    ptr = wl.new()
    wl.send(pm, 0, "uu", seat, ptr)
    km = wl.bind("zwp_virtual_keyboard_manager_v1", 1)
    kbd = wl.new()
    wl.send(km, 0, "uu", seat, kbd)
    fd = os.memfd_create("keymap")
    os.write(fd, KEYMAP)
    wl.send(kbd, 0, "uu", 1, len(KEYMAP), fd=fd)
    wl.sync()
    pos = [w / 2, h / 2]

    def move(x, y):
        # Subpixel positions: the extent is the output size times 100
        wl.send(ptr, 1, "uuuuu", now(), round(x * 100), round(y * 100), w * 100, h * 100)
        wl.send(ptr, 4)
        pos[:] = [x, y]

    def button(name, state):
        wl.send(ptr, 2, "uuu", now(), BTN[name], state)
        wl.send(ptr, 4)
        wl.sync()

    def run(a):
        if a[0] == "move":
            x, y, ms = float(a[1]), float(a[2]), float(a[3]) if len(a) > 3 else 0
            if not (0 <= x <= w and 0 <= y <= h):
                raise ValueError(f"outside of {w}x{h}")
            steps, (x0, y0) = max(1, round(ms / 8)), pos
            for i in range(1, steps + 1):
                move(x0 + (x - x0) * i / steps, y0 + (y - y0) * i / steps)
                if steps > 1:
                    time.sleep(ms / steps / 1000)
        elif a[0] in ("down", "up"):
            button(a[1], int(a[0] == "down"))
        elif a[0] == "click":
            for _ in range(int(a[2]) if len(a) > 2 else 1):
                button(a[1], 1)
                time.sleep(0.03)
                button(a[1], 0)
                time.sleep(0.05)
        elif a[0] == "combo":
            *mods, key = a[1].lower().split("+")
            code, held, mask = KEYS[key], [MODS[m] for m in mods], 0
            for c, bit in held:
                mask |= bit
                wl.send(kbd, 1, "uuu", now(), c, 1)
                wl.send(kbd, 2, "uuuu", mask, 0, 0, 0)
            for state in (1, 0):
                wl.send(kbd, 1, "uuu", now(), code, state)
                wl.sync()
                time.sleep(float(a[2]) / 1000 if state and len(a) > 2 else 0.02)
            for c, bit in reversed(held):
                mask &= ~bit
                wl.send(kbd, 1, "uuu", now(), c, 0)
                wl.send(kbd, 2, "uuuu", mask, 0, 0, 0)
        elif a[0] == "scroll":
            for axis, v in enumerate(a[1:3]):
                if float(v):
                    wl.send(ptr, 5, "u", 0)
                    wl.send(ptr, 7, "uuii", now(), axis, round(float(v) * 15 * 256), round(float(v)))
            wl.send(ptr, 4)
        else:
            raise ValueError("unknown command")
        wl.sync()

    move(*pos)
    wl.sync()
    srv = socket.socket(socket.AF_UNIX)
    srv.bind(CTL)
    srv.listen()
    while True:
        c, _ = srv.accept()
        try:
            run(c.makefile().readline().split())
            c.sendall(b"ok\n")
        except (ValueError, IndexError, KeyError) as e:
            c.sendall(f"{type(e).__name__} {e}\n".encode())
        except OSError:
            sys.exit("compositor is gone")
        finally:
            c.close()


if __name__ == "__main__":
    if sys.argv[1] == "serve":
        serve(sys.argv[2])
    else:
        client(sys.argv[1:])
