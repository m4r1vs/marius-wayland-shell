#!/usr/bin/env bash
# Runs inside the namespaces as the first process of an instance: private bus, then an
# invisible host compositor (labwc), then Hyprland as its only client.
# Hyprland 0.57 cannot start on the headless backend alone: aquamarine takes its allocator
# from a DRM or Wayland backend. The host needs xdg_wm_base 6 (labwc has it, cage and sway stop at 5).
set -u
if [ "${1:-}" = hyprland ]; then
  unset DISPLAY
  # Child of labwc: host socket for the compositor only, everything else in our own dir
  export WAYLAND_DISPLAY="$XDG_RUNTIME_DIR/$WAYLAND_DISPLAY" XDG_RUNTIME_DIR=/tmp/sbx
  exec "$SBX_HYPRLAND" --config "$XDG_CONFIG_HOME/hypr/hyprland.lua" >/tmp/sbx/log/hyprland.log 2>&1
fi
dbus() { dbus-daemon --config-file="$SBX_DIR/dbus.conf" --nofork --nopidfile >/tmp/sbx/log/dbus.log 2>&1; }
if [ -n "${WAYLAND_SOCKET:-}" ]; then
  # start --window: no host of our own, the connection of the caller goes to Hyprland alone
  fd=$WAYLAND_SOCKET
  (unset WAYLAND_SOCKET; exec {fd}>&-; dbus) &
  "$SBX_HYPRLAND" --config "$XDG_CONFIG_HOME/hypr/hyprland.lua" >/tmp/sbx/log/hyprland.log 2>&1
  exit
fi
dbus &
mkdir -p /tmp/sbx/host
export XDG_RUNTIME_DIR=/tmp/sbx/host
export WLR_BACKENDS=headless WLR_LIBINPUT_NO_DEVICES=1 WLR_RENDERER=gles2
labwc -C "$SBX_DIR/host-config" -S "$SBX_DIR/inner.sh hyprland" >/tmp/sbx/log/host.log 2>&1
echo "host compositor exited with $?" >>/tmp/sbx/log/host.log
