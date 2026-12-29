"""Time from spawning a command to its layer surface, inside a sandbox.

mapped   socket2 event "openlayer": Hyprland got the first buffer of the surface.
visible  (--pixels) end of the first screenshot that differs from the one before the
         spawn. Upper bound, its resolution is the time one grim call takes.
"""
import argparse
import os
import re
import signal
import socket
import statistics
import subprocess
import time

p = argparse.ArgumentParser(prog="ttff")
p.add_argument("-n", type=int, default=5, help="runs")
p.add_argument("--ns", default=".*", help="regex for the layer namespace")
p.add_argument("--timeout", type=float, default=15)
p.add_argument("--pixels", action="store_true", help="also wait for changed pixels")
p.add_argument("--no-layer", action="store_true",
               help="do not wait for openlayer (surface that stays mapped); needs --pixels")
p.add_argument("--close", help="shell command that closes the surface again, for a "
               "resident shell where the measured command only triggers it")
p.add_argument("--settle", type=float, default=0.6, help="pause between runs")
p.add_argument("cmd", nargs=argparse.REMAINDER)
a = p.parse_args()
cmd = a.cmd[1:] if a.cmd[:1] == ["--"] else a.cmd
if not cmd or (a.no_layer and not a.pixels):
    p.error("needs a command, and --pixels together with --no-layer")


def grab():
    return subprocess.run(["grim", "-t", "ppm", "-"], stdout=subprocess.PIPE,
                          check=True).stdout


def wait_event(sock, name, until):
    buf = b""
    while time.monotonic() < until:
        sock.settimeout(max(0.001, until - time.monotonic()))
        try:
            data = sock.recv(4096)
        except TimeoutError:
            break
        now = time.monotonic()
        buf += data
        *lines, buf = buf.split(b"\n")
        for line in lines:
            ev, _, ns = line.decode(errors="replace").partition(">>")
            if ev == name and re.search(a.ns, ns):
                return now, ns
    return None, None


def show(name, v):
    if v:
        print(f"{name:8} median {statistics.median(v):7.1f} ms  min {min(v):7.1f}  "
              f"max {max(v):7.1f}  ({' '.join(f'{x:.0f}' for x in v)})")


path = "{XDG_RUNTIME_DIR}/hypr/{HYPRLAND_INSTANCE_SIGNATURE}/.socket2.sock".format(**os.environ)
mapped, visible, seen = [], [], None
for i in range(a.n):
    s = socket.socket(socket.AF_UNIX)
    s.connect(path)
    before = grab() if a.pixels else None
    t0 = time.monotonic()
    proc = subprocess.Popen(cmd, start_new_session=True, stdin=subprocess.DEVNULL,
                            stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    failed = False
    if not a.no_layer:
        t, ns = wait_event(s, "openlayer", t0 + a.timeout)
        if t:
            mapped.append((t - t0) * 1000)
            seen = ns
        else:
            failed = True
    if a.pixels and not failed:
        while time.monotonic() < t0 + a.timeout:
            if grab() != before:
                visible.append((time.monotonic() - t0) * 1000)
                break
        else:
            failed = True
    if a.close:
        subprocess.run(a.close, shell=True, stdout=subprocess.DEVNULL)
    else:
        try:
            os.killpg(proc.pid, signal.SIGTERM)
        except ProcessLookupError:
            pass
    try:
        proc.wait(3)
    except subprocess.TimeoutExpired:
        os.killpg(proc.pid, signal.SIGKILL)
        proc.wait()
    s.close()
    if failed:
        print(f"run {i + 1}: nothing within {a.timeout} s (exit code {proc.returncode})")
    time.sleep(a.settle)
print(f"namespace {seen}, {len(mapped or visible)} of {a.n} runs")
show("mapped", mapped)
show("visible", visible)
raise SystemExit(0 if mapped or visible else 1)
