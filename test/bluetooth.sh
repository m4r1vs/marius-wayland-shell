#!/usr/bin/env bash
# The part `bluetooth` of check.sh: the menu with a made up BlueZ, test/fixtures/bluez. All of it is on the private bus of
# the sandbox, which is what the first tests are about: nothing here may ever reach the real one
part() {
  local id=BB:00:00:00:00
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
  open() { [ -z "$(state menu)" ] || combo esc; is ""; in_box '$1 menu bluetooth'; is bluetooth; sleep 0.5; calls >/dev/null; }
  notified() { in_box 'grep -a Notify /tmp/sbx/notes 2>/dev/null; : >/tmp/sbx/notes' | cut -d'"' -f6,8 | tr '"' ' '; }

  ok "the system bus of the machine is not there" "$(in_box '[ -e /run/dbus/system_bus_socket ] && echo there; env -u DBUS_SYSTEM_BUS_ADDRESS dbus-send --system --print-reply --dest=org.freedesktop.DBus / org.freedesktop.DBus.ListNames 2>&1 | grep -c "Failed to open connection"')" 1
  ok "the shell has the private one" "$(in_box 'for p in /proc/[0-9]*; do case $(readlink $p/exe) in */wayland-shell-daemon) tr "\0" "\n" <$p/environ | grep ^DBUS_SYSTEM_BUS_ADDRESS= ;; esac; done')" DBUS_SYSTEM_BUS_ADDRESS=unix:path=/tmp/sbx/bus
  ok "and none of the machine where it is by default" "$(in_box 'for p in /proc/[0-9]*; do case $(readlink $p/exe) in */wayland-shell-daemon) [ -e $p/root/run/dbus/system_bus_socket ] || [ -e $p/root/var/run/dbus/system_bus_socket ] && echo there || echo none ;; esac; done')" none
  ok "there is no BlueZ yet" "$(owner)" ""
  [ "$bad" = 0 ] || exit 97

  in_box '"$PY" -I -m dbusmock --session --template notification_daemon >/tmp/sbx/notes 2>/dev/null &'
  open; shot bluetooth-not-running; ok "without BlueZ it is open and says so" "$(state menu)" bluetooth
  bluez; sleep 0.3; shot bluetooth; ok "BlueZ is the made up one" "$(owner)" "$(in_box 'cat /tmp/sbx/bluez.pid')"

  # The page of a device. The first one is Studio Headphones, the second one Gamepad, which is not bonded
  open; combo enter; shot bluetooth-device; combo enter 0.1; combo enter 0.1; shot bluetooth-disconnecting; sleep 1.3; ok "disconnects, and only once" "$(calls)" "Disconnect AA:00:00:00:00:01"; shot bluetooth-disconnected
  combo enter 1.4; did "connects again on the same page" "Connect AA:00:00:00:00:01"
  combo right; combo right; combo enter; did "trusted" "set Trusted off"; combo enter; did "and again" "set Trusted on"
  key -k BackSpace; sleep 0.2; combo enter; combo enter 1.5; did "back selects the device that was open" "Disconnect AA:00:00:00:00:01"

  open; key travel; combo enter; combo enter 1.4; did "finds a device by its name" "Connect AA:00:00:00:00:02"
  open; key kitchen; combo enter; combo enter 1.4; shot bluetooth-failed; did "one that is too far away" "Connect AA:00:00:00:00:03"
  open; key paired; shot bluetooth-none; combo enter; ok "hints are not searched" "$(calls)" ""

  # Forgetting asks first, then the next one is selected
  bluez
  open; key travel; combo enter; combo right; combo enter; shot bluetooth-forget; ok "forgetting asks first" "$(calls)" ""; combo left; combo right; combo enter; ok "and again after moving away" "$(calls)" ""
  combo enter 0.8; did "then it forgets" "RemoveDevice AA:00:00:00:00:02"; shot bluetooth-forgotten
  combo enter; combo right; combo enter; combo enter 0.8; did "the next one is selected" "RemoveDevice AA:00:00:00:00:03"

  # Not bonded: forgotten, found and paired, all from one press
  bluez; open; key gamepad; combo enter; shot bluetooth-unbonded; combo enter 5; did "one that is connected but not bonded is paired" "RemoveDevice AA:00:00:00:00:04,StartDiscovery,StopDiscovery,discovery ended,Pair AA:00:00:00:00:04,set Trusted on,Connect AA:00:00:00:00:04"; shot bluetooth-bonded

  # The switches
  open; key pairable; combo enter 0.6; did "pairable off" "set Pairable off"; combo enter 0.6; did "and on, as it stays selected" "set Pairable on"
  bluez '{"set": 900}'; open; key pairable; combo enter 0.1; combo enter 0.1; shot bluetooth-pairable; sleep 1; did "two quick presses are one" "set Pairable off"; bluez
  open; key discover; combo enter; did "discoverable" "set Discoverable on"
  open; key scan; combo enter 1.5; shot bluetooth-scan; did "scan" "StartDiscovery"
  radio Leave string:$id:07; radio Leave string:$id:05; shot bluetooth-left; combo esc; did "the scan ends with the window" "StopDiscovery,discovery ended"
  bluez '{"scan": 700}'; open; key scan; combo enter 0.1; combo enter 0.1; shot bluetooth-scan-starts; sleep 1.2; shot bluetooth-scan-once; did "two quick presses start one scan" "StartDiscovery"

  # Pairing. The keyboard has nobody to ask, the others need an answer
  # What was typed to find the switch is gone after it was used, so the device can be typed at once
  find() { open; key scan; combo enter 1.6; key "$1"; combo enter; calls >/dev/null; }
  bluez; find phone; combo enter 0.3; shot bluetooth-pairing; sleep 0.8; shot bluetooth-confirm; combo enter 1.2; did "the same code: yes" "Pair $id:01,answer confirm yes,set Trusted on,Connect $id:01"; shot bluetooth-paired
  bluez; find phone; combo enter 1; combo down; combo enter 0.6; did "the same code: no" "Pair $id:01,refused org.bluez.Error.Rejected"; shot bluetooth-refused
  combo enter 1; key -k BackSpace; sleep 0.4; did "going back cancels" "Pair $id:01,refused org.bluez.Error.Canceled"
  bluez; find car; combo right; combo enter 1; shot bluetooth-pin; key 0000; combo enter 1.2; did "a code to type" "Pair $id:03,answer pin 0000,set Trusted on"
  bluez; find car; combo enter 1; key 1111; combo enter 1.2; did "a wrong one" "Pair $id:03,answer pin 1111"; shot bluetooth-wrong
  combo enter 1; shot bluetooth-pin-again; key 0000; combo enter 1.2; did "asked again, nothing of the wrong one is left" "Pair $id:03,answer pin 0000,set Trusted on,Connect $id:03"
  bluez; find hasty; combo right; combo enter 1; key 12; sleep 1.2; shot bluetooth-hasty; combo enter 1; key 0000; combo enter 1.2; did "nor of a half typed one" "Pair $id:08,Pair $id:08,answer pin 0000,set Trusted on"
  bluez; find printer; combo enter 1; key 47a; combo enter; shot bluetooth-letters; did "only digits" "Pair $id:04"; key -k BackSpace -k 1 -k 1; combo enter 2.4; did "a number to type, then it connects" "answer passkey 4711,set Trusted on,Connect BB:00:00:00:00:04"
  bluez; find desk; combo enter 1; shot bluetooth-type; sleep 1.2; shot bluetooth-typing; sleep 3; did "a code for the keyboard" "Pair $id:02,set Trusted on,Connect $id:02"; shot bluetooth-typed
  bluez; find desk; combo enter 1; key -k BackSpace; sleep 0.4; did "which can be cancelled" "Pair $id:02,CancelPairing $id:02"
  bluez; find doorbell; combo enter 3; shot bluetooth-gave-up; did "the device gives up" "Pair $id:07"
  bluez; find frame; combo enter 3; shot bluetooth-no-profile; did "paired and connected, although nothing can use it" "Pair $id:06,set Trusted on,Connect $id:06"
  bluez; find phone; combo right; combo enter 1; combo esc 0.6; did "closing the window cancels a question" "Pair $id:01,refused org.bluez.Error.Canceled,StopDiscovery,discovery ended"; ok "without a notification" "$(notified)" ""

  # Without another agent BlueZ asks ours about everybody. Who was not picked gets a no, and the window does not even show it
  local refused="org.bluez.Error.Rejected" gamepad=AA:00:00:00:00:04
  bluez; open; shot bluetooth-before
  for what in RequestConfirmation RequestAuthorization RequestPinCode AuthorizeService; do radio Ask string:$what string:$gamepad; done; radio Ask string:AuthorizeService string:AA:00:00:00:00:02
  did "devices that nobody has picked are refused" "RequestConfirmation $refused,RequestAuthorization $refused,RequestPinCode $refused,AuthorizeService $refused,AuthorizeService $refused"; shot bluetooth-asked; ok "and nothing is seen of them" "$(same bluetooth-before bluetooth-asked)" 0
  bluez; find phone; combo enter 1; radio Ask string:RequestConfirmation string:$gamepad; combo enter 1.2; did "nor do they take the question of another one" "Pair $id:01,RequestConfirmation $refused,answer confirm yes,set Trusted on,Connect $id:01"
  bluez; open; key scan; combo enter 1; in_box '"$PY" -I '"$W"'/test/lock.py 1.6 & sleep 0.8; $1 get' | jq -r '.states | "\(.locked) \(.menu)"' >"$SHOTS/locked"; ok "it closes when the session is locked" "$(<"$SHOTS/locked")" "true "
  ok "and its agent and scan end behind the lock" "$(in_box 'tail -n 3 $XDG_RUNTIME_DIR/bluez.calls' | LC_ALL=C sort | paste -sd,)" "StopDiscovery,UnregisterAgent,discovery ended"; sleep 1; calls >/dev/null

  # Devices and the adapter come and go
  bluez; open; combo enter; radio Drop string:AA:00:00:00:00:01; shot bluetooth-dropped; radio Join string:AA:00:00:00:00:01; radio Battery string:AA:00:00:00:00:01 int32:12; shot bluetooth-battery
  radio Leave string:AA:00:00:00:00:01; shot bluetooth-gone; ok "a device that goes while its page is open" "$(state menu)" bluetooth
  radio Power boolean:false; shot bluetooth-off; radio Power boolean:true; shot bluetooth-on-again
  radio Plug boolean:false; sleep 0.3; shot bluetooth-no-adapter; radio Plug boolean:true; combo enter; combo enter 1.5; did "the adapter is back, and works" "Disconnect AA:00:00:00:00:01"
  in_box 'kill $(cat /tmp/sbx/bluez.pid); rm /tmp/sbx/bluez.pid'; sleep 0.4; shot bluetooth-died; ok "BlueZ ends, the menu does not" "$(state menu)" bluetooth
  bluez; find phone; combo enter 1; in_box 'kill $(cat /tmp/sbx/bluez.pid); rm /tmp/sbx/bluez.pid'; sleep 0.6; shot bluetooth-died-pairing; ok "also while a device is paired" "$(state menu)" bluetooth

  # A name as long as possible, and a reason that nobody knows: the window is as wide as ever
  wide() { magick "$SHOTS/$1.png" -trim -format %w info:; }
  bluez; open; key kitchen; combo enter; shot bluetooth-short; radio Come string:$id:09; open; key lang; combo enter; combo enter 1.5; shot bluetooth-long; ok "a long name does not widen the window" "$(wide bluetooth-long)" "$(wide bluetooth-short)"
  radio Come string:$id:0A; open; key talk; combo enter; combo enter 1.5; shot bluetooth-reason; ok "nor does a long reason" "$(wide bluetooth-reason)" "$(wide bluetooth-short)"; calls >/dev/null

  # Off, blocked by a program, blocked by a switch
  bluez; open; key power; combo enter 0.1; shot bluetooth-turning-off; sleep 0.6; did "power off" "set Powered off"; combo enter 0.1; shot bluetooth-turning-on; sleep 1; did "turn on" "set Powered on"; ok "without rfkill, as nothing was blocked" "$(asked)" 0; shot bluetooth-turned-on
  combo esc; blocks blocked unblocked; bluez; open; shot bluetooth-soft; combo enter 1.2; ok "blocked by a program: unblocks, once" "$(in_box 'cat $XDG_RUNTIME_DIR/calls')" '["rfkill","unblock","bluetooth"]'; did "and turns on" "set Powered on"
  combo esc; blocks unblocked blocked; bluez; open; shot bluetooth-hard; combo enter 0.5; ok "a hardware switch: nothing is tried" "$(asked)$(calls)" 0
  blocks unblocked unblocked; sleep 2.6; shot bluetooth-switched; combo enter 1; did "until it is moved" "set Powered on"
  combo esc; blocks blocked unblocked; bluez '{"hides": true}'; open; shot bluetooth-hidden; combo enter 1.6; ok "blocked, and the adapter is not even there" "$(asked) $(calls)" "1 set Powered on"
  combo esc; blocks unblocked unblocked; bluez '{"adapter": false}'; open; shot bluetooth-without; ok "no adapter" "$(state menu)" bluetooth

  # What goes on without the window
  bluez; open; key kitchen; combo enter; combo enter 0.1; combo esc 1.4; ok "a failure after the window is gone" "$(notified)" "Bluetooth Could not connect to Kitchen Speaker: it is turned off or too far away"
  open; key travel; combo enter; combo enter 0.1; combo esc 1.4; did "connecting goes on" "Connect AA:00:00:00:00:02"; ok "and says nothing if it worked" "$(notified)" ""
  in_box 'for i in {1..12}; do $1 menu bluetooth; sleep 0.0$i; done'; [ -z "$(state menu)" ] || combo esc; sleep 0.5; ok "opened again and again, no agent is left" "$(in_box 'grep -c "RegisterAgent K" $XDG_RUNTIME_DIR/bluez.calls')" "$(in_box 'grep -c "UnregisterAgent\|agent ended" $XDG_RUNTIME_DIR/bluez.calls')"
}
