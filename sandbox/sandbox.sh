#!/usr/bin/env bash
# Hyprland instances of their own to try and test the shell in. They cannot reach the session they run in
set -euo pipefail

SBX_DIR=$(cd "$(dirname "$(readlink -f "$0")")" && pwd)
ROOT=$(dirname "$SBX_DIR")
RUN=$SBX_DIR/run
TOOLS=$SBX_DIR/.tools
UID_=$(id -u)
LIVE_RT=/run/user/$UID_

die() { echo "sandbox: $*" >&2; exit 1; }

usage() {
  cat <<'USAGE'
sandbox.sh start <name> [--size WxH] [--scale S] [--hz N] [--no-anim] [--wallpaper FILE]
                        [--ro PATH]... [--rw PATH]... [--system-bus] [--audio] [--no-net] [--window]
                        --window: visible in a window of the live session, to try it by hand
           exec  <name> [-e K=V]... -- cmd...    run in the foreground, exit code is passed on
           spawn <name> [-e K=V]... -- cmd...    run in the background, prints pid (in the sandbox) and log
           kill  <name> <pid>                    stop something that spawn started
           ctl   <name> args...                  hyprctl of the sandbox
           shot  <name> <file.png> [grim args]   screenshot of the sandbox output
           key   <name> <wtype args>             text and keys for the focused client: key a "hello" -k Return
           combo <name> SUPER+SHIFT+d [MS]       physical key press, also triggers binds of Hyprland; MS keeps it down
           ptr   <name> move X Y [MS] | click [left|right|middle] [COUNT] | down BTN | up BTN | scroll DY [DX]
                                                 logical pixels; MS moves smoothly, DY in wheel notches
           ttff  <name> [-n RUNS] [--ns REGEX] -- cmd...   ms from spawn to the mapped layer surface
           log   <name> [hyprland|host|dbus|stubs]
           diff  <a.png> <b.png> [max percent] [diff.png]
           status <name> | list | stop <name> | stop-all
USAGE
  exit "${1:-2}"
}

ensure_tools() {
  mkdir -p "$TOOLS"
  [ -e "$TOOLS/.done2" ] && return
  exec 8>"$TOOLS/.lock"; flock 8
  if [ ! -e "$TOOLS/.done2" ]; then
    local p; local -a refs=()
    for p in bubblewrap grim wtype wayland-utils libnotify wl-clipboard jq \
      util-linux python3 swaybg xdg-dbus-proxy imagemagick; do refs+=("nixpkgs#$p"); done
    nix build --inputs-from "$ROOT" --max-jobs 2 --cores 8 -o "$TOOLS/r" "${refs[@]}" >&2
    nix build --max-jobs 2 --cores 8 -o "$TOOLS/r-labwc" --file "$SBX_DIR/labwc.nix" \
      --arg pkgs "import $(nix eval --raw --inputs-from "$ROOT" nixpkgs#path) {}" >&2
    touch "$TOOLS/.done2"
  fi
  exec 8>&-
}

tools_path() {
  local r p=
  for r in "$TOOLS"/r*; do [ -d "$r/bin" ] && p=$p${p:+:}$r/bin; done
  # The own build comes before anything else with that name
  p=$TOOLS/r-labwc/bin:$p
  echo "$p"
}

valid_name() { [[ ${1:-} =~ ^[a-z0-9][a-z0-9_-]{0,31}$ ]] || die "bad or missing name '${1:-}' (a-z, 0-9, - and _)"; }

starttime() { sed 's/^.*) //' "/proc/$1/stat" 2>/dev/null | cut -d' ' -f20; }

# The pid only counts with the start time that was recorded for it, pids get reused
alive() {
  local pid st
  [ -r "$RUN/$1/meta/pid" ] || return 1
  read -r pid st <"$RUN/$1/meta/pid"
  [ -n "$pid" ] && [ "$(starttime "$pid")" = "$st" ]
}
need() { valid_name "$1"; alive "$1" || die "'$1' is not running"; }
pid_of() { cut -d' ' -f1 "$RUN/$1/meta/pid"; }

# Everything a client gets. Built from nothing instead of removing variables from the live
# environment, so no live WAYLAND_DISPLAY, DISPLAY, signature, bus, seat or token gets in
sandbox_env() {
  local n=$1 v
  ENVV=(
    "HOME=$HOME" "USER=$(id -un)" "LOGNAME=$(id -un)" "SHELL=/bin/sh" "TERM=${TERM:-dumb}"
    "PATH=$SBX_DIR/stubs:$(tools_path):$PATH"
    XDG_RUNTIME_DIR=/tmp/sbx XDG_SESSION_TYPE=wayland XDG_CURRENT_DESKTOP=Hyprland
    "XDG_CONFIG_HOME=$RUN/$n/config" "XDG_STATE_HOME=$RUN/$n/state"
    "XDG_CACHE_HOME=$RUN/$n/cache" "XDG_DATA_HOME=$RUN/$n/data"
    "XDG_DATA_DIRS=$HOME/.local/share:${XDG_DATA_DIRS:-/run/current-system/sw/share}"
    "XDG_CONFIG_DIRS=${XDG_CONFIG_DIRS:-/etc/xdg}"
    DBUS_SESSION_BUS_ADDRESS=unix:path=/tmp/sbx/bus
    HYPRLAND_NO_SD_VARS=1 HYPRLAND_NO_SD_TARGET=1 HYPRLAND_NO_SD_NOTIFY=1
    LIBSEAT_BACKEND=seatd SEATD_SOCK=/tmp/sbx/no-seat
    QT_QPA_PLATFORM=wayland GDK_BACKEND=wayland QT_WAYLAND_DISABLE_WINDOWDECORATION=1
    "SBX_DIR=$SBX_DIR" "SBX_NAME=$n"
  )
  for v in LANG LC_ALL LC_TIME LOCALE_ARCHIVE TZ TZDIR XCURSOR_THEME XCURSOR_SIZE XCURSOR_PATH \
    HYPRCURSOR_THEME HYPRCURSOR_SIZE NIX_PATH NIX_SSL_CERT_FILE SSL_CERT_FILE GTK_PATH \
    GDK_PIXBUF_MODULE_FILE GIO_EXTRA_MODULES QT_PLUGIN_PATH QML2_IMPORT_PATH FONTCONFIG_FILE; do
    if [ -n "${!v:-}" ]; then ENVV+=("$v=${!v}"); fi
  done
}

# Refuses if anything of the live session is reachable; runs inside, right before the command
# shellcheck disable=SC2016
PREFLIGHT='
fail() { echo "sandbox: refusing to run, $1" >&2; exit 97; }
[ "$XDG_RUNTIME_DIR" = /tmp/sbx ] || fail "XDG_RUNTIME_DIR is not the one of the sandbox"
[ -z "${DISPLAY:-}" ] || fail "DISPLAY is set"
[ "$DBUS_SESSION_BUS_ADDRESS" = unix:path=/tmp/sbx/bus ] || fail "wrong session bus"
[ -S /tmp/sbx/bus ] || fail "no private session bus"
[ -S "/tmp/sbx/$WAYLAND_DISPLAY" ] || fail "no compositor socket"
for s in $SBX_LIVE; do
  [ ! -e "$s" ] || fail "$s of the live session is visible"
  [ "$(basename "$s")" != "$HYPRLAND_INSTANCE_SIGNATURE" ] || fail "that is the live instance"
done
unset SBX_LIVE
cd "$SBX_CWD" 2>/dev/null || cd "$SBX_DIR/run/$SBX_NAME"
exec "$@"'

live_paths() {
  local p
  for p in "$LIVE_RT"/wayland-* "$LIVE_RT"/hypr/* "$LIVE_RT/bus"; do [ -e "$p" ] && echo "$p"; done
  return 0
}

# in_sandbox <name> <preflight 0|1> [K=V...] -- cmd...
in_sandbox() {
  local n=$1 pre=$2; shift 2
  local -a extra=()
  while [ "$1" != -- ]; do extra+=("$1"); shift; done; shift
  sandbox_env "$n"
  local -a ns=("$NSENTER" -t "$(pid_of "$n")" -U --preserve-credentials -m -p -i -u)
  # The network is shared with the host unless --no-net was given
  [ ! -e "$RUN/$n/meta/no-net" ] || ns+=(-n)
  if [ "$pre" = 1 ]; then
    local way sig; read -r way sig <"$RUN/$n/meta/wl"
    "${ns[@]}" env -i "${ENVV[@]}" "WAYLAND_DISPLAY=$way" "HYPRLAND_INSTANCE_SIGNATURE=$sig" \
      "SBX_LIVE=$(live_paths | tr '\n' ' ')" "SBX_CWD=$PWD" "${extra[@]}" \
      /bin/sh -c "$PREFLIGHT" sbx "$@" 8>&- 9>&-
  else
    "${ns[@]}" env -i "${ENVV[@]}" "${extra[@]}" "$@" 8>&- 9>&-
  fi
}

cmd_start() {
  valid_name "${1:-}"; local n=$1; shift
  local size=1920x1200 scale=1 hz=60 anim=true wall='' sysbus=0 audio=0 net=1 output=SBX-1 window=0
  local -a ro=() rw=()
  while [ $# -gt 0 ]; do case $1 in
    --size) size=$2; shift 2 ;; --scale) scale=$2; shift 2 ;; --hz) hz=$2; shift 2 ;;
    --output) output=$2; shift 2 ;; --no-anim) anim=false; shift ;;
    --wallpaper) wall=$(readlink -f "$2"); shift 2 ;;
    --ro) ro+=("$(readlink -f "$2")"); shift 2 ;; --rw) rw+=("$(readlink -f "$2")"); shift 2 ;;
    --system-bus) sysbus=1; shift ;; --audio) audio=1; shift ;; --no-net) net=0; shift ;; --window) window=1; output=WAYLAND-1; shift ;;
    *) die "unknown option $1" ;;
  esac; done
  [[ $size =~ ^[0-9]+x[0-9]+$ ]] || die "--size WxH"
  [[ $scale =~ ^[0-9.]+$ && $hz =~ ^[0-9.]+$ ]] || die "--scale and --hz take numbers"
  [[ $output =~ ^[A-Za-z0-9-]+$ ]] || die "bad --output"
  [ -z "$wall" ] || [ -r "$wall" ] || die "cannot read the wallpaper"

  local d=$RUN/$n; mkdir -p "$d"
  exec 9>"$d/.lock"; flock -n 9 || die "'$n' is being started or stopped by somebody else"
  ! alive "$n" || die "'$n' is already running (stop it first)"
  # Sockets and logs of an earlier run; config, state, cache and data stay
  rm -rf -- "${d:?}/rt" "${d:?}/meta"
  mkdir -p "$d/rt/log" "$d/meta" "$d/config/hypr" "$d/state" "$d/cache" "$d/data"; chmod 700 "$d/rt"
  if [ ! -e "$d/config/hypr/hyprland.lua.keep" ]; then
    sed "s/@OUTPUT@/$output/; s/@SIZE@/$size/; s/@HZ@/$hz/; s/@SCALE@/$scale/; s/@ANIMATIONS@/$anim/" \
      "$SBX_DIR/hyprland.lua.in" >"$d/config/hypr/hyprland.lua"
    if [ "$window" = 1 ]; then sed -i '/output = "WAYLAND-1", disabled/d' "$d/config/hypr/hyprland.lua"; fi
  fi

  local hypr=${SBX_HYPRLAND:-$(readlink -f "$(command -v Hyprland)")} p
  sandbox_env "$n"
  # Home is an empty tmpfs with only what a shell needs to look right. The user runtime dir,
  # the system bus, logind, input devices and the DRM card node are not there at all.
  local -a b=(
    --unshare-user --unshare-pid --unshare-ipc --unshare-uts --hostname "sbx-$n"
    --ro-bind / / --dev /dev --proc /proc --tmpfs /tmp --tmpfs /run --tmpfs "$HOME"
  )
  for p in /dev/dri/renderD* /dev/nvidia*; do [ -c "$p" ] && b+=(--dev-bind "$p" "$p"); done
  for p in current-system booted-system opengl-driver opengl-driver-32 nscd udev systemd/resolve; do
    [ -e "/run/$p" ] && b+=(--ro-bind "/run/$p" "/run/$p")
  done
  for p in .theme .icons .nix-profile .local/state/nix .local/share/applications .local/share/icons \
    .local/share/fonts .config/gtk-3.0 .config/gtk-4.0 \
    .config/fontconfig; do
    [ -e "$HOME/$p" ] && b+=(--ro-bind "$HOME/$p" "$HOME/$p")
  done
  b+=(--bind "$ROOT" "$ROOT" --bind "$d/rt" /tmp/sbx)
  for p in "${ro[@]}" ${wall:+"$wall"}; do b+=(--ro-bind "$p" "$p"); done
  for p in "${rw[@]}"; do
    case $LIVE_RT/ in "${p%/}"/*) die "--rw $p would expose the live session" ;; esac
    b+=(--bind "$p" "$p")
  done
  if [ "$net" = 0 ]; then b+=(--unshare-net); touch "$d/meta/no-net"; fi
  if [ "$audio" = 1 ]; then
    [ -S "$LIVE_RT/pipewire-0" ] && b+=(--bind "$LIVE_RT/pipewire-0" /tmp/sbx/pipewire-0)
    [ -S "$LIVE_RT/pulse/native" ] && b+=(--bind "$LIVE_RT/pulse/native" /tmp/sbx/pulse/native)
  fi
  if [ "$sysbus" = 1 ]; then start_system_bus_proxy "$n"; b+=(--bind "$d/meta/sysbus" /run/dbus/system_bus_socket); fi

  # With --window the compositor (and nothing else) gets an open connection to the live one.
  # It is a file descriptor, so that no socket of the live session shows up in the sandbox
  local -a connect=()
  if [ "$window" = 1 ]; then
    local host=${SBX_HOST_WAYLAND:-$LIVE_RT/${WAYLAND_DISPLAY:-wayland-1}}
    [ -S "$host" ] || die "no compositor at $host"
    connect=("$(tool python3)" -I "$SBX_DIR/connect.py" "$host")
  fi
  setsid env -i "${ENVV[@]}" "SBX_HYPRLAND=$hypr" "${connect[@]}" \
    "$BWRAP" "${b[@]}" --chdir "$d" --info-fd 7 -- "$SBX_DIR/inner.sh" \
    7>"$d/meta/info.json" 8>&- 9>&- </dev/null >"$d/meta/bwrap.log" 2>&1 &
  local i pid=
  for ((i = 0; i < 100; i++)); do
    pid=$("$JQ" -r '."child-pid" // empty' "$d/meta/info.json" 2>/dev/null || true)
    [ -n "$pid" ] && break; sleep 0.05
  done
  [ -n "$pid" ] || { cat "$d/meta/bwrap.log" >&2; die "bwrap did not start"; }
  echo "$pid $(starttime "$pid")" >"$d/meta/pid"

  # The first answer on the socket means that Hyprland runs
  local sig='' way='' ok=0
  for ((i = 0; i < 200; i++)); do
    alive "$n" || break
    sig=$(command ls "$d/rt/hypr" 2>/dev/null | head -1 || true)
    way=$(cd "$d/rt" && command ls -d wayland-? 2>/dev/null | head -1 || true)
    if [ -n "$sig" ] && [ -n "$way" ]; then
      echo "$way $sig" >"$d/meta/wl"
      if in_sandbox "$n" 1 -- hyprctl -j version >/dev/null 2>"$d/meta/ready.err"; then ok=1; break; fi
    fi
    sleep 0.05
  done
  if [ "$ok" = 0 ]; then
    tail -n 25 "$d/rt/log/host.log" "$d/rt/log/hyprland.log" "$d/meta/ready.err" >&2 || true
    exec 9>&-; cmd_stop "$n" >&2 || true
    die "Hyprland did not come up"
  fi
  [ "$window" = 1 ] || in_sandbox "$n" 1 -- hyprctl output create headless "$output" >/dev/null
  for ((i = 0; i < 60; i++)); do
    [ "$(in_sandbox "$n" 1 -- hyprctl -j monitors | "$JQ" -r '[.[].name]|join(",")')" = "$output" ] && break
    sleep 0.05
  done
  echo "$output" >"$d/meta/output"
  local logical; logical=$(in_sandbox "$n" 1 -- hyprctl -j monitors | "$JQ" -r '.[0]|"\(.width/.scale)x\(.height/.scale)"')
  cmd_spawn "$n" -- python3 -I "$SBX_DIR/inputd.py" serve "$logical" >/dev/null 2>&1
  for ((i = 0; i < 60; i++)); do [ -S "$d/rt/input.sock" ] && break; sleep 0.05; done
  [ -S "$d/rt/input.sock" ] || echo "sandbox: no virtual input, see $d/rt/log/python3.*.log" >&2
  if [ -n "$wall" ]; then cmd_spawn "$n" -- swaybg -m fill -i "$wall" >/dev/null 2>&1; fi
  if [ "$window" = 0 ] && grep -aq ' @/tmp/.X11-unix/X.*$' /proc/net/unix &&
    in_sandbox "$n" 0 -- /bin/sh -c 'ls /tmp/.X*-lock' >/dev/null 2>&1; then
    exec 9>&-; cmd_stop "$n" >&2; die "an X server runs in the sandbox, live X clients could reach it"
  fi
  local err; err=$(in_sandbox "$n" 1 -- hyprctl configerrors)
  [[ -z ${err//[[:space:]]/} || $err == *"no errors"* ]] || echo "config errors: $err" >&2
  exec 9>&-
  echo "started $n: $(in_sandbox "$n" 1 -- hyprctl -j monitors | "$JQ" -rc '.[]|"\(.name) \(.width)x\(.height)@\(.refreshRate) scale \(.scale)"') signature $sig"
}

# Read-only view of the services that bars show; nothing here can suspend the machine,
# change networks or connect devices
start_system_bus_proxy() {
  local n=$1 s; local -a r=()
  for s in org.freedesktop.UPower org.freedesktop.UPower.PowerProfiles net.hadess.PowerProfiles \
    org.freedesktop.NetworkManager org.bluez org.freedesktop.login1; do
    r+=("--see=$s" "--call=$s=org.freedesktop.DBus.Properties.Get@/*" "--call=$s=org.freedesktop.DBus.Properties.GetAll@/*"
      "--call=$s=org.freedesktop.DBus.Introspectable.*@/*" "--call=$s=org.freedesktop.DBus.ObjectManager.GetManagedObjects@/*"
      "--call=$s=org.freedesktop.UPower.EnumerateDevices@/*" "--call=$s=org.freedesktop.UPower.GetDisplayDevice@/*"
      "--broadcast=$s=*@/*")
  done
  setsid "$TOOLS_PROXY" unix:path=/run/dbus/system_bus_socket "$RUN/$n/meta/sysbus" --filter "${r[@]}" \
    9>&- </dev/null >"$RUN/$n/meta/proxy.log" 2>&1 &
  echo "$! $(starttime $!)" >"$RUN/$n/meta/proxy.pid"
  for s in {1..40}; do [ -S "$RUN/$n/meta/sysbus" ] && return; sleep 0.05; done
  die "system bus proxy did not start"
}

split_env() { # fills EXTRA and REST
  EXTRA=(); while [ "${1:-}" = -e ]; do EXTRA+=("$2"); shift 2; done
  [ "${1:-}" = -- ] && shift
  [ $# -gt 0 ] || die "no command given"
  REST=("$@")
}
cmd_exec() { need "${1:-}"; local n=$1; shift; split_env "$@"; in_sandbox "$n" 1 "${EXTRA[@]}" -- "${REST[@]}"; }
cmd_spawn() {
  need "${1:-}"; local n=$1; shift; split_env "$@"
  local l; l=/tmp/sbx/log/$(basename "${REST[0]}").$(date +%H%M%S%N | cut -c1-9).log
  # shellcheck disable=SC2016
  in_sandbox "$n" 1 "${EXTRA[@]}" -- /bin/sh -c \
    'l=$1; shift; setsid "$@" >"$l" 2>&1 </dev/null & echo "$!"' sbx "$l" "${REST[@]}"
  echo "log: $RUN/$n/rt/log/$(basename "$l")" >&2
}
cmd_kill() { need "${1:-}"; [[ ${2:-} =~ ^[0-9]+$ && $2 -gt 2 ]] || die "pid as printed by spawn"; in_sandbox "$1" 0 -- /bin/sh -c "kill $2"; }
cmd_ctl() { need "${1:-}"; local n=$1; shift; in_sandbox "$n" 1 -- hyprctl "$@"; }
cmd_shot() {
  need "${1:-}"; [ -n "${2:-}" ] || usage; local n=$1 f=$2; shift 2
  in_sandbox "$n" 1 -- grim -o "$(cat "$RUN/$n/meta/output")" "$@" - >"$f"
}
cmd_key() { need "${1:-}"; local n=$1; shift; in_sandbox "$n" 1 -- wtype -s "${SBX_KEY_DELAY:-80}" "$@" -s 40; }
cmd_combo() { need "${1:-}"; [ -n "${2:-}" ] || usage; in_sandbox "$1" 1 -- python3 -I "$SBX_DIR/inputd.py" combo "${@:2}"; }
cmd_ptr() {
  need "${1:-}"; local n=$1 a=${2:-}; shift 2 || usage
  case $a in
    click | down | up) [ $# -gt 0 ] || set -- left ;;
    move | scroll) [ $# -gt 0 ] || usage ;;
    *) usage ;;
  esac
  in_sandbox "$n" 1 -- python3 -I "$SBX_DIR/inputd.py" "$a" "$@"
}
cmd_ttff() { need "${1:-}"; local n=$1; shift; in_sandbox "$n" 1 -- python3 -I "$SBX_DIR/ttff.py" "$@"; }
cmd_log() { valid_name "${1:-}"; cat "$RUN/$1/rt/log/${2:-hyprland}.log"; }
cmd_status() {
  need "${1:-}"; read -r way sig <"$RUN/$1/meta/wl"
  echo "$1 pid $(pid_of "$1") $way $sig"
  in_sandbox "$1" 1 -- hyprctl -j layers | "$JQ" -c '[.[].levels[][]|{namespace,x,y,w,h}]'
}
# Share of the pixels that differ visibly; exit code 1 above the limit (percent, default 0.1)
cmd_diff() {
  [ $# -ge 2 ] || usage
  [ "$("$MAGICK" identify -format '%wx%h' "$1")" = "$("$MAGICK" identify -format '%wx%h' "$2")" ] || die "different sizes"
  local d; d=$("$MAGICK" "$1" "$2" -alpha off -compose difference -composite -separate \
    -evaluate-sequence max -threshold 3% ${4:+-write "$4"} -format '%[fx:mean*100]' info:)
  awk -v d="$d" -v m="${3:-0.1}" 'BEGIN { printf "%.4f %% differ\n", d; exit d > m }'
}
cmd_list() { local d n; for d in "$RUN"/*/config/; do d=$(dirname "$d"); n=$(basename "$d"); if alive "$n"; then echo "$n running (pid $(pid_of "$n"))"; elif [ "$n" != "*" ]; then echo "$n stopped"; fi; done; }

cmd_stop() {
  valid_name "${1:-}"; local n=$1 pid i pp st
  exec 9>"$RUN/$n/.lock" || die "no instance '$n'"; flock -w 20 9 || die "'$n' is locked"
  if alive "$n"; then
    pid=$(pid_of "$n")
    # SIGTERM lets Hyprland quit properly. Then the first process of the pid namespace goes,
    # and the kernel ends everything else in there with it, whatever clients are left.
    # shellcheck disable=SC2016
    in_sandbox "$n" 0 -- /bin/sh -c 'for l in /tmp/sbx/hypr/*/hyprland.lock; do
      read -r p <"$l" && kill "$p"; i=0
      while [ $i -lt 40 ] && kill -0 "$p" 2>/dev/null; do sleep 0.05; i=$((i + 1)); done
    done' 2>/dev/null || true
    if alive "$n"; then kill -KILL "$pid"; fi
    for ((i = 0; i < 40; i++)); do alive "$n" || break; sleep 0.05; done
    alive "$n" && die "could not stop $n (pid $pid)"
    echo "stopped $n"
  else echo "$n was not running"; fi
  if [ -r "$RUN/$n/meta/proxy.pid" ]; then
    read -r pp st <"$RUN/$n/meta/proxy.pid"
    if [ "$(starttime "$pp")" = "$st" ]; then kill "$pp"; fi
  fi
  rm -f "$RUN/$n/meta/pid" "$RUN/$n/meta/proxy.pid"; exec 9>&-
}

[ $# -gt 0 ] || usage
[ "$1" = -h ] || [ "$1" = --help ] || ensure_tools
PATH_TOOLS=$(tools_path)
tool() { PATH=$PATH_TOOLS command -v "$1"; }
NSENTER=$(tool nsenter || true) BWRAP=$(tool bwrap || true) JQ=$(tool jq || true) TOOLS_PROXY=$(tool xdg-dbus-proxy || true)
MAGICK=$(tool magick || true)
c=$1; shift
case $c in
  start | exec | spawn | kill | ctl | shot | key | combo | ptr | ttff | log | status | list | stop | diff) "cmd_$c" "$@" ;;
  stop-all) for d in "$RUN"/*/; do n=$(basename "$d"); if alive "$n"; then "$0" stop "$n"; fi; done ;;
  -h | --help) usage 0 ;;
  *) usage ;;
esac
