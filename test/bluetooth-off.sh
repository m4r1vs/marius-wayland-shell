#!/usr/bin/env bash
# The part `bluetooth-off` of check.sh: what is gone, off or blocked, also the window
part() {
  # shellcheck disable=SC1091
  source "$W/test/bluez.bash"
  bluez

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
  bluez; open; key kitchen; combo enter; combo enter 0.1; combo esc 0.1; combo esc 1.4; ok "a failure after the window is gone" "$(notified)" "Bluetooth Could not connect to Kitchen Speaker: it is turned off or too far away"
  open; key travel; combo enter; combo enter 0.1; combo esc 0.1; combo esc 1.4; did "connecting goes on" "Connect AA:00:00:00:00:02"; ok "and says nothing if it worked" "$(notified)" ""
  in_box 'for i in {1..12}; do $1 menu bluetooth; sleep 0.0$i; done'; shut; sleep 0.5; ok "opened again and again, no agent is left" "$(in_box 'grep -c "RegisterAgent K" $XDG_RUNTIME_DIR/bluez.calls')" "$(in_box 'grep -c "UnregisterAgent\|agent ended" $XDG_RUNTIME_DIR/bluez.calls')"
}
