#!/usr/bin/env bash
# The part `bluetooth` of check.sh: devices and switches. The others are bluetooth-pair, -codes and -off
part() {
  # shellcheck disable=SC1091
  source "$W/test/bluez.bash"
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
  bluez '{"around": true, "battery": {"AA:00:00:00:00:02": 15}}'; open; shot bluetooth-low-battery; key scan; combo enter 4; shot bluetooth-nearby; combo esc
}
