#!/usr/bin/env bash
# The part `bluetooth-pair` of check.sh: codes, and who may ask for one
part() {
  # shellcheck disable=SC1091
  source "$W/test/bluez.bash"
  bluez

  # Pairing. The keyboard has nobody to ask, the others need an answer
  bluez; find phone; combo enter 0.3; shot bluetooth-pairing; sleep 0.8; shot bluetooth-confirm; combo enter 1.2; did "the same code: yes" "Pair $id:01,answer confirm yes,set Trusted on,Connect $id:01"; shot bluetooth-paired
  bluez; find phone; combo enter 1; combo down; combo enter 0.6; did "the same code: no" "Pair $id:01,refused org.bluez.Error.Rejected"; shot bluetooth-refused
  combo enter 1; key -k BackSpace; sleep 0.4; did "going back cancels" "Pair $id:01,refused org.bluez.Error.Canceled"
  bluez; find car; combo right; combo enter 1; shot bluetooth-pin; key 0000; combo enter 1.2; did "a code to type" "Pair $id:03,answer pin 0000,set Trusted on"
  bluez; find car; combo enter 1; key 1111; combo enter 1.2; did "a wrong one" "Pair $id:03,answer pin 1111"; shot bluetooth-wrong
  combo enter 1; shot bluetooth-pin-again; key 0000; combo enter 1.2; did "asked again, nothing of the wrong one is left" "Pair $id:03,answer pin 0000,set Trusted on,Connect $id:03"
  bluez; find hasty; combo right; combo enter 1; key 12; sleep 1.2; shot bluetooth-hasty; combo enter 1; key 0000; combo enter 1.2; did "nor of a half typed one" "Pair $id:08,Pair $id:08,answer pin 0000,set Trusted on"
}
