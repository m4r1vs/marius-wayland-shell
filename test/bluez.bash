# shellcheck shell=bash disable=SC2034,SC2154
# For the parts of check.sh with a made up BlueZ, test/fixtures/bluez. All of it is on the private bus of the sandbox,
# which is what the first tests are about: nothing here may ever reach the real one. Each part begins with them
id=BB:00:00:00:00
radio() { in_box 'dbus-send --system --print-reply --dest=org.bluez / org.example.Radio.'"$*"' >/dev/null'; sleep 0.3; }
# What BlueZ was asked since the last time
asked_for() { in_box 'cat $XDG_RUNTIME_DIR/bluez.calls 2>/dev/null' | grep -v "Agent\|agent ended" | paste -sd,; }
calls() { asked_for; in_box 'rm -f $XDG_RUNTIME_DIR/bluez.calls'; }
# did NAME CALLS: that is what it was asked, now or soon. A busy machine takes longer
did() { for _ in {1..50}; do [ "$(asked_for)" = "$2" ] && break; sleep 0.08; done; ok "$1" "$(calls)" "$2"; }
blocks() { in_box "echo $* >\$XDG_RUNTIME_DIR/rfkill.state; rm -f \$XDG_RUNTIME_DIR/calls"; }
asked() { in_box 'cat $XDG_RUNTIME_DIR/calls 2>/dev/null | wc -l'; }
owner() { in_box 'dbus-send --system --print-reply --dest=org.freedesktop.DBus / org.freedesktop.DBus.GetConnectionUnixProcessID string:org.bluez 2>/dev/null' | grep -oE 'uint32 [0-9]+' | cut -d' ' -f2; }
# Another BlueZ, with these parameters
bluez() {
  in_box 'p=$(cat /tmp/sbx/bluez.pid 2>/dev/null) && kill $p; "$PY" -I -m dbusmock --template '"$W/test/fixtures/bluez/bluez.py"' -p '"'${1:-{\}}'"' >/dev/null 2>/tmp/sbx/log/bluez.log & echo $! >/tmp/sbx/bluez.pid'
  for _ in {1..60}; do [ -n "$(owner)" ] && [ "$(owner)" = "$(in_box 'cat /tmp/sbx/bluez.pid')" ] && break; sleep 0.05; done; sleep 0.3; calls >/dev/null
}
is() { for _ in {1..60}; do [ "$(state menu)" = "$1" ] && break; sleep 0.05; done; }
open() { shut; is ""; in_box '$1 menu bluetooth'; is bluetooth; sleep 0.5; calls >/dev/null; }
notified() { in_box 'grep -a Notify /tmp/sbx/notes 2>/dev/null; : >/tmp/sbx/notes' | cut -d'"' -f6,8 | tr '"' ' '; }

ok "the system bus of the machine is not there" "$(in_box '[ -e /run/dbus/system_bus_socket ] && echo there; env -u DBUS_SYSTEM_BUS_ADDRESS dbus-send --system --print-reply --dest=org.freedesktop.DBus / org.freedesktop.DBus.ListNames 2>&1 | grep -c "Failed to open connection"')" 1
ok "the shell has the private one" "$(in_box 'for p in /proc/[0-9]*; do case $(readlink $p/exe) in */wayland-shell-daemon) tr "\0" "\n" <$p/environ | grep ^DBUS_SYSTEM_BUS_ADDRESS= ;; esac; done')" DBUS_SYSTEM_BUS_ADDRESS=unix:path=/tmp/sbx/bus
ok "and none of the machine where it is by default" "$(in_box 'for p in /proc/[0-9]*; do case $(readlink $p/exe) in */wayland-shell-daemon) [ -e $p/root/run/dbus/system_bus_socket ] || [ -e $p/root/var/run/dbus/system_bus_socket ] && echo there || echo none ;; esac; done')" none
ok "there is no BlueZ yet" "$(owner)" ""
[ "$bad" = 0 ] || exit 97

in_box '"$PY" -I -m dbusmock --session --template notification_daemon >/tmp/sbx/notes 2>/dev/null &'
# What was typed to find the switch is gone after it was used, so the device can be typed at once
find() { open; key scan; combo enter 1.6; key "$1"; combo enter; calls >/dev/null; }
