#!/usr/bin/env bash
# The part `wifi` of check.sh: the menu with a made up NetworkManager, test/fixtures/nm. All of it is on the private bus of
# the sandbox, which is what the first tests are about: nothing here may ever reach the real one
part() {
  # What is typed as a password, and must only be found where the made up NetworkManager writes down what it got
  local good="correct horse battery" bad_one="wrong horse battery" rt=/tmp/sbx
  radio() { in_box 'dbus-send --system --print-reply --dest=org.freedesktop.NetworkManager /org/freedesktop org.example.Radio.'"$*"' >/dev/null'; sleep 0.3; }
  # What NetworkManager was asked since the last time
  calls() { in_box 'cat $XDG_RUNTIME_DIR/nm.calls 2>/dev/null; rm -f $XDG_RUNTIME_DIR/nm.calls' | grep -v RequestScan | paste -sd,; }
  owner() { in_box 'dbus-send --system --print-reply --dest=org.freedesktop.DBus / org.freedesktop.DBus.GetConnectionUnixProcessID string:org.freedesktop.NetworkManager 2>/dev/null' | grep -oE 'uint32 [0-9]+' | cut -d' ' -f2; }
  # Another NetworkManager, with these parameters
  nm() {
    in_box 'p=$(cat /tmp/sbx/nm.pid 2>/dev/null) && kill $p; rm -f /tmp/sbx/nm.settings; "$PY" -I -m dbusmock --template '"$W/test/fixtures/nm/nm.py"' -p '"'${1:-{\}}'"' >/dev/null 2>/tmp/sbx/log/nm.log & echo $! >/tmp/sbx/nm.pid'
    for _ in {1..60}; do [ -n "$(owner)" ] && [ "$(owner)" = "$(in_box 'cat /tmp/sbx/nm.pid')" ] && break; sleep 0.05; done; sleep 0.3; calls >/dev/null
  }
  open() { [ -z "$(state menu)" ] || combo esc; in_box '$1 menu wifi'; sleep 0.6; calls >/dev/null; }
  # Finds a network, and picks it
  join() { key "$1"; combo enter "${2:-0.3}"; }
  notified() { in_box 'grep -a Notify /tmp/sbx/notes 2>/dev/null; : >/tmp/sbx/notes' | cut -d'"' -f6,8 | tr '"' ' '; }
  settings() { in_box 'cat $XDG_RUNTIME_DIR/nm.settings 2>/dev/null; rm -f $XDG_RUNTIME_DIR/nm.settings'; }

  ok "the system bus of the machine is not there" "$(in_box '[ -e /run/dbus/system_bus_socket ] && echo there; env -u DBUS_SYSTEM_BUS_ADDRESS dbus-send --system --print-reply --dest=org.freedesktop.DBus / org.freedesktop.DBus.ListNames 2>&1 | grep -c "Failed to open connection"')" 1
  ok "the shell has the private one" "$(in_box 'for p in /proc/[0-9]*; do case $(readlink $p/exe) in */wayland-shell-daemon) tr "\0" "\n" <$p/environ | grep ^DBUS_SYSTEM_BUS_ADDRESS= ;; esac; done')" DBUS_SYSTEM_BUS_ADDRESS=unix:path=/tmp/sbx/bus
  ok "there is no NetworkManager yet" "$(owner)" ""
  [ "$bad" = 0 ] || exit 97

  in_box '"$PY" -I -m dbusmock --session --template notification_daemon >/tmp/sbx/notes 2>/dev/null &'
  open; shot wifi-not-running; ok "without NetworkManager it is open and says so" "$(state menu)" wifi
  nm; ok "NetworkManager is the made up one" "$(owner)" "$(in_box 'cat /tmp/sbx/nm.pid')"
  open; shot wifi; sleep 1.2; shot wifi-scanned
  combo enter; shot wifi-already; ok "the one that is connected" "$(calls)" ""

  # Open and saved ones
  open; join guest; shot wifi-connecting; sleep 1.5; shot wifi-connected; ok "an open one needs nothing" "$(calls)" "AddAndActivateConnection Guest"
  ok "and gets no security" "$(settings)" '{"new": {"802-11-wireless": {"ssid": "Guest"}}}'
  open; join studio 1.5; ok "a saved one" "$(calls)" "ActivateConnection Studio"; ok "with nothing new" "$(settings)" ""
  open; join address 1.6; shot wifi-no-address; ok "no address: it is not kept" "$(calls)" "AddAndActivateConnection No Address,Delete No Address"
  open; join campus; shot wifi-campus; ok "one with a user name is not tried" "$(calls)" ""
  settings >/dev/null; open; join two 1.6; ok "a name with two lines, and encryption without a password" "$(calls)" "AddAndActivateConnection Two Lines"; ok "has its real name" "$(settings)" '{"new": {"802-11-wireless": {"ssid": "Two\nLines"}, "802-11-wireless-security": {"key-mgmt": "owe"}}}'

  # With a password
  nm; open; join nord; shot wifi-password; key short; combo enter; shot wifi-too-short; ok "a password that cannot be right" "$(calls)" ""
  key "$bad_one"; shot wifi-typed; combo enter 0.3; shot wifi-tries; sleep 1.4; shot wifi-wrong; ok "a wrong one: not kept" "$(calls)" "AddAndActivateConnection Café Nord,Delete Café Nord"
  key "$good"; combo enter 1.8; shot wifi-right; ok "the right one, without going back" "$(calls)" "AddAndActivateConnection Café Nord"
  ok "arrives with what it needs" "$(settings | tail -1)" '{"new": {"802-11-wireless": {"ssid": "Café Nord"}, "802-11-wireless-security": {"'"key-mgmt"'": "wpa-psk", "psk": "'"$good"'", "psk-flags": 0}}}'
  open; join future; key "$good"; combo enter 1.8; ok "WPA3" "$(settings | grep -o '"key-mgmt": "[a-z-]*"')" '"key-mgmt": "sae"'; calls >/dev/null
  open; join bridge; key abcde; combo enter 1.8; ok "WEP" "$(settings | grep -o '"wep-key[^,}]*' | LC_ALL=C sort | paste -sd,)" '"wep-key-flags": 0,"wep-key-type": 1,"wep-key0": "abcde"'; calls >/dev/null
  open; join away; key "$good"; combo enter 1.8; shot wifi-away; ok "not in range" "$(calls)" "AddAndActivateConnection Far Away,Delete Far Away"
  open; join nord 1.5; calls >/dev/null; settings >/dev/null
  open; join late; combo enter 0.3; ok "an empty password goes back" "$(calls)" ""; combo esc
  open; join attic 1.5; shot wifi-attic; ok "a saved one with an old password asks for the new one" "$(calls)" "ActivateConnection Home 1"
  key "$good"; combo enter 1.8; ok "which is stored" "$(calls)" "Update Home 1,ActivateConnection Home 1"; ok "in the same connection" "$(settings | grep '"update".*"id": "Home 1"' | grep -o '"psk": "[^"]*"')" '"psk": "'"$good"'"'
  ok "the password is nowhere else" "$(in_box 'grep -rlaE "horse|abcde" /tmp/sbx --exclude=nm.settings 2>/dev/null; for p in /proc/[0-9]*; do tr "\0" " " <$p/cmdline; done | grep -v "grep -rlaE" | grep -c "wrong horse"')" 0
  ok "and not in the log of the test" "$(grep -rlaE "$bad_one|$good" "$W/sandbox/run/$box/rt/log" 2>/dev/null)" ""

  # Disconnect and forget
  nm; open; combo alt+d 0.8; shot wifi-disconnected; ok "Alt+D disconnects" "$(calls)" "Disconnect"
  open; combo alt+f; shot wifi-forget; ok "Alt+F asks first" "$(calls)" ""; combo alt+f 0.8; ok "then it forgets" "$(calls)" "Delete Studio"
  key studio; combo enter; shot wifi-forgotten; ok "and needs a password" "$(calls)" ""

  # Networks come and go
  nm; open; sleep 1; key -k Down -k Down -k Down; radio Leave string:Studio; shot wifi-left; radio Come string:Harbour int32:95; radio Strength string:Guest int32:9; shot wifi-came; combo enter; shot wifi-kept; ok "the selection stays with its network" "$(calls)" "AddAndActivateConnection Guest"
  radio Join string:Attic; shot wifi-others; sleep 1.5
  radio Power boolean:false; shot wifi-off; ok "somebody turns it off" "$(state menu)" wifi; radio Power boolean:true; sleep 1.5; shot wifi-back
  radio Plug boolean:false; shot wifi-unplugged; radio Plug boolean:true; sleep 0.3; radio Hardware boolean:false; shot wifi-blocked; radio Hardware boolean:true; sleep 1.5; shot wifi-unblocked
  in_box 'kill $(cat /tmp/sbx/nm.pid); rm /tmp/sbx/nm.pid'; sleep 0.4; shot wifi-died; ok "NetworkManager ends, the menu does not" "$(state menu)" wifi

  # The radio
  nm; open; key disable; combo enter 0.8; ok "turns it off" "$(calls)" "set WirelessEnabled off"; ok "and closes" "$(state menu)" ""
  open; shot wifi-is-off; combo enter 0.3; shot wifi-turning-on; sleep 2.2; shot wifi-is-on; ok "turns it on" "$(calls)" "set WirelessEnabled on"
  combo enter 1; shot wifi-first; ok "the first network is selected then, not the row that turns it off" "$(calls)" "ActivateConnection Studio"
  combo esc; nm '{"hardware": false}'; open; shot wifi-hard; ok "a switch blocks it" "$(state menu)" wifi
  combo esc; nm '{"wifi": false}'; open; shot wifi-none; ok "no adapter" "$(state menu)" wifi
  combo esc; nm '{"empty": true}'; open; sleep 1.2; shot wifi-empty; combo esc; nm '{"managed": false}'; open; shot wifi-unmanaged; combo enter 0.6; ok "no networks: there is still the last row" "$(calls)" "set WirelessEnabled off"

  # What goes on without the window
  nm; notified >/dev/null; open; join guest 0.1; combo esc 1.8; ok "connected after the window is gone" "$(notified)" "Wi-Fi Connected to Guest"
  open; join nord; key "$bad_one"; combo enter 0.1; combo esc 1.8; ok "failed after the window is gone" "$(notified)" "Wi-Fi Failed to connect to Café Nord: Wrong password"; ok "and not kept" "$(calls)" "AddAndActivateConnection Café Nord,Delete Café Nord"
  ok "no password in a notification or the log" "$(in_box 'grep -rlaE "horse" '$rt' --exclude=nm.settings')" ""
}
