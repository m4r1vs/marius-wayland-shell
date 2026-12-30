#!/usr/bin/env bash
# The part `bluetooth-codes` of check.sh: more kinds of codes, and who may ask for one
part() {
  # shellcheck disable=SC1091
  source "$W/test/bluez.bash"
  bluez

  bluez; find printer; combo enter 1; key 47a; combo enter; shot bluetooth-letters; did "only digits" "Pair $id:04"; key -k BackSpace -k 1 -k 1; combo enter 2.4; did "a number to type, then it connects" "answer passkey 4711,set Trusted on,Connect BB:00:00:00:00:04"
  bluez; find desk; combo enter 1; shot bluetooth-type; sleep 1.2; shot bluetooth-typing; sleep 3; did "a code for the keyboard" "Pair $id:02,set Trusted on,Connect $id:02"; shot bluetooth-typed
  bluez; find desk; combo enter 1; key -k BackSpace; sleep 0.4; did "which can be cancelled" "Pair $id:02,CancelPairing $id:02"
  bluez; find doorbell; combo enter 3; shot bluetooth-gave-up; did "the device gives up" "Pair $id:07"
  bluez; find frame; combo enter 3; shot bluetooth-no-profile; did "paired and connected, although nothing can use it" "Pair $id:06,set Trusted on,Connect $id:06"
  bluez; find phone; combo right; combo enter 1; shut; did "closing the window cancels a question" "Pair $id:01,refused org.bluez.Error.Canceled,StopDiscovery,discovery ended"; ok "without a notification" "$(notified)" ""

  # Without another agent BlueZ asks ours about everybody. Who was not picked gets a no, and the window does not even show it
  local refused="org.bluez.Error.Rejected" gamepad=AA:00:00:00:00:04
  bluez; open; shot bluetooth-before
  for what in RequestConfirmation RequestAuthorization RequestPinCode AuthorizeService; do radio Ask string:$what string:$gamepad; done; radio Ask string:AuthorizeService string:AA:00:00:00:00:02
  did "devices that nobody has picked are refused" "RequestConfirmation $refused,RequestAuthorization $refused,RequestPinCode $refused,AuthorizeService $refused,AuthorizeService $refused"; shot bluetooth-asked; ok "and nothing is seen of them" "$(same bluetooth-before bluetooth-asked)" 0
  bluez; find phone; combo enter 1; radio Ask string:RequestConfirmation string:$gamepad; combo enter 1.2; did "nor do they take the question of another one" "Pair $id:01,RequestConfirmation $refused,answer confirm yes,set Trusted on,Connect $id:01"
  bluez; open; key scan; combo enter 1; in_box '"$PY" -I '"$W"'/test/lock.py 1.6 & sleep 0.8; $1 get' | jq -r '.states | "\(.locked) \(.menu)"' >"$SHOTS/locked"; ok "it closes when the session is locked" "$(<"$SHOTS/locked")" "true "
  ok "and its agent and scan end behind the lock" "$(in_box 'tail -n 3 $XDG_RUNTIME_DIR/bluez.calls' | LC_ALL=C sort | paste -sd,)" "StopDiscovery,UnregisterAgent,discovery ended"; sleep 1; calls >/dev/null
}
