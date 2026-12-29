#!/usr/bin/env bash
# isolated.sh [--bind PATH]… CMD…: runs tests that start programs or services where nothing of the user can be reached:
# an empty home, buses of its own (DBUS_SYSTEM_BUS_ADDRESS is a private one), no network but its own loopback, no
# compositor, tmux, agents or runtime directory. What tests need is compiled before, as there are no sources to fetch:
#   cargo test --workspace --no-run && test/isolated.sh cargo test --workspace --offline
set -euo pipefail
root=$(cd "$(dirname "$(readlink -f "$0")")/.." && pwd); binds=(--bind "$root" "$root")
while [ "${1:-}" = --bind ]; do p=$(readlink -f "$2"); binds+=(--bind "$p" "$p"); shift 2; done
[ $# -gt 0 ] || { sed -n '2,6s/^# //p' "$0"; exit 2; }
for tool in bwrap dbus-run-session; do command -v "$tool" >/dev/null || { echo "isolated: no $tool, run it in nix develop" >&2; exit 97; }; done
cargo=${CARGO_HOME:-$HOME/.cargo}; [ ! -d "$cargo" ] || binds+=(--ro-bind "$cargo" "$cargo")
dir=$root/target/isolated/$$; mkdir -p "$dir"/{home,config,cache,state,data,run}; chmod 700 "$dir/run"
trap 'rm -rf -- "${dir:?}"' EXIT
# Without the services that are installed: the bus would start them when somebody calls them
cat >"$dir/bus.conf" <<CONF
<!DOCTYPE busconfig PUBLIC "-//freedesktop//DTD D-Bus Bus Configuration 1.0//EN" "http://www.freedesktop.org/standards/dbus/1.0/busconfig.dtd">
<busconfig><type>session</type><listen>unix:tmpdir=/tmp</listen><auth>EXTERNAL</auth>
<policy context="default"><allow send_destination="*" eavesdrop="true"/><allow eavesdrop="true"/><allow own="*"/></policy></busconfig>
CONF
# Built from nothing. A new variable of the session does not get in
env=(HOME="$dir/home" USER=tester LOGNAME=tester SHELL=/bin/sh TERM="${TERM:-dumb}" LANG="${LANG:-C.UTF-8}" PATH="$root/test/fake-bin:$PATH" CARGO_HOME="$cargo"
  XDG_CONFIG_HOME="$dir/config" XDG_CACHE_HOME="$dir/cache" XDG_STATE_HOME="$dir/state" XDG_DATA_HOME="$dir/data" XDG_RUNTIME_DIR="$dir/run" ISOLATED=1)
# What compilers and libraries of the dev shell need
for v in LOCALE_ARCHIVE WAYLAND_SHELL_EMOJI PKG_CONFIG_PATH NIX_LDFLAGS NIX_CFLAGS_COMPILE NIX_CC NIX_BINTOOLS XDG_DATA_DIRS GDK_PIXBUF_MODULE_FILE FONTCONFIG_FILE RUST_BACKTRACE; do
  [ -z "${!v:-}" ] || env+=("$v=${!v}")
done
while IFS='=' read -r v _; do case $v in NIX_*_WRAPPER_TARGET_*) env+=("$v=${!v}") ;; esac; done < <(env)
# shellcheck disable=SC2016
bwrap --ro-bind / / --dev /dev --proc /proc --tmpfs /tmp --tmpfs "/run/user/$(id -u)" --tmpfs /run/dbus --tmpfs "$HOME" "${binds[@]}" \
  --unshare-user --unshare-pid --unshare-ipc --unshare-uts --unshare-net --hostname isolated --die-with-parent --new-session --chdir "$PWD" \
  env -i "${env[@]}" dbus-run-session --config-file="$dir/bus.conf" -- sh -c 'export DBUS_SYSTEM_BUS_ADDRESS=$DBUS_SESSION_BUS_ADDRESS
    case $DBUS_SESSION_BUS_ADDRESS in *"/run/user/"* | *"/run/dbus/"* | "") echo "isolated: that is not a private bus" >&2; exit 97 ;; esac
    exec "$@"' isolated "$@"
