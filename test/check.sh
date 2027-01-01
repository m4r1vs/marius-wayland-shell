#!/usr/bin/env bash
# Drives the real window with keys. check.sh runs all parts at once, each in a sandbox of its own, check.sh PART… only
# those. MODE=dark does it in dark, BOX is the start of the names of the sandboxes. Pictures are in shots/.
# A part is a function below, or `part() { … }` in a file of its own, test/PART.sh, that is found by itself and can use
# all functions below. What it needs from the dev shell goes into the sandbox by its path: "$PY" is a python with
# dbusmock, "$FAKE" is test/fake-bin. in_box has both, and the private bus as the system bus: made up services are started
# with it before the menu opens, like `in_box '"$PY" -m dbusmock --system NAME PATH INTERFACE >/dev/null 2>&1 &'`. settings.json is read at each opening, so a part writes "$CONF/settings.json".
# A key that is missing there is the real program (systemctl poweroff), so it always has a fake for each command of power.
# `ssh` and `rfkill` are fakes in every sandbox, by sandbox/stubs. What they answer is in files, see test/fake-bin
W=$(cd "$(dirname "$(readlink -f "$0")")/.." && pwd); S=$W/sandbox/sandbox.sh; B=$W/target/release/wayland-shell; export BOX=${BOX:-check${MODE:+-$MODE}}
[ -n "${WAYLAND_SHELL_EMOJI:-}" ] || exec nix develop "$W" -c "$0" "$@"
if [ "${1:-}" != --in ]; then
  parts=("$@"); [ $# -gt 0 ] || mapfile -t parts < <(printf '%s\n' programs shell grid clipboard launcher plugins pages rows; grep -l '^part() {' "$W"/test/*.sh | sed 's|.*/||; s/\.sh$//' | grep -vx check)
  (cd "$W" && cargo build --release) || exit
  "$S" list >/dev/null; jobs=(); logs=$(mktemp -d)
  for part in "${parts[@]}"; do
    ("$W/test/restart.sh" "$BOX-$part" && "$0" --in "$part"; code=$?; echo "($part took ${SECONDS}s)"; NAME=$BOX-$part "$W/test/try.sh" stop >/dev/null; exit $code) >"$logs/$part" 2>&1 & jobs+=($!)
  done
  bad=0; for job in "${jobs[@]}"; do wait "$job" || bad=1; done
  cat "$logs"/*; rm -r "$logs"; exit $bad
fi
part=$2 box=$BOX-$2; SHOTS=$W/shots${MODE:+/$MODE}; PY=$(command -v python3); FAKE=$W/test/fake-bin; CONF=$W/sandbox/run/$box/config/wayland-shell; export PY FAKE CONF
mkdir -p "$SHOTS"; bad=0 extra=()
ok() { if [ "$2" == "$3" ]; then echo "ok    $1"; else echo "FAIL  $1: got <$2>, wanted <$3>"; bad=1; fi; }
in_box() { "$S" exec "$box" -e DBUS_SYSTEM_BUS_ADDRESS=unix:path=/tmp/sbx/bus -e PY="$PY" -e FAKE="$FAKE" -e CLIPHIST_DB_PATH=/tmp/clip.db "${extra[@]}" -- bash -c "$1" _ "$B"; }
key() { "$S" key "$box" "$@" >/dev/null; sleep 0.25; }; combo() { "$S" combo "$box" "$1" >/dev/null; sleep "${2:-0.3}"; }
shot() { "$S" shot "$box" "$SHOTS/$1.png" >/dev/null 2>&1; }
bg() { in_box "rm -f /tmp/sbx/code"; in_box "($1) >/tmp/sbx/out 2>/tmp/sbx/err; echo \$? >/tmp/sbx/code.new; mv /tmp/sbx/code.new /tmp/sbx/code" & sleep 0.6; }
out() { in_box "for i in {1..60}; do [ -e /tmp/sbx/code ] && break; sleep 0.05; done; cat /tmp/sbx/out"; }; code() { in_box 'cat /tmp/sbx/code'; }
# 0 if two pictures are the same
same() { "$S" diff "$SHOTS/$1.png" "$SHOTS/$2.png" 0.1 >/dev/null; echo $?; }
# Esc until it is closed, as it can be on a page that has one before it
shut() { local _; for _ in 1 2 3 4; do [ -n "$(state menu)" ] || return 0; combo esc; done; }
state() { in_box '$1 get' | jq -r ".states.$1"; }
# A terminal that writes down the line it gets
typed() { in_box "rm -f /tmp/sbx/typed"; in_box "foot sh -c 'stty -echo; read -r line; printf %s \"\$line\" >/tmp/sbx/typed; sleep 1' >/dev/null 2>&1 & sleep 0.6; \$1 menu $1"; sleep 0.6; }

programs() {
  bg 'printf "%s\n" one "say \"hi\" \\ <b>&amp;</b> \$HOME" "{not json" 日本語 | $1 pick'; key hi; combo enter; ok "a row with quotes, backslash and markup" "$(out)" 'say "hi" \ <b>&amp;</b> $HOME'; ok "exit code" "$(code)" 0
  bg 'printf "%s\n" one two | $1 pick'; combo esc; ok "cancelled: no output" "$(out)" ""; ok "cancelled: exit code" "$(code)" 1
  bg 'printf "%s\n" one two three | $1 pick --multi'; combo tab; combo down; combo tab; combo enter; ok "several rows" "$(out | paste -sd,)" "one,three"
  bg 'printf "%s\n" one two three | $1 pick'; combo ctrl+j; combo alt+j; combo ctrl+k; combo enter; ok "ctrl and alt with j and k" "$(out)" two
  bg 'printf "%s\n" one two three | $1 pick'; combo tab; combo tab; combo shift+tab; combo enter; ok "tab and shift+tab" "$(out)" two
  bg 'printf "%s\n" one two three | $1 pick --multi'; combo tab; combo shift+tab; combo tab; combo tab; combo enter; ok "shift+tab marks nothing" "$(out | paste -sd,)" two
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
  ok "the programs of the built in menus are fakes" "$(in_box 'for p in systemctl loginctl hyprlock ssh rfkill; do command -v $p; done' | grep -vc "/sandbox/stubs/")" 0
  # Each of these has a file of its own that says when it is ready
  for menu in power ssh bluetooth wifi; do
    grep -q 'pub const READY: bool = true' "$W/daemon/src/menus/$menu.rs" || ok "$menu is not offered before it is ready" "$(in_box "\$1 menu $menu 2>&1; echo \$?" | paste -sd' ')" "wayland-shell: there is no menu $menu 2"
  done
  in_box '$1 menu nothing 2>/tmp/sbx/err; echo $? >/tmp/sbx/code'; ok "a menu that does not exist" "$(code)" 2
  in_box 'for i in {1..24}; do $1 menu clipboard; sleep 0.0$((i % 10)); done; $1 get >/dev/null'; ok "survives being opened again and again" "$?" 0; sleep 0.3; shut
  in_box '$1 menu broken'; sleep 0.4; shot broken; combo esc
  bg '$1 run '"$W/test/dies.sh"; ok "(its window was open)" "$(in_box 'ls /tmp/sbx/code 2>&1 | grep -c cannot')" 1; sleep 1.2; ok "a back end that is killed closes its window" "$(state menu)" ""
  bg 'echo first | $1 pick'; in_box '$1 menu search'; sleep 0.3; ok "another menu replaces an open one" "$(out)$(code)" 1; ok "and is open" "$(state menu)" search
  in_box '$1 menu search'; sleep 0.3; ok "the same key closes it" "$(state menu)" ""
  in_box '$1 close; echo $? >/tmp/sbx/code'; ok "close without a menu is no error" "$(code)" 0
  bg '$1 menu --wait search'; in_box '$1 close'; ok "close takes the menu away" "$(state menu)" ""; ok "(whose client is told that it was cancelled)" "$(out)$(code)" 1
  typed search; in_box '$1 close'; key free -k Return; ok "close: then the window below has the keyboard" "$(in_box 'cat /tmp/sbx/typed')" free
  in_box '$1 dnd game on; $1 dnd meeting on; $1 dnd game off'; ok "do not disturb while anyone wants it" "$(state dnd)" true; in_box '$1 dnd meeting off'; ok "and then not" "$(state dnd)" false
  ok "an unknown request gets an answer" "$(in_box 'echo "{\"later\":{}}" | timeout 2 nc -U $XDG_RUNTIME_DIR/wayland-shell.sock' | jq -r .error.text | cut -c1-28)" "the shell does not know this"
  ok "no menu if the lock state is unknown" "$(in_box 'export WAYLAND_SHELL_SOCKET=/tmp/second.sock; HYPRLAND_INSTANCE_SIGNATURE=none "$1" daemon >/dev/null 2>&1 & p=$!; sleep 0.9; WAYLAND_SHELL_SOCKET=/tmp/second.sock "$1" menu search 2>&1; kill $p')" "wayland-shell: Hyprland does not say whether the session is locked"
  ok "clipboard without a history says so" "$(in_box 'export WAYLAND_SHELL_SOCKET=/tmp/third.sock; CLIPHIST_DB_PATH=/tmp/none.db "$1" daemon >/dev/null 2>&1 & p=$!; sleep 0.9; export WAYLAND_SHELL_SOCKET=/tmp/third.sock; "$1" menu clipboard; sleep 0.5; "$1" get; kill $p' | jq -r .states.menu)" clipboard
  in_box '$1 menu search'; sleep 0.4; ok "an open menu closes when the session is locked" "$(in_box '"$PY" -I '"$W"'/test/lock.py 1 & sleep 0.5; $1 get' | jq -r '.states | "\(.locked) \(.menu)"')" "true "; sleep 0.8
  in_box '$1 menu search'; sleep 0.4; ok "and opens again after that" "$(state menu)" search; combo esc
  in_box '(timeout 0.8 $1 watch >/tmp/sbx/watch) & sleep 0.2; $1 dnd a on; sleep 0.1; $1 dnd a off; wait'; ok "watch reports each change" "$(in_box 'jq -c .states.dnd /tmp/sbx/watch' | paste -sd,)" "false,true,false"
}
grid() {
  local used=$W/sandbox/run/$box/state/wayland-shell/emoji.json
  # On a busy machine it is copied later, and what is there from before would be the wrong answer
  emoji() { in_box 'wl-copy --clear; $1 menu emoji'; sleep 0.5; }; copied() { in_box 'for i in {1..60}; do wl-paste -n 2>/dev/null && break; sleep 0.05; done'; }
  rm -f "$used"
  emoji; shot emoji; combo enter; ok "emoji: the first one" "$(copied)" 😀
  ok "emoji: history is only readable by the user" "$(stat -c %a "$used")" 600
  rm -f "$used"
  emoji; combo down; combo right; combo right; combo left; shot emoji-moved; combo enter; ok "emoji: a row down, one to the right" "$(copied)" "$(sed -n 12p "$WAYLAND_SHELL_EMOJI" | cut -f1)"
  rm -f "$used"
  emoji; combo alt+j; combo alt+l; combo enter; ok "emoji: the same with alt+j and alt+l" "$(copied)" "$(sed -n 12p "$WAYLAND_SHELL_EMOJI" | cut -f1)"
  rm -f "$used"
  emoji; key "red heart"; shot emoji-typed; combo enter; ok "emoji: by name" "$(copied)" ❤️
  emoji; key "xmas"; key -k BackSpace -k BackSpace -k BackSpace -k BackSpace; key celebration; combo enter; ok "emoji: by keyword" "$(grep -P "^$(copied)\t" "$WAYLAND_SHELL_EMOJI" | grep -c celebration)" 1
  rm -f "$used"
  emoji; for _ in {1..9}; do "$S" combo "$box" down >/dev/null; done; sleep 0.5; shot emoji-scrolled; combo enter; ok "emoji: below the seven visible rows" "$(copied)" "$(in_box 'cat /tmp/none 2>/dev/null'; sed -n 91p "$WAYLAND_SHELL_EMOJI" | cut -f1)"
  # Recently used emoji appear first, weighted by use, and do not duplicate while searching
  rm -f "$used"
  emoji; combo enter
  emoji; key "red heart"; combo enter
  emoji; key "red heart"; combo enter
  emoji; key "rocket"; combo enter
  emoji; shot emoji-recent; combo enter; ok "emoji: most used comes first" "$(copied)" ❤️
  emoji; combo down; combo right; combo enter; ok "emoji: down from recently used enters all emoji" "$(copied)" "$(sed -n 2p "$WAYLAND_SHELL_EMOJI" | cut -f1)"
  emoji; key "rocket"; combo enter; ok "emoji: recently used matches search" "$(copied)" 🚀
  emoji; key "rocket"; combo right; combo enter; ok "emoji: searching hides the duplicate shortcut" "$([ "$(copied)" != "🚀" ] && echo ok)" ok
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
  in_box '$1 menu devices'; sleep 0.8; shot devices; combo esc
}
# What a plugin can send, with the pages of demo/src/bin/menu-pages-demo.rs, which write down what they get. In three
# parts, as they take the longest
plugins_ready() {
  local d=$W/sandbox/run/$box/rt/pictures i; mkdir -p "$d"
  for i in {1..11}; do magick -size 688x388 "plasma:hsl($((i * 33)),50%,45%)-hsl($((i * 33 + 60)),60%,75%)" "$d/wall-$i.jpg"; done
  magick -size 256x256 xc:none -fill '#d9774b' -draw 'circle 128,140 128,30' -fill white -draw 'circle 95,120 95,102 circle 160,120 160,102' "$d/face.png"
  page() { shut; in_box '$1 menu pages '"$1"; sleep "${2:-0.5}"; }
  # All that was picked since the page was opened, as `ID ACTION TEXT`
  picked() { in_box 'cat /tmp/sbx/events' | jq -r '.pick // empty | "\(.id // "-") \(.action) \(.query // "")" | rtrimstr(" ")' | paste -sd,; }
  told() { in_box 'cat /tmp/sbx/events' | jq -r ".$1 // empty | \"\(.view) \(.text // \"\")\"" | paste -sd,; }
  # Where the menu begins, and how high it is, without the pointer, which waits in the corner
  "$S" ptr "$box" move 5 5 >/dev/null
  begins() { magick "$SHOTS/$1.png" -shave 60x60 +repage -fuzz 1% -trim -format '%X%Y' info:; }
  height() { magick "$SHOTS/$1.png" -shave 60x60 +repage -fuzz 1% -trim -format '%h' info:; }

}
plugins() {
  plugins_ready
  page search; key 300; combo enter; ok "search title: a hint is not found" "$(picked)" ""; key -k BackSpace -k BackSpace -k BackSpace; key red; combo enter; ok "search title: keywords are" "$(picked)" "warm open red"
  page query; key 7; ok "query: the text is there, and only what is typed is told" "$(told query)" "q1 42 7"; combo enter; key 1; ok "query: an empty one clears the field" "$(told query)" "q1 42 7,q1 1"
  combo down; combo enter; key 3; ok "query: on a new page" "$(told query)" "q1 42 7,q1 1,q2 7 * 3"
  key -k BackSpace -k BackSpace -k BackSpace -k BackSpace -k BackSpace; ok "query: (not back yet)" "$(told back)" ""; key -k BackSpace; ok "query: back from an empty field" "$(told back)" "q2 "
  page hint; shot hint; page large; shot body-large; page middle; shot body-middle; page long; shot body-long; combo ctrl+e; combo pagedown; shot body-scrolled; ok "body: a long text scrolls" "$(same body-long body-scrolled)" 1
  combo enter; ok "body: and the selection stays" "$(picked)" "open open"
  page middle; combo ctrl+e; combo enter; ok "body: with a short one the keys move the rows" "$(picked)" "delete open"
  page text; shot body-only; combo enter; ok "layout text: no rows" "$(picked)" ""
  key abc; shot body-typed; ok "input none: takes no text" "$(same body-only body-typed)" 0; key -k BackSpace; ok "input none: one backspace goes back" "$(told back)" "main "
  page values; key n; combo enter; ok "input query: the first of the new rows is selected" "$(picked)" "night open n"
  page values; combo down; key n; combo enter; ok "input query: also if another one was before" "$(picked)" "night open n"
  page silent; combo down; key x; combo enter; ok "input query: without an answer the first one, as no row is for the text" "$(picked)" "a open x"
  page values; key n; combo down; key -k BackSpace; combo down; combo down; combo enter; ok "input query: and it can be moved again" "$(picked)" "off open"
  page values; key xyz; shot values-none; combo enter; ok "input query: nothing without rows" "$(picked)" ""; page values; key 3400K; shot values; combo enter; ok "input query: a value instead of a row" "$(picked)" "value open 3400K"
  page always; key doc; shot other-always; combo enter; ok "other always: Enter takes the row" "$(picked)" "docs open doc"
  page always; key doc; combo ctrl+enter; ok "other always: ctrl+enter takes the text" "$(picked)" "- path doc"
  page always; key doc; combo down; combo enter; ok "other always: it is the last row" "$(picked)" "- path doc"
  page always; key /tmp/x; combo enter; ok "other always: Enter if nothing matches" "$(picked)" "- path /tmp/x"
  page always; combo ctrl+enter; ok "other always: not without a text" "$(picked)" "docs open"
  page cards; shot cards; key 10; shot other-number; combo enter; ok "other number: a number comes before a row with it" "$(picked)" "- level 10"
  page cards; key "10 %"; combo enter; ok "other number: with a percent sign" "$(picked)" "- level 10 %"
  page cards; key "kitchen 10"; combo enter; ok "other number: other text finds rows" "$(picked)" "r2 open kitchen 10"
  page cards; key hall; combo enter; ok "busy: Enter does nothing" "$(picked)" ""
  page set; shot set; combo right; combo enter; shot set-again; combo enter; ok "set: the selection stays on its row" "$(picked)" "keys open,keys open"
  page set; combo down; combo down; combo enter; combo enter; ok "set: or next to it if it is gone" "$(picked)" "power open,scan open"
  page sections; shot sections; combo down; combo right; combo right; combo up; combo enter; ok "sections: up and down between lines that are not full" "$(picked)" "s2 open"
  page sections; key l; shot sections-typed; combo enter; ok "sections: none while searching" "$(picked)" "l1 open l"
  page pictures 0.2; shot pictures-first; sleep 0.8; shot pictures; combo down; combo down; combo down 0.5; shot pictures-scrolled; combo enter; ok "pictures: three rows down" "$(picked)" "wall-8.jpg open"
}
pages() {
  plugins_ready
  page states; shot states; key qqq; sleep 0.8; shot no-match; page alone; sleep 0.4; shot alone; ok "nothing matches: only the field is left" "$(height no-match)" "$(height alone)"; ok "(which is higher with rows)" "$(($(height states) > $(height alone)))" 1
  page tiles; shot tiles; page icons; shot icons
  page keys; key caf; shot keys-none; page notes; key works; shot notes-one; ok "keys: no line for them if no row that is left has one" "$(height keys-none)" "$(height notes-one)"
  page danger; combo right; combo enter; shot danger; ok "danger: Enter asks first" "$(picked)" ""; combo left; combo right; combo enter; ok "danger: moving away takes it back" "$(picked)" ""; combo enter; ok "danger: the second time it runs" "$(picked)" "off open"
  page danger; combo right; combo right; combo enter; shot confirm-plain; combo enter; ok "confirm: without danger" "$(picked)" "wake open"
  page danger; combo right; "$S" combo "$box" enter 1200 >/dev/null; sleep 0.2; ok "a key that is held does not answer its own question" "$(picked)" ""; combo enter; ok "(which was asked)" "$(picked)" "off open"
  page danger; "$S" ptr "$box" move 950 400 >/dev/null; "$S" ptr "$box" move 960 402 >/dev/null; "$S" ptr "$box" click >/dev/null; sleep 0.3; ok "danger: a click asks" "$(picked)" ""; "$S" ptr "$box" move 962 402 >/dev/null; "$S" ptr "$box" click >/dev/null; sleep 0.3; ok "danger: the second one runs" "$(picked)" "off open"; "$S" ptr "$box" move 5 5 >/dev/null
  # Esc is one step back
  page danger; shot esc-before; combo right; combo enter; combo esc; ok "Esc takes a question back" "$(picked)$(state menu)" pages; combo enter; ok "Esc: which is then asked again" "$(picked)$(state menu)" pages; combo esc; combo esc; ok "Esc: the next one closes" "$(state menu)" ""
  page query; combo down; combo enter; combo esc; ok "Esc goes back a page, whatever is typed" "$(told back)" "q2 "; ok "Esc: and the window stays" "$(state menu)" pages; combo esc; ok "Esc: a back end that does not go back holds up nobody" "$(state menu)" ""
  page query; combo down; combo enter; "$S" combo "$box" esc 1500 >/dev/null; sleep 0.2; ok "Esc that is held is one step" "$(told back)$(state menu)" "q2 pages"; combo esc
  page text; combo esc; ok "Esc closes a page that was opened directly" "$(told back)$(state menu)" ""
  page direct; combo esc; ok "Esc: also one with rows" "$(told back)$(state menu)" ""; page direct; key -k BackSpace; combo enter; combo esc; ok "Esc: but it goes back if the user came to it from the page before" "$(told back)$(state menu)" "device ,device pages"; combo esc; ok "Esc: and closes there" "$(state menu)" ""
  page direct; key -k BackSpace; combo enter; in_box '$1 menu pages cards'; sleep 0.5; in_box '$1 menu pages direct'; sleep 0.5; combo esc; ok "Esc: nothing is left of the last time" "$(told back)$(state menu)" ""
  page keys; shot keys; combo alt+f; shot keys-asks; ok "keys: asks first" "$(picked)" ""; combo alt+d; ok "keys: another one runs at once" "$(picked)" "home off"
  page keys; combo alt+f; combo alt+f; ok "keys: the second time it runs" "$(picked)" "home forget"
  page leaves 1.6; shot leaves; page leaves; combo alt+f; shot leaves-asks; sleep 1.2; shot leaves-gone; ok "a question goes with its row" "$(same leaves leaves-gone)" 0; ok "(it was asked)" "$(same leaves-asks leaves-gone)" 1
  combo alt+f; ok "and is asked again for the next one" "$(picked)" ""; combo alt+f; ok "which then runs" "$(picked)" "home forget"
  page notes; shot notes; combo enter; shot note; sleep 2.6; shot note-over; ok "note: is there" "$(same notes note)" 1; ok "note: the menu becomes higher" "$(($(height note) > $(height notes)))" 1; ok "note: but the field stays where it is" "$(begins note)" "$(begins notes)"; ok "note: and goes by itself" "$(same notes note-over)" 0
  combo enter; key x; key -k BackSpace; shot note-key; ok "note: or with the next key" "$(same notes note-key)" 0
  page notes; combo down; combo down; shot notes-third; page notes; combo down; combo enter; shot error; combo down; combo enter; shot error-over; ok "error: is there" "$(same notes error)" 1; ok "error: the next try takes it away" "$(same notes-third error-over)" 0
  # However long a text is, the window has its width, which is that of the field
  width() { magick "$SHOTS/$1.png" -crop 2760x60+60+385 +repage -fuzz 5% -trim -format '%w' info:; }
  page middle; shot width; page longest; shot longest; ok "long texts do not widen the window" "$(width longest)" "$(width width)"; combo alt+m; shot longest-asks; ok "nor does a long question" "$(width longest-asks)" "$(width width)"; combo right; combo enter; shot longest-error; ok "nor a long error" "$(width longest-error)" "$(width width)"
  page folders; shot folders; combo down; combo down; combo down; combo down 0.5; shot folders-scrolled; combo enter; ok "tiles with two lines: four rows down" "$(picked)" "f17 open"
  page tiles; shot tiles-one; page "tiles two"; shot tiles-two; ok "tiles with two lines: as high as those with one" "$(height tiles-two)" "$(height tiles-one)"; ok "and as wide" "$(width tiles-two)" "$(width tiles-one)"
  page asks; shot asks; combo enter; sleep 0.3; shot asks-busy; for i in asks asks-busy; do magick "$SHOTS/$i.png" -crop 600x120+1045+350 +repage "$SHOTS/$i-text.png"; done; ok "busy: the text beside a picture stays where it is" "$(same asks-text asks-busy-text)" 0
}
rows() {
  plugins_ready
  page late 0.3; key hello; sleep 0.9; ok "input query: what was typed before is told" "$(told query)" "ask hello"
  page secret 0.3; key half; sleep 1.3; combo enter; ok "secret: half of one does not come back with its page" "$(told submit)" "password "
  page found 0.3; key doc; sleep 1; combo enter; ok "other always: a row that comes later is better" "$(picked)" "docs open doc"
  page goes; key doc; combo enter 0.8; combo enter; ok "other always: and one that was gone for a moment" "$(picked)" "docs open doc,docs open doc"
  page goes; key do; combo down; combo enter; combo enter; ok "other always: the text does not take the place of a row that goes" "$(picked)" "down open do,docs open do"
  page goes; key "~/"; combo up; combo up; combo enter; combo enter; ok "other always: nor of one that is removed" "$(picked)" "clips open ~/,down open ~/"
  page goes; key doc; combo down; combo enter; ok "other always: it is taken if the user has gone there" "$(picked)" "- path doc"
  page alone; sleep 0.4; shot leads-alone; page leads; shot leads; combo enter 0.6; shot led; ok "a page without rows after one with some: only the field is left" "$(height led)" "$(height leads-alone)"; ok "(which was higher)" "$(($(height leads) > $(height led)))" 1
  shut; in_box '$1 menu early'; sleep 0.5; ok "a registered view waits for the first rows" "$(in_box '$1 stats' | awk '{print ($4 >= 20)}')" 1; shot early; combo esc
  page search; key wmr; combo enter; ok "search title: letters of a title are no match" "$(picked)" ""; page order; key hall; combo enter; ok "sort none: nor is a row above the one that was meant" "$(picked)" "hall open hall"
  page cards; key bd; combo left; key e; combo enter; ok "left moves the cursor in a text" "$(picked)" "r3 open bed"
  page cards; key oo; combo right; combo left; combo enter; ok "left moves the selection back that right has moved" "$(picked)" "r3 open oo"
  page cards; combo right; combo right; combo left; combo enter; ok "left and right in an empty field" "$(picked)" "r2 open"
  page query; combo down; combo enter; "$S" combo "$box" backspace 1500 >/dev/null; sleep 0.2; ok "a held backspace does not leave the page" "$(told back)" ""; key -k BackSpace; ok "(which is empty)" "$(told back)" "q2 "
  page select 1.2; combo enter; ok "select: a row that comes later" "$(picked)" "third open"; combo enter; ok "select: again on the same page" "$(picked)" "third open,first open"
  page select 0; combo down 1; combo enter; ok "select: not if the user has moved" "$(picked)" "second open"
  page always; key doc; in_box '$1 menu pages cards'; sleep 0.5; ok "other arguments: the menu begins again" "$(state menu)" pages; combo enter; ok "other arguments: and nothing of the last one is left" "$(picked)" "r1 open"
  page cards; in_box 'PAGES_X=1 $1 menu pages cards'; sleep 0.5; ok "another variable: the menu begins again" "$(state menu)" pages; in_box 'PAGES_X=1 $1 menu pages cards'; sleep 0.3; ok "the same variable closes it" "$(state menu)" ""
  page cards; in_box '$1 menu pages cards'; sleep 0.3; ok "the same arguments close it" "$(state menu)" ""; page cards; in_box '$1 menu pages'; sleep 0.3; ok "and none do" "$(state menu)" ""
  bg 'printf "%s\n" one two | $1 pick --other "Use it" --json --icon link'; key on; shot pick-other; combo enter; ok "pick --json: a row" "$(out)" '{"id":"one"}'
  bg 'printf "%s\n" one two | $1 pick --other "Use it" --json'; key on; combo ctrl+enter; ok "pick --json: text" "$(out)" '{"text":"on"}'
  bg 'printf "%s\n" one two | $1 pick --other "Use it"'; key three; combo enter; ok "pick --other: text" "$(out)" three
  bg '{ sleep 1.2; echo one; } | $1 pick --other "Use it" --json'; key on; sleep 1; combo enter; ok "pick --json: a row that comes after the text" "$(out)" '{"id":"one"}'
  bg 'printf "%s\n" one two | $1 pick --multi --json'; combo enter; ok "pick --json --multi" "$(out)" '{"ids":["one"]}'
  in_box 'echo one | WAYLAND_SHELL_SOCKET=/tmp/none "$1" pick 2>/dev/null; echo $? >/tmp/sbx/code'; ok "pick: 2 if there is no shell" "$(code)" 2
  # Beside the menu, the pointer is over the windows below
  in_box "foot -F sh -c 'stty raw -echo; printf \"\\033[?1000h\"; dd bs=1 count=3 of=/tmp/sbx/click 2>/dev/null' >/dev/null 2>&1 &"; sleep 1; page cards
  "$S" ptr "$box" move 960 260 >/dev/null; "$S" ptr "$box" click >/dev/null; sleep 0.2; ok "a click on the menu stays there" "$(in_box 'cat /tmp/sbx/click | wc -c')" 0
  "$S" ptr "$box" move 60 900 >/dev/null; "$S" ptr "$box" click >/dev/null; sleep 0.3; ok "a click beside it does not" "$(in_box 'cat /tmp/sbx/click | wc -c')" 3; combo esc
}
launcher() {
  local run=$W/sandbox/run/$box today=$(($(date +%s) / 86400)); local used=$run/state/wayland-shell/launches.json; mkdir -p "${used%/*}"
  # Opens it, types what is given and says what has started, as soon as it has. A busy machine takes longer
  start() {
    in_box 'for i in {1..60}; do [ "$($1 get | jq -r .states.menu)" = null ] && break; sleep 0.05; done; rm -f /tmp/sbx/launched; $1 menu search'; sleep 0.6; [ -z "${1:-}" ] || key "$1"; [ -z "${2:-}" ] || shot "$2"
    # The history is a new file after each launch, and it is written after the program has started
    local i last; last=$(stat -c %i "$used" 2>/dev/null); combo enter 0.1
    in_box 'for i in {1..100}; do [ -s /tmp/sbx/launched ] && break; sleep 0.05; done; sleep 0.2; cat /tmp/sbx/launched'
    for i in {1..60}; do [ "$(stat -c %i "$used" 2>/dev/null)" = "$last" ] || break; sleep 0.05; done
  }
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
if declare -F "$part" >/dev/null; then "$part"; else
  # shellcheck disable=SC1090
  source "$W/test/$part.sh"; part
fi
exit $bad
