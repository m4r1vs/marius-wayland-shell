# The SSH menu, for check.sh. Its hosts are made up, `ssh` is test/fake-bin/ssh in every sandbox, and the terminal is
# test/fake-bin/record. The home of a sandbox is empty, so there is no ~/.ssh to read
part() {
  local calls=/tmp/sbx/calls dir=/tmp/sbx/ssh out=$W/sandbox/run/$box/rt/ssh i
  mkdir -p "$out"; ok "ssh: is a fake, and there is no configuration" "$(in_box 'readlink -f "$(command -v ssh)"; ls -d ~/.ssh 2>/dev/null')" "$FAKE/ssh"
  [ "$bad" = 0 ] || return
  opens() { [ -z "$(state menu)" ] || combo esc; in_box "rm -f $calls"; in_box '$1 menu ssh'; sleep "${1:-0.7}"; }
  ran() { in_box "cat $calls 2>/dev/null" | jq -r '.[1:] | join("|")' | paste -sd,; }
  # Only its own part: the commands of the power menu stay the fakes that try.sh has written
  settings() { jq --arg fake "$FAKE/record" --arg config "$dir/$1" '.ssh = ({terminal: [$fake, "--title=ssh {host}", "-e"], remote: "exec \"$SHELL\" -l", plainHosts: ["windows", "windows.local"]} + (if $config == "/tmp/sbx/ssh/" then {} else {configFile: $config} end))' "$CONF/settings.json" >"$CONF/new"; mv "$CONF/new" "$CONF/settings.json"; }
  cat >"$out/config" <<HOSTS
# Comments, quotes, patterns and other files
Include $dir/more-*
Host web web.local db-main db-replica   # two databases
Host "backup" git *.example.org !git
Host printer.local windows windows.local sbx-$box
Host build-machine-in-the-basement.example.org
Host slow
Match user nobody
Host *
  User somebody
HOSTS
  echo "Host studio attic" >"$out/more-1"; { echo "Include $dir/config"; echo "Host gateway"; } >"$out/more-2"; echo "Host none" >"$out/other"
  cat >"$out/config.answers" <<'HOSTS'
studio ada 192.168.1.20
attic ada attic.example.org
gateway root 192.168.1.1
web deploy web-1.example.org
db-main postgres db-main.internal.example.org
db-replica postgres db-replica.internal.example.org
backup somebody backup
git git git.example.org
printer.local somebody printer.local
windows Administrator windows
web.local deploy web-1.local
build-machine-in-the-basement.example.org continuous-integration build-machine-in-the-basement.example.org
slow somebody slow 9
HOSTS
  settings config
  opens 0.3; shot ssh-early; sleep 1; shot ssh; combo enter 0.6; ok "ssh: the first host, in the terminal" "$(ran)" "--title=ssh studio|-e|ssh|-F|$dir/config|-t|--|studio|exec \"\$SHELL\" -l"; ok "ssh: and the window is closed" "$(state menu)" ""
  opens; combo down; combo right; shot ssh-moved; combo enter 0.6; ok "ssh: a row down and one to the right" "$(ran | cut -d'|' -f1)" "--title=ssh db-main"
  opens; key windows; combo enter 0.6; ok "ssh: a host without a shell gets no command" "$(ran)" "--title=ssh windows|-e|ssh|-F|$dir/config|--|windows"
  opens; key web; shot ssh-typed; key .local; shot ssh-hidden; combo enter 0.6; ok "ssh: a name that is not shown can be typed" "$(ran | cut -d'|' -f1)" "--title=ssh web.local"
  # Letters that are only somewhere in a name, or a longer name, are another machine
  printf 'Host printer.local\nHost pi pi.local\nHost nas.localnet.example\nHost nas nas.local\n' >"$out/near"; settings near
  opens; key pi.local; combo enter 0.6; ok "ssh: a name that is not shown, with letters of another one" "$(ran | cut -d'|' -f1)" "--title=ssh pi.local"
  opens; key nas.local; combo enter 0.6; ok "ssh: a name that is not shown, at the start of another one" "$(ran | cut -d'|' -f1)" "--title=ssh nas.local"
  opens; key nas.local; combo right; combo enter 0.6; ok "ssh: and the other one next to it" "$(ran | cut -d'|' -f1)" "--title=ssh nas.localnet.example"
  opens; key pte; shot ssh-letters; combo enter 0.6; ok "ssh: letters of a name are no host" "$(ran)$(state menu)" ssh
  # Enter before the rows for the text are there
  for text in pi.local nas; do
    [ -z "$(state menu)" ] || combo esc; in_box "rm -f $calls"; in_box '$1 menu ssh; sleep 0.5; wtype '"$text"' -k Return'; sleep 0.6; ok "ssh: $text and Enter at once" "$(ran | cut -d'|' -f1)" "--title=ssh $text"
  done
  opens; in_box 'wtype pte -k Return'; sleep 0.6; ok "ssh: also if there is no such host" "$(ran)$(state menu)" ssh
  settings config
  opens; key 192.168; combo enter; ok "ssh: addresses are not searched" "$(ran)" ""; shot ssh-unknown; ok "ssh: the window says that it does not know it" "$(state menu)" ssh
  key -k BackSpace -k BackSpace -k BackSpace -k BackSpace -k BackSpace -k BackSpace -k BackSpace; key attic; combo enter 0.6; ok "ssh: and goes on" "$(ran | cut -d'|' -f1)" "--title=ssh attic"
  opens; key "sbx-"; combo enter; ok "ssh: this machine itself is not offered" "$(ran)" ""; combo esc; ok "ssh: Esc does nothing" "$(ran)$(state menu)" ""
  opens 2.9; shot ssh-slow; ok "ssh: a host that does not answer holds up nothing" "$(state menu)" ssh; combo esc
  for i in {01..60}; do echo "Host machine-$i"; echo "machine-$i user-$i machine-$i.example.org" >>"$out/many.answers"; done >"$out/many"
  settings many; opens; combo ctrl+e; combo enter 0.6; ok "ssh: ctrl+e is a page down" "$(ran | cut -d'|' -f1)" "--title=ssh machine-22"
  opens; combo ctrl+e; combo down; combo ctrl+y; combo enter 0.6; ok "ssh: ctrl+y is one up" "$(ran | cut -d'|' -f1)" "--title=ssh machine-04"
  opens; combo ctrl+e; combo down; combo right; sleep 0.5; shot ssh-many; key 47; combo enter 0.6; ok "ssh: many hosts" "$(ran | cut -d'|' -f1)" "--title=ssh machine-47"
  settings ""; opens; shot ssh-empty; combo enter; ok "ssh: without hosts nothing happens" "$(ran)$(state menu)" ssh
  jq '.ssh.terminal = "foot"' "$CONF/settings.json" >"$CONF/new"; mv "$CONF/new" "$CONF/settings.json"; opens; shot ssh-wrong; ok "ssh: with wrong settings the window says so" "$(state menu)" ssh
  local bell; bell=$("$S" spawn "$box" -- "$PY" -m dbusmock --session -t notification_daemon -l /tmp/sbx/notes 2>/dev/null); sleep 0.8
  settings config; jq '.ssh.terminal = ["/does/not/exist"]' "$CONF/settings.json" >"$CONF/new"; mv "$CONF/new" "$CONF/settings.json"
  opens; combo enter 0.6; ok "ssh: a terminal that is not there is told" "$(in_box 'cat /tmp/sbx/notes' | grep -c '"Could not open a terminal" "/does/not/exist: ')" 1
  "$S" kill "$box" "$bell"
  ok "ssh: the commands of the power menu were fakes all the time" "$(jq -r '.power | [.lock, .suspend, .hibernate, .shutdown, .reboot, .firmware] | map(.[0]) | unique | .[]' "$CONF/settings.json")" "$FAKE/record"
}
