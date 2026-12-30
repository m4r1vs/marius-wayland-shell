#!/usr/bin/env bash
# The part `wifi` of check.sh: the menu with a made up NetworkManager, test/fixtures/nm. All of it is on the private bus of
# the sandbox, which is what the first tests are about: nothing here may ever reach the real one
part() {
  # What is typed as a password, and must only be found where the made up NetworkManager writes down what it got
  local good="correct horse battery" bad_one="wrong horse battery"
  radio() { in_box 'dbus-send --system --print-reply --dest=org.freedesktop.NetworkManager /org/freedesktop org.example.Radio.'"$*"' >/dev/null'; sleep 0.3; }
  # What NetworkManager was asked since the last time
  asked_for() { in_box 'cat $XDG_RUNTIME_DIR/nm.calls 2>/dev/null' | grep -v RequestScan | paste -sd,; }
  calls() { asked_for; in_box 'rm -f $XDG_RUNTIME_DIR/nm.calls'; }
  # did NAME CALLS: that is what it was asked, now or soon. A busy machine takes longer
  did() { for _ in {1..50}; do [ "$(asked_for)" = "$2" ] && break; sleep 0.08; done; ok "$1" "$(calls)" "$2"; }
  owner() { in_box 'dbus-send --system --print-reply --dest=org.freedesktop.DBus / org.freedesktop.DBus.GetConnectionUnixProcessID string:org.freedesktop.NetworkManager 2>/dev/null' | grep -oE 'uint32 [0-9]+' | cut -d' ' -f2; }
  # Another NetworkManager, with these parameters
  nm() {
    in_box 'p=$(cat /tmp/sbx/nm.pid 2>/dev/null) && kill $p; rm -f /tmp/sbx/nm.settings; "$PY" -I -m dbusmock --template '"$W/test/fixtures/nm/nm.py"' -p '"'${1:-{\}}'"' >/dev/null 2>/tmp/sbx/log/nm.log & echo $! >/tmp/sbx/nm.pid'
    for _ in {1..60}; do [ -n "$(owner)" ] && [ "$(owner)" = "$(in_box 'cat /tmp/sbx/nm.pid')" ] && break; sleep 0.05; done; sleep 0.3; calls >/dev/null
  }
  is() { for _ in {1..60}; do [ "$(state menu)" = "$1" ] && break; sleep 0.05; done; }
  open() { shut; is ""; in_box '$1 menu wifi'; is wifi; sleep 0.5; calls >/dev/null; }
  # Finds a network, and picks it
  join() { key "$1"; combo enter "${2:-0.3}"; }
  notified() { in_box 'grep -a Notify /tmp/sbx/notes 2>/dev/null; : >/tmp/sbx/notes' | cut -d'"' -f6,8 | tr '"' ' '; }
  settings() { in_box 'cat $XDG_RUNTIME_DIR/nm.settings 2>/dev/null; rm -f $XDG_RUNTIME_DIR/nm.settings'; }

  # All that is below the directory of the sandbox: logs, state, configuration, what programs were called with. The
  # notifications are also there, in rt/notes
  leaks() { ok "the password is in no file but the settings" "$(grep -rlaE "$bad_one|$good" "$W/sandbox/run/$box" --exclude=nm.settings 2>/dev/null)" ""; }

  ok "the system bus of the machine is not there" "$(in_box '[ -e /run/dbus/system_bus_socket ] && echo there; env -u DBUS_SYSTEM_BUS_ADDRESS dbus-send --system --print-reply --dest=org.freedesktop.DBus / org.freedesktop.DBus.ListNames 2>&1 | grep -c "Failed to open connection"')" 1
  ok "the shell has the private one" "$(in_box 'for p in /proc/[0-9]*; do case $(readlink $p/exe) in */wayland-shell-daemon) tr "\0" "\n" <$p/environ | grep ^DBUS_SYSTEM_BUS_ADDRESS= ;; esac; done')" DBUS_SYSTEM_BUS_ADDRESS=unix:path=/tmp/sbx/bus
  ok "and none of the machine where it is by default" "$(in_box 'for p in /proc/[0-9]*; do case $(readlink $p/exe) in */wayland-shell-daemon) [ -e $p/root/run/dbus/system_bus_socket ] || [ -e $p/root/var/run/dbus/system_bus_socket ] && echo there || echo none ;; esac; done')" none
  ok "there is no NetworkManager yet" "$(owner)" ""
  [ "$bad" = 0 ] || exit 97

  in_box '"$PY" -I -m dbusmock --session --template notification_daemon >/tmp/sbx/notes 2>/dev/null &'
  open; shot wifi-not-running; ok "without NetworkManager it is open and says so" "$(state menu)" wifi
  nm; ok "NetworkManager is the made up one" "$(owner)" "$(in_box 'cat /tmp/sbx/nm.pid')"
  open; shot wifi; sleep 1.2; shot wifi-scanned
  combo enter; shot wifi-already; ok "the one that is connected" "$(calls)" ""

  # Open and saved ones
  open; join guest; shot wifi-connecting; sleep 1.5; shot wifi-connected; did "an open one needs nothing" "AddAndActivateConnection Guest"
  ok "and gets no security" "$(settings)" '{"new": {"802-11-wireless": {"ssid": "Guest"}}}'
  open; join studio 1.5; did "a saved one" "ActivateConnection Studio"; ok "with nothing new" "$(settings)" ""
  open; join address 1.6; shot wifi-no-address; did "no address: it is not kept" "AddAndActivateConnection No Address,Delete No Address"
  open; join campus; shot wifi-campus; ok "one with a user name is not tried" "$(calls)" ""
  settings >/dev/null; open; join two 1.6; did "a name with two lines, and encryption without a password" "AddAndActivateConnection Two Lines"; ok "has its real name" "$(settings)" '{"new": {"802-11-wireless": {"ssid": "Two\nLines"}, "802-11-wireless-security": {"key-mgmt": "owe"}}}'

  # With a password
  nm; open; join nord; shot wifi-password; key short; combo enter; shot wifi-too-short; ok "a password that cannot be right" "$(calls)" ""
  key "$bad_one"; shot wifi-typed; combo enter 0.3; shot wifi-tries; sleep 1.4; shot wifi-wrong; did "a wrong one: not kept" "AddAndActivateConnection Café Nord,Delete Café Nord"
  key "$good"; combo enter 1.8; shot wifi-right; did "the right one, without going back" "AddAndActivateConnection Café Nord"
  ok "arrives with what it needs" "$(settings | tail -1)" '{"new": {"802-11-wireless": {"ssid": "Café Nord"}, "802-11-wireless-security": {"'"key-mgmt"'": "wpa-psk", "psk": "'"$good"'", "psk-flags": 0}}}'
  open; join future; key "$good"; combo enter 1.8; ok "WPA3" "$(settings | grep -o '"key-mgmt": "[a-z-]*"')" '"key-mgmt": "sae"'; calls >/dev/null
  open; join bridge; key abcde; combo enter 1.8; ok "WEP" "$(settings | grep -o '"wep-key[^,}]*' | LC_ALL=C sort | paste -sd,)" '"wep-key-flags": 0,"wep-key-type": 1,"wep-key0": "abcde"'; calls >/dev/null
  open; join away; key "$good"; combo enter 1.8; shot wifi-away; did "not in range" "AddAndActivateConnection Far Away,Delete Far Away"
  open; join nord 1.5; calls >/dev/null; settings >/dev/null
  open; join late; combo enter 0.3; ok "an empty password goes back" "$(calls)" ""; combo esc
  # Half of a password is not kept for the page of another network
  nm; open; join nord; key half; radio Power boolean:false; radio Power boolean:true; sleep 1.5; join mesh; shot wifi-next-password; key "$good"; combo enter 1.8; did "another network after the radio was off" "AddAndActivateConnection Mesh"; ok "gets its password and nothing else" "$(settings | grep -o '"psk": "[^"]*"')" '"psk": "'"$good"'"'
  nm; open; join nord; key halfsecret; radio Plug boolean:false; radio Plug boolean:true; sleep 1; join mesh; combo enter; ok "nor after the adapter was unplugged" "$(calls)" ""; combo esc
  # The access point that was there when the page opened is gone, the network is not
  nm; open; join mesh; radio LeaveBest string:Mesh; key "$good"; combo enter 1.8; shot wifi-other-point; did "goes through another access point" "AddAndActivateConnection Mesh"; ok "with that password" "$(settings | grep -o '"psk": "[^"]*"')" '"psk": "'"$good"'"'
  nm; open; join mesh; radio Leave string:Mesh; key "$good"; combo enter 0.5; shot wifi-no-point; ok "a network that is gone is not tried" "$(calls)" ""
  open; join turned 1.6; shot wifi-turned; calls >/dev/null; nm
  open; join attic 1.5; shot wifi-attic; did "a saved one with an old password asks for the new one" "ActivateConnection Home 1"
  key "$good"; combo enter 1.8; did "which is stored" "Update Home 1,ActivateConnection Home 1"; ok "in the same connection" "$(settings | grep '"update".*"id": "Home 1"' | grep -o '"psk": "[^"]*"')" '"psk": "'"$good"'"'
  open; join loft 1.5; key other; combo enter 1.8; did "WPA3 that is saved, on a network that also has WPA2" "ActivateConnection Loft,Update Loft,ActivateConnection Loft"; ok "stays WPA3" "$(settings | grep -o '"key-mgmt": "[a-z-]*", "psk": "[^"]*"')" '"key-mgmt": "sae", "psk": "other"'
  ok "no password is an argument" "$(in_box 'for p in /proc/[0-9]*; do tr "\0" " " <$p/cmdline; echo; done 2>/dev/null' | grep -c "horse")" 0; leaks

  # Disconnect and forget
  nm; open; combo alt+d 0.8; shot wifi-disconnected; did "Alt+D disconnects" "Disconnect"
  open; combo alt+f; shot wifi-forget; ok "Alt+F asks first" "$(calls)" ""; combo alt+f 0.8; did "then it forgets" "Delete Studio"
  key studio; combo enter; shot wifi-forgotten; ok "and needs a password" "$(calls)" ""

  # Networks come and go
  nm; open; sleep 1; key -k Down -k Down -k Down; radio Leave string:Studio; shot wifi-left; radio Come string:Harbour int32:95; radio Strength string:Guest int32:9; shot wifi-came; combo enter; shot wifi-kept; did "the selection stays with its network" "AddAndActivateConnection Guest"
  radio Join string:Attic; shot wifi-others; sleep 1.5; calls >/dev/null
  radio Power boolean:false; shot wifi-off; ok "somebody turns it off" "$(state menu)" wifi; radio Power boolean:true; sleep 1.5; shot wifi-back; combo enter 1; did "and on again: it begins with the first network" "ActivateConnection Studio"
  radio Plug boolean:false; shot wifi-unplugged; radio Plug boolean:true; sleep 0.3; radio Hardware boolean:false; shot wifi-blocked; radio Hardware boolean:true; sleep 1.5; shot wifi-unblocked
  in_box 'kill $(cat /tmp/sbx/nm.pid); rm /tmp/sbx/nm.pid'; sleep 0.4; shot wifi-died; ok "NetworkManager ends, the menu does not" "$(state menu)" wifi

  # The radio
  nm; open; key disable; combo enter 0.8; did "turns it off" "set WirelessEnabled off"; ok "and closes" "$(state menu)" ""
  open; shot wifi-is-off; combo enter 0.3; shot wifi-turning-on; sleep 2.2; shot wifi-is-on; did "turns it on" "set WirelessEnabled on"
  combo enter 1; shot wifi-first; did "the first network is selected then, not the row that turns it off" "ActivateConnection Studio"
  combo esc; nm '{"radio": false, "first": 2500}'; open; combo enter 1.2; shot wifi-scanning; for _ in {1..6}; do combo enter 0.1; done; ok "nothing turns it off again before there are networks" "$(calls) $(state menu)" "set WirelessEnabled on wifi"
  sleep 1.2; shot wifi-scanning-done; combo enter 1; did "and then the first one is selected" "ActivateConnection Studio"
  combo esc; nm '{"hardware": false}'; open; shot wifi-hard; ok "a switch blocks it" "$(state menu)" wifi
  combo esc; nm '{"wifi": false}'; open; shot wifi-none; ok "no adapter" "$(state menu)" wifi
  combo esc; nm '{"empty": true}'; open; sleep 1.2; shot wifi-empty; combo esc; nm '{"managed": false}'; open; shot wifi-unmanaged; combo enter 0.6; did "no networks: there is still the last row" "set WirelessEnabled off"

  # Internet connectivity check
  nm '{"internet": true}'; open; shot wifi-online; join guest 1.8; shot wifi-portal; combo esc

  # What goes on without the window
  nm; notified >/dev/null; open; join guest 0.1; combo esc 1.8; ok "connected after the window is gone" "$(notified)" "Wi-Fi Connected to Guest"
  open; join nord; key "$bad_one"; combo enter 0.1; combo esc 1.8; ok "failed after the window is gone" "$(notified)" "Wi-Fi Failed to connect to Café Nord: Wrong password"; did "and not kept" "AddAndActivateConnection Café Nord,Delete Café Nord"
  leaks
}
