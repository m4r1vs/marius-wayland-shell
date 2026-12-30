# The power menu, for check.sh. Nothing here can turn off anything:
# - Every command is test/fake-bin/record, which writes down its arguments. `settings` always writes all of them and
#   stops everything if one is another program.
# - The sandbox has no system bus, no systemd and no logind, and its systemctl, loginctl and hyprlock are stubs. That is
#   only the second net: at the end no stub may have been called at all.
part() {
  local calls=/tmp/sbx/calls stubs=$W/sandbox/run/$box/rt/log/stubs.log
  ok "power: the sandbox has no system bus and no systemd" "$(in_box 'for f in /run/dbus/system_bus_socket /run/systemd/private /run/systemd/notify /run/user; do [ ! -e "$f" ] || echo "$f"; done; echo "$DBUS_SYSTEM_BUS_ADDRESS"')" unix:path=/tmp/sbx/bus
  [ "$bad" = 0 ] || return
  # All commands as fakes, and what is given on top of them: settings [JQ]
  settings() {
    jq -n --arg fake "$FAKE/record" '{power: ([("lock", "suspend", "hibernate", "shutdown", "reboot", "firmware") | {key: ., value: [$fake, .]}] | from_entries)} | '"${1:-.}" >"$CONF/settings.json"
    jq -e --arg fake "$FAKE/record" '.power | [.lock, .suspend, .hibernate, .shutdown, .reboot, .firmware, (.wrap // empty), (.entries // [] | .[].run)]
      | length >= 6 and all(.[]; .[0] == $fake or (.[0] == "env" and (.[1] | startswith("FAIL=")) and .[2] == $fake))' "$CONF/settings.json" >/dev/null || { echo "FAIL  power: a command is not a fake"; exit 1; }
  }
  opens() { shut; in_box "rm -f $calls"; in_box '$1 menu power'; sleep "${1:-0.7}"; }
  # What ran, without the names of the fakes
  ran() { in_box "cat $calls 2>/dev/null" | jq -r --arg fake "$FAKE/record" '.[1:] | map(if . == $fake then "fake" else . end) | join(" ")' | paste -sd,; }
  logind() {
    [ -z "${mock:-}" ] || "$S" kill "$box" "$mock"; mock=
    [ -z "${1:-}" ] || { mock=$("$S" spawn "$box" -e DBUS_SYSTEM_BUS_ADDRESS=unix:path=/tmp/sbx/bus -- "$PY" -m dbusmock --system -t "$W/test/fixtures/power/logind.py" -p "$1" 2>/dev/null); sleep 0.8; }
  }
  # Keys in the first moment, one process for all of them: soon SECONDS KEY…
  soon() { shut; in_box 'rm -f '"$calls"'; "$1" menu power; sleep '"$1"'; for k in '"${*:2}"'; do "$PY" -I '"$W"'/sandbox/inputd.py combo $k; done'; sleep 0.6; }
  local entries='.power.wrap = [$fake, "wrap"] | .power.entries = [
    {id: "windows", title: "Windows", icon: "windows", keywords: "reboot into Windows", confirm: "Reboot into Windows?", wrap: true, run: [$fake, "other", "one argument"]},
    {id: "exit", title: "Restart hyprland", icon: "hyprland", confirm: "Restart hyprland?", run: [$fake, "exit"]}]'

  settings
  opens; shot power; combo enter; shot power-asks; ok "power: Enter on Shut down only asks" "$(ran)$(state menu)" power
  combo enter; ok "power: the first answer runs it, once" "$(ran)" shutdown; ok "power: and the window is closed" "$(state menu)" ""
  opens; combo enter; combo right; shot power-asks-no; combo enter; ok "power: the other answer runs nothing" "$(ran)$(state menu)" ""
  opens; shot power-first; combo right; combo enter; combo esc; shot power-back; ok "power: Esc goes back to the tiles" "$(ran)$(state menu)" power; combo left 0.6; shot power-back; ok "power: which are the same" "$(same power-first power-back)" 0; combo right; combo enter; combo enter; ok "power: and can be chosen again" "$(ran)" reboot
  opens; combo enter; key no; combo enter; ok "power: an answer by its name" "$(ran)$(state menu)" ""; opens; combo enter; key -k BackSpace; ok "power: Backspace goes back as well" "$(ran)$(state menu)" power; combo enter; combo enter; ok "power: (to the tiles)" "$(ran)" shutdown
  opens; "$S" combo "$box" enter 1500 >/dev/null; sleep 0.3; ok "power: Enter that is held only asks" "$(ran)$(state menu)" power; combo enter; ok "power: and has to be pressed again" "$(ran)" shutdown
  opens; combo enter; combo esc; combo esc; ok "power: Esc runs nothing" "$(ran)$(state menu)" ""
  opens; combo right; combo enter; combo enter; ok "power: Reboot" "$(ran)" reboot
  opens; combo right; combo right; shot power-moved; combo enter; ok "power: Suspend runs at once" "$(ran)" suspend
  opens; combo down; combo enter; ok "power: Hibernate runs at once" "$(ran)" hibernate
  opens; combo alt+j; combo alt+l; combo enter; ok "power: Lock screen, with the keys of vi" "$(ran)" lock
  opens; combo ctrl+e; combo enter; combo enter; ok "power: ctrl+e goes to the end, as all is visible" "$(ran)" firmware
  opens; combo ctrl+e; combo ctrl+y; combo enter; combo enter; ok "power: and ctrl+y to the start" "$(ran)" shutdown
  opens; key bios; shot power-typed; combo enter; ok "power: Reboot to BIOS asks" "$(ran)" ""; combo enter; ok "power: by its name" "$(ran)" firmware
  opens; key qqq; sleep 1; shot power-none; combo enter; ok "power: other text does nothing" "$(ran)$(state menu)" power
  opens; "$S" ptr "$box" move 950 400 >/dev/null; "$S" ptr "$box" move 960 402 >/dev/null; "$S" ptr "$box" click >/dev/null; sleep 0.3; ok "power: a click on Reboot asks as well" "$(ran)" ""; "$S" ptr "$box" click >/dev/null; sleep 0.3; ok "power: a second one in the same place is no answer" "$(ran)$(state menu)" power; "$S" ptr "$box" move 800 416 >/dev/null; "$S" ptr "$box" click >/dev/null; sleep 0.4; ok "power: one on the answer runs it" "$(ran)" reboot; "$S" ptr "$box" move 5 5 >/dev/null

  settings "$entries"
  opens; shot power-entries; key windows; combo enter; shot power-entry-asks; ok "power: an entry asks its own question" "$(ran)" ""; combo enter; ok "power: an entry with wrap" "$(ran)" "wrap fake other one argument"
  opens; key "reboot into"; combo enter; combo enter; ok "power: an entry by its keywords" "$(ran)" "wrap fake other one argument"
  opens; key hypr; combo enter; combo enter; ok "power: an entry without wrap" "$(ran)" exit
  opens; combo enter; combo enter; ok "power: Shut down is wrapped" "$(ran)" "wrap fake shutdown"
  opens; key bios; combo enter; combo enter; ok "power: Reboot to BIOS is wrapped" "$(ran)" "wrap fake firmware"
  opens; key lock; combo enter; ok "power: Lock screen is not" "$(ran)" lock

  # What logind says decides about two of them
  settings
  logind '{"CanHibernate": "na", "CanRebootToFirmwareSetup": "no"}'
  opens; shot power-less; key hib; combo enter; ok "power: no Hibernate if the machine cannot" "$(ran)" ""; opens; key bios; combo enter; combo enter; ok "power: and no BIOS" "$(ran)" ""
  settings "$entries"; opens; shot power-less-entries
  settings; logind '{"CanHibernate": "challenge", "CanRebootToFirmwareSetup": "yes"}'
  opens; key hib; combo enter; ok "power: Hibernate if it can" "$(ran)" hibernate; opens; key bios; combo enter; combo enter; ok "power: BIOS as well" "$(ran)" firmware
  logind '{"none": 0}'
  opens 0.15; shot power-early; sleep 0.4; shot power-late; key hib; combo enter; ok "power: both if logind does not answer" "$(ran)" hibernate
  # A question that is asked in the first moment stays
  soon 0.05 enter; ok "power: Enter works before logind has answered" "$(ran)" ""; combo enter; ok "power: and its question stays" "$(ran)" shutdown
  settings "$entries"; soon 0.05 enter; combo enter; ok "power: also with more tiles" "$(ran)" "wrap fake shutdown"
  # Every key reaches the tile that it always reaches
  settings; soon 0 down enter; ok "power: Enter does nothing on a tile without an answer yet" "$(ran)$(state menu)" power
  soon 0.05 down; combo enter; ok "power: Hibernate has its place before the answer" "$(ran)" hibernate
  soon 0.05 right right right right; combo enter; ok "power: and Lock screen too" "$(ran)" lock
  logind '{"CanHibernate": "yes", "CanRebootToFirmwareSetup": "no", "seconds": 0.1}'
  soon 0.02 down; combo enter; ok "power: the same with a slow answer" "$(ran)" hibernate
  soon 0.02 right right right right; shot power-cannot; combo enter; ok "power: and next to it" "$(ran)" lock
  opens; key bios; combo enter; combo enter; ok "power: what the machine cannot do stays off" "$(ran)" ""
  logind

  # What goes wrong when the window is gone
  local bell; bell=$("$S" spawn "$box" -- "$PY" -m dbusmock --session -t notification_daemon -l /tmp/sbx/notes 2>/dev/null); sleep 0.8
  notes() { sleep 0.4; in_box 'grep -o " Notify .*" /tmp/sbx/notes 2>/dev/null; rm -f /tmp/sbx/note-seen' | cut -c1-200; }
  settings '.power.suspend = ["env", "FAIL=Access denied", $fake, "suspend"]'
  opens; key susp; combo enter; ok "power: a failure is told, with what the program said" "$(notes | grep -c 'dialog-error" "Could not suspend" "Access denied"')" 1; ok "power: (it ran once)" "$(ran)" suspend
  settings '.power.entries = [{id: "shutdown", title: "Ausschalten", run: [$fake, "own"]}]'
  opens; combo enter; shot power-replaced; ok "power: another entry for Shut down asks as well" "$(ran)" ""; combo enter; ok "power: and is what runs" "$(ran)" own
  settings "$entries"' | .power.wrap = ["env", "FAIL=No way", $fake, "wrap"]'
  opens; key windows; combo enter; combo enter; ok "power: in the words of its question" "$(notes | grep -c '"Could not reboot into Windows" "No way"')" 1
  settings; opens; combo enter; combo enter; ok "power: nothing is told if all is well" "$(notes | wc -l)" 2
  "$S" kill "$box" "$bell"

  settings '.power.extra = 1'; jq '.power.lock = "lock"' "$CONF/settings.json" >"$CONF/new"; mv "$CONF/new" "$CONF/settings.json"
  opens; shot power-wrong; combo enter; combo enter; ok "power: with wrong settings there is nothing to choose" "$(ran)$(state menu)" power; combo esc
  # The first line shows that a call would be there
  in_box 'dbus-update-activation-environment this-is-seen'; ok "power: the stubs of systemctl, loginctl and hyprlock were never needed" "$(cat "$stubs")" "dbus-update-activation-environment this-is-seen"
}
