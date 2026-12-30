#!/usr/bin/env bash
# Try the shell by hand: try.sh [--settings FILE] [stop]. A window opens with a Hyprland of its own; click into it, then
# F5 launcher, F6 clipboard, F7 devices, F9 emoji. The clipboard and the devices are made up. FILE is a settings.json
# for the built in menus. Without one all programs in it are fakes that only write down that they were called.
# Its system bus is the private one of the sandbox, so BlueZ and others are not there, unless a test plays them.
# MOTION=expressive has more bounce, MODE=dark is dark, NAME is the name of the sandbox,
# and HEADLESS=1 does the same without a window, for the tests
set -euo pipefail
W=$(cd "$(dirname "$(readlink -f "$0")")/.." && pwd); S=$W/sandbox/sandbox.sh; name=${NAME:-try}
settings=; if [ "${1:-}" = --settings ]; then settings=$(readlink -f "$2"); shift 2; fi
[ "${1:-}" != stop ] || exec "$S" stop "$name"
[ -n "${WAYLAND_SHELL_EMOJI:-}" ] || exec nix develop "$W" -c "$0" ${settings:+--settings "$settings"} "$@"
B=$W/target/release
[ -n "${HEADLESS:-}" ] || (cd "$W" && cargo build --release)
args=(--size 2880x1800 --scale 1.5 --hz 120 --no-net); [ -n "${HEADLESS:-}" ] || args+=(--window)
"$S" start "$name" "${args[@]}"
conf=$W/sandbox/run/$name/config; mkdir -p "$conf/gtk-4.0" "$conf/wayland-shell"
[ "${MODE:-}" = dark ] && scheme=dark || scheme=light
printf '[Settings]\ngtk-icon-theme-name=Papirus\ngtk-interface-color-scheme=%s\n' "$scheme" >"$conf/gtk-4.0/settings.ini"
# Not `bluetooth`, or it would replace the real one
jq -n --arg devices "$B/menu-bluetooth-demo" --arg pages "$B/menu-pages-demo" --arg env "$W/test/env.sh" '{
  devices: {run: [$devices], view: {id: "main", placeholder: "Device or Action…", icon: {name: "bluetooth"}, busy: true, columns: 2}},
  pages: {run: [$pages], env: ["PAGES_*"]},
  early: {run: [$pages, "early"], view: {id: "main", placeholder: "Note…"}},
  env: {run: [$env], env: ["SHELL_TEST_*"]},
  broken: {run: ["/does/not/exist"]}
}' >"$conf/wayland-shell/menus.json"
if [ -n "$settings" ]; then cp "$settings" "$conf/wayland-shell/settings.json"; else
  jq -n --arg fake "$W/test/fake-bin/record" '{
    power: ([("lock", "suspend", "hibernate", "shutdown", "reboot", "firmware") | {key: ., value: [$fake, .]}] | from_entries),
    ssh: {terminal: [$fake, "terminal", "{host}"]}
  }' >"$conf/wayland-shell/settings.json"
fi
mkdir -p "$W/sandbox/run/$name/data/applications"
printf '[Desktop Entry]\nType=Application\nName=Zzz Environment\nExec=sh -c "env >/tmp/sbx/launched"\n' >"$W/sandbox/run/$name/data/applications/zzz.desktop"
# Three that a search for qqtool finds: as the whole title, at its start and at the start of a word
for app in "Qqtool" "Qqtool Writer" "Paint Qqtool"; do
  id=${app,,}; printf '[Desktop Entry]\nType=Application\nName=%s\nExec=sh -c "echo %s >/tmp/sbx/launched"\n' "$app" "$app" >"$W/sandbox/run/$name/data/applications/${id// /-}.desktop"
done
env=(-e DBUS_SYSTEM_BUS_ADDRESS=unix:path=/tmp/sbx/bus -e CLIPHIST_DB_PATH=/tmp/clip.db -e "WAYLAND_SHELL_PASTE=${PASTE:-wtype -M ctrl v -m ctrl}" -e "WAYLAND_SHELL_MOTION=${MOTION:-standard}"
  -e "WAYLAND_SHELL_FONT=${FONT:-\"SFProDisplay Nerd Font\", sans-serif}")
"$S" exec "$name" "${env[@]}" -- "$W/${CLIP:-test/clip.sh}"
"$S" spawn "$name" "${env[@]}" -- "$B/wayland-shell" daemon
for bind in "F5 search" "F6 clipboard" "F7 devices" "F9 emoji"; do
  printf 'hl.bind("%s", hl.dsp.exec_cmd("%s menu %s"))\n' "${bind% *}" "$B/wayland-shell" "${bind#* }"
done >>"$conf/hypr/hyprland.lua"
echo "End with: $0 stop"
