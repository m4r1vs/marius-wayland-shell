#!/usr/bin/env bash
# Try the shell by hand: try.sh [stop]. A window opens with a Hyprland of its own; click into it, then
# F5 launcher, F6 clipboard, F7 Bluetooth, F9 emoji. The clipboard and the devices are made up.
# MOTION=expressive has more bounce, MODE=dark is dark, NAME is the name of the sandbox,
# and HEADLESS=1 does the same without a window, for the tests
set -euo pipefail
W=$(cd "$(dirname "$(readlink -f "$0")")/.." && pwd); S=$W/sandbox/sandbox.sh; name=${NAME:-try}
[ "${1:-}" != stop ] || exec "$S" stop "$name"
[ -n "${WAYLAND_SHELL_EMOJI:-}" ] || exec nix develop "$W" -c "$0" "$@"
B=$W/target/release
[ -n "${HEADLESS:-}" ] || (cd "$W" && cargo build --release)
args=(--size 2880x1800 --scale 1.5 --hz 120); [ -n "${HEADLESS:-}" ] || args+=(--window)
"$S" start "$name" "${args[@]}"
conf=$W/sandbox/run/$name/config; mkdir -p "$conf/gtk-4.0" "$conf/wayland-shell"
[ "${MODE:-}" = dark ] && scheme=dark || scheme=light
printf '[Settings]\ngtk-icon-theme-name=Papirus\ngtk-interface-color-scheme=%s\n' "$scheme" >"$conf/gtk-4.0/settings.ini"
jq -n --arg bluetooth "$B/menu-bluetooth-demo" --arg env "$W/test/env.sh" '{
  bluetooth: {run: [$bluetooth], view: {id: "main", placeholder: "Device or Action…", icon: {name: "bluetooth"}, busy: true, columns: 2}},
  env: {run: [$env], env: ["SHELL_TEST_*"]},
  broken: {run: ["/does/not/exist"]}
}' >"$conf/wayland-shell/menus.json"
mkdir -p "$W/sandbox/run/$name/data/applications"
printf '[Desktop Entry]\nType=Application\nName=Zzz Environment\nExec=sh -c "env >/tmp/sbx/launched"\n' >"$W/sandbox/run/$name/data/applications/zzz.desktop"
# Three that a search for qqtool finds: as the whole title, at its start and at the start of a word
for app in "Qqtool" "Qqtool Writer" "Paint Qqtool"; do
  id=${app,,}; printf '[Desktop Entry]\nType=Application\nName=%s\nExec=sh -c "echo %s >/tmp/sbx/launched"\n' "$app" "$app" >"$W/sandbox/run/$name/data/applications/${id// /-}.desktop"
done
env=(-e CLIPHIST_DB_PATH=/tmp/clip.db -e "WAYLAND_SHELL_PASTE=${PASTE:-wtype -M ctrl v -m ctrl}" -e "WAYLAND_SHELL_MOTION=${MOTION:-standard}"
  -e "WAYLAND_SHELL_FONT=${FONT:-\"SFProDisplay Nerd Font\", sans-serif}")
"$S" exec "$name" "${env[@]}" -- "$W/${CLIP:-test/clip.sh}"
"$S" spawn "$name" "${env[@]}" -- "$B/wayland-shell" daemon
for bind in "F5 search" "F6 clipboard" "F7 bluetooth" "F9 emoji"; do
  printf 'hl.bind("%s", hl.dsp.exec_cmd("%s menu %s"))\n' "${bind% *}" "$B/wayland-shell" "${bind#* }"
done >>"$conf/hypr/hyprland.lua"
echo "End with: $0 stop"
