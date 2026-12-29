#!/usr/bin/env bash
# soak.sh NAME: private memory after 20, 80 and 140 openings, in turns with all menus
W=$(cd "$(dirname "$(readlink -f "$0")")/.." && pwd)
"$W/sandbox/sandbox.sh" exec "$1" -e "MENUS=${2:-search clipboard bluetooth emoji}" -- bash -c 'b=$1; p=$(pgrep -f wayland-shell-daemon | head -1); mem() { awk "/^Private/ {s+=\$2} END {printf \"%.1f MB\n\", s/1024}" /proc/$p/smaps_rollup; }
  echo "start: $(mem)"; for i in {1..140}; do m=(${MENUS:-search clipboard bluetooth emoji}); m=${m[i % ${#m[@]}]}; $b menu $m; sleep 0.13; $b menu $m >/dev/null 2>&1; sleep 0.2; case $i in 20 | 80 | 140) sleep 0.5; echo "$i openings: $(mem)";; esac; done' _ "$W/target/release/wayland-shell"
