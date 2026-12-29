#!/usr/bin/env bash
# Drives the real window with keys. check.sh runs all parts at once, each in a sandbox of its own
W=$(cd "$(dirname "$(readlink -f "$0")")/.." && pwd); S=$W/sandbox/sandbox.sh; B=$W/target/release/wayland-shell
[ -n "${WAYLAND_SHELL_EMOJI:-}" ] || exec nix develop "$W" -c "$0" "$@"
if [ $# = 0 ]; then
  (cd "$W" && cargo build --release) || exit
  "$S" list >/dev/null; jobs=(); logs=$(mktemp -d)
  for part in programs shell grid clipboard launcher; do
    ("$W/test/restart.sh" "check-$part" && "$0" "$part"; code=$?; NAME=check-$part "$W/test/try.sh" stop >/dev/null; exit $code) >"$logs/$part" 2>&1 & jobs+=($!)
  done
  bad=0; for job in "${jobs[@]}"; do wait "$job" || bad=1; done
  cat "$logs"/*; rm -r "$logs"; exit $bad
fi
box=check-$1; mkdir -p "$W/shots"; bad=0 extra=()
ok() { if [ "$2" == "$3" ]; then echo "ok    $1"; else echo "FAIL  $1: got <$2>, wanted <$3>"; bad=1; fi; }
in_box() { "$S" exec "$box" -e CLIPHIST_DB_PATH=/tmp/clip.db "${extra[@]}" -- bash -c "$1" _ "$B"; }
key() { "$S" key "$box" "$@" >/dev/null; sleep 0.25; }; combo() { "$S" combo "$box" "$1" >/dev/null; sleep "${2:-0.3}"; }
shot() { "$S" shot "$box" "$W/shots/$1.png" >/dev/null 2>&1; }
bg() { in_box "rm -f /tmp/sbx/code"; in_box "($1) >/tmp/sbx/out 2>/tmp/sbx/err; echo \$? >/tmp/sbx/code.new; mv /tmp/sbx/code.new /tmp/sbx/code" & sleep 0.6; }
out() { in_box "for i in {1..60}; do [ -e /tmp/sbx/code ] && break; sleep 0.05; done; cat /tmp/sbx/out"; }; code() { in_box 'cat /tmp/sbx/code'; }
state() { in_box '$1 get' | jq -r ".states.$1"; }
# A terminal that writes down the line it gets
typed() { in_box "rm -f /tmp/sbx/typed"; in_box "foot sh -c 'stty -echo; read -r line; printf %s \"\$line\" >/tmp/sbx/typed; sleep 1' >/dev/null 2>&1 & sleep 0.6; \$1 menu $1"; sleep 0.6; }

programs() {
  bg 'printf "%s\n" one "say \"hi\" \\ <b>&amp;</b> \$HOME" "{not json" 日本語 | $1 pick'; key hi; combo enter; ok "a row with quotes, backslash and markup" "$(out)" 'say "hi" \ <b>&amp;</b> $HOME'; ok "exit code" "$(code)" 0
  bg 'printf "%s\n" one two | $1 pick'; combo esc; ok "cancelled: no output" "$(out)" ""; ok "cancelled: exit code" "$(code)" 1
  bg 'printf "%s\n" one two three | $1 pick --multi'; combo tab; combo down; combo tab; combo enter; ok "several rows" "$(out | paste -sd,)" "one,three"
  bg 'printf "%s\n" one two three | $1 pick'; combo ctrl+j; combo alt+j; combo ctrl+k; combo enter; ok "ctrl and alt with j and k" "$(out)" two
  bg 'seq 1 30 | $1 pick'; combo ctrl+e; combo alt+e; combo ctrl+y; combo enter; ok "a page down with ctrl+e and alt+e, up with ctrl+y" "$(out)" 8
  bg 'seq 1 10 | $1 pick'; combo ctrl+e; combo ctrl+e; combo enter; ok "a page stops at the end" "$(out)" 10
  bg '$1 pick --secret --placeholder Password'; key 'pass"\word'; shot secret; combo enter; ok "a password" "$(out)" 'pass"\word'
  bg '{ echo row1; echo row2; sleep 1.2; echo row3; sleep 3; } | $1 pick'; combo down 1.3; combo enter; ok "rows that come later keep the selection" "$(out)" row2
  bg '$1 run '"$W/test/odd.sh"; combo enter; out >/dev/null; ok "unknown messages and fields are skipped" "$(in_box 'cat /tmp/sbx/event')" '{"pick":{"id":"x","action":"open"}}'
  extra=(-e SHELL_TEST_A=nix -e SECRET_TOKEN=abc); in_box 'rm -f /tmp/events; cd /tmp; $1 menu env first "second third"'; sleep 0.4; shot env; extra=()
  key SHELL; combo enter; ok "a menu gets the variables it is registered for" "$(in_box 'grep -c SHELL_TEST_A=nix /tmp/events')" 1
  extra=(-e SECRET_TOKEN=abc); in_box 'cd /tmp; $1 menu env first "second third"'; extra=(); sleep 0.3; key SECRET; combo enter; combo esc; ok "and no others" "$(in_box 'grep -c SECRET_TOKEN /tmp/events')" 0
}
shell() {
  in_box '$1 menu nothing 2>/tmp/sbx/err; echo $? >/tmp/sbx/code'; ok "a menu that does not exist" "$(code)" 2
  in_box 'for i in {1..24}; do $1 menu clipboard; sleep 0.0$((i % 10)); done; $1 get >/dev/null'; ok "survives being opened again and again" "$?" 0; sleep 0.3; [ -z "$(state menu)" ] || combo esc
  in_box '$1 menu broken'; sleep 0.4; shot broken; combo esc
  bg '$1 run '"$W/test/dies.sh"; ok "(its window was open)" "$(in_box 'ls /tmp/sbx/code 2>&1 | grep -c cannot')" 1; sleep 1.2; ok "a back end that is killed closes its window" "$(state menu)" ""
  bg 'echo first | $1 pick'; in_box '$1 menu search'; sleep 0.3; ok "another menu replaces an open one" "$(out)$(code)" 1; ok "and is open" "$(state menu)" search
  in_box '$1 menu search'; sleep 0.3; ok "the same key closes it" "$(state menu)" ""
  in_box '$1 dnd game on; $1 dnd meeting on; $1 dnd game off'; ok "do not disturb while anyone wants it" "$(state dnd)" true; in_box '$1 dnd meeting off'; ok "and then not" "$(state dnd)" false
  ok "an unknown request gets an answer" "$(in_box 'echo "{\"later\":{}}" | timeout 2 nc -U $XDG_RUNTIME_DIR/wayland-shell.sock' | jq -r .error.text | cut -c1-28)" "the shell does not know this"
  ok "no menu if the lock state is unknown" "$(in_box 'export WAYLAND_SHELL_SOCKET=/tmp/second.sock; HYPRLAND_INSTANCE_SIGNATURE=none "$1" daemon >/dev/null 2>&1 & p=$!; sleep 0.9; WAYLAND_SHELL_SOCKET=/tmp/second.sock "$1" menu search 2>&1; kill $p')" "wayland-shell: Hyprland does not say whether the session is locked"
  ok "clipboard without a history says so" "$(in_box 'export WAYLAND_SHELL_SOCKET=/tmp/third.sock; CLIPHIST_DB_PATH=/tmp/none.db "$1" daemon >/dev/null 2>&1 & p=$!; sleep 0.9; export WAYLAND_SHELL_SOCKET=/tmp/third.sock; "$1" menu clipboard; sleep 0.5; "$1" get; kill $p' | jq -r .states.menu)" clipboard
  in_box '(timeout 0.8 $1 watch >/tmp/sbx/watch) & sleep 0.2; $1 dnd a on; sleep 0.1; $1 dnd a off; wait'; ok "watch reports each change" "$(in_box 'jq -c .states.dnd /tmp/sbx/watch' | paste -sd,)" "false,true,false"
}
grid() {
  emoji() { in_box '$1 menu emoji'; sleep 0.5; }; copied() { in_box 'wl-paste -n'; }
  emoji; shot emoji; combo enter; ok "emoji: the first one" "$(copied)" 😀
  emoji; combo down; combo right; combo right; combo left; shot emoji-moved; combo enter; ok "emoji: a row down, one to the right" "$(copied)" "$(sed -n 12p "$WAYLAND_SHELL_EMOJI" | cut -f1)"
  emoji; combo alt+j; combo alt+l; combo enter; ok "emoji: the same with alt+j and alt+l" "$(copied)" "$(sed -n 12p "$WAYLAND_SHELL_EMOJI" | cut -f1)"
  emoji; key "red heart"; shot emoji-typed; combo enter; ok "emoji: by name" "$(copied)" ❤️
  emoji; key "xmas"; key -k BackSpace -k BackSpace -k BackSpace -k BackSpace; key celebration; combo enter; ok "emoji: by keyword" "$(grep -P "^$(copied)\t" "$WAYLAND_SHELL_EMOJI" | grep -c celebration)" 1
  emoji; for _ in {1..9}; do "$S" combo "$box" down >/dev/null; done; sleep 0.5; shot emoji-scrolled; combo enter; ok "emoji: below the seven visible rows" "$(copied)" "$(in_box 'cat /tmp/none 2>/dev/null'; sed -n 91p "$WAYLAND_SHELL_EMOJI" | cut -f1)"
  bg 'printf "%s\n" "{\"row\":{\"id\":\"a\",\"icon\":{\"text\":\"A\"}}}" "{\"row\":{\"id\":\"b\",\"icon\":{\"text\":\"B\"}}}" "{\"row\":{\"id\":\"c\",\"icon\":{\"text\":\"C\"}}}" | $1 pick --grid --columns 2'; combo down; combo enter; ok "a grid of a script, with 2 columns" "$(out)" c
  typed emoji; key "grinning cat"; combo enter 0.8; combo enter 0.3; ok "emoji: pasted into the window below" "$(in_box 'cat /tmp/sbx/typed')" 😺
}
clipboard() {
  # It also types the text into nothing, which has to be over before the next menu opens
  in_box '$1 menu clipboard'; sleep 0.6; key "285 "; combo enter 1.5; ok "clipboard: copies the exact text" "$(in_box 'wl-paste -n | sha256sum')" "$(in_box 'id=$(cliphist list | grep -m1 -P "\t285 " | cut -f1); cliphist decode $id | sha256sum')"
  in_box '$1 menu clipboard'; sleep 0.6; shot clipboard; key "284 "; n=$(in_box 'cliphist list | wc -l'); combo alt+x; shot confirm; ok "clipboard: deleting asks first" "$(in_box 'cliphist list | wc -l')" "$n"
  combo alt+x 0.4; ok "clipboard: the second time it deletes" "$(in_box 'cliphist list | wc -l')" "$((n - 1))"; combo esc
  typed clipboard; key DBE99B; combo enter 0.8; combo enter 0.3; ok "clipboard: pasted into the window below" "$(in_box 'cat /tmp/sbx/typed')" "#DBE99B"
  in_box '$1 menu search'; sleep 0.5; key zzz; combo enter 0.5; ok "launcher: starts a program" "$(in_box 'grep -c ^HOME= /tmp/sbx/launched')" 1; ok "launcher: without the variables of the shell" "$(in_box 'grep -cE "^(WAYLAND_SHELL_|GDK_PIXBUF_MODULE_FILE)" /tmp/sbx/launched')" 0
  in_box '$1 menu search'; sleep 0.5; shot search; combo down; combo down 0.4; shot search-moved; combo esc
  in_box '$1 menu bluetooth'; sleep 0.8; shot bluetooth; combo esc
}
launcher() {
  local run=$W/sandbox/run/$box today=$(($(date +%s) / 86400)); local used=$run/state/wayland-shell/launches.json; mkdir -p "${used%/*}"
  # Opens it, types what is given and says what has started
  start() { in_box 'rm -f /tmp/sbx/launched; $1 menu search'; sleep 0.5; [ -z "${1:-}" ] || key "$1"; [ -z "${2:-}" ] || shot "$2"; combo enter 0.5; in_box 'cat /tmp/sbx/launched'; }
  rm -f "$used"; printf '%s\n' "3 qqtool-writer.desktop" "40 paint-qqtool.desktop" "not a line of rofi" >"$run/cache/rofi3.druncache"
  ok "launcher: starts with the order of rofi" "$(start "" launcher)" "Paint Qqtool"; ok "launcher: and counts from there" "$(jq -c '[.[] | add] | sort' "$used")" "[3,41]"
  ok "launcher: only the user can read it" "$(stat -c %a "$used")" 600
  echo "9000 qqtool-writer.desktop" >"$run/cache/rofi3.druncache"; ok "launcher: reads rofi only once" "$(start)" "Paint Qqtool"
  ok "launcher: a used one wins while typing" "$(start qqt launcher-typed)" "Paint Qqtool"; ok "launcher: the whole name wins over that" "$(start qqtool)" Qqtool
  echo '{}' >"$used"; ok "launcher: without a history the match decides" "$(start qqt)" Qqtool
  echo '{}' >"$used"; start "qqtool wri" >/dev/null; ok "launcher: what was started is first at the next opening" "$(start)" "Qqtool Writer"
  echo "{\"qqtool-writer.desktop\":{\"$((today - 60))\":1000000},\"paint-qqtool.desktop\":{\"$((today - 7))\":100}}" >"$used"; ok "launcher: 100 last week come before a million two months ago" "$(start)" "Paint Qqtool"
  echo '{"qqtool.desktop":{' >"$used"; ok "launcher: a damaged history is an empty one" "$(start "paint q")" "Paint Qqtool"; ok "launcher: and is replaced" "$(jq -c . "$used")" "{\"paint-qqtool.desktop\":{\"$today\":1}}"
}
"$1"; exit $bad
