#!/usr/bin/env bash
# Fresh invisible sandbox with the current build: restart.sh NAME
cd "$(dirname "$(readlink -f "$0")")/.." || exit; export NAME=$1 HEADLESS=1 PASTE='wtype "$(wl-paste -n)"'
test/try.sh stop >/dev/null 2>&1; test/try.sh >/dev/null || exit
for _ in {1..100}; do sandbox/sandbox.sh exec "$1" -- "$PWD/target/release/wayland-shell" get >/dev/null 2>&1 && break; sleep 0.05; done; sleep 0.7
