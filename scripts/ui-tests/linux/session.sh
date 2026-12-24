#!/bin/bash
# Runs a test script in its own X display, D-Bus, HOME and runtime folder, so
# it never touches the session of the user. Usage: linux/session.sh [WxH] SCRIPT [ARGS]
# DISPLAY_NUMBER chooses the display (default 78). Needs Xvfb and python3-gi with Atspi and GTK 3.
set -u
here="$(cd "$(dirname "$0")" && pwd)"
size=1100x740
if [[ $1 =~ ^[0-9]+x[0-9]+$ ]]; then size=$1; shift; fi
number=${DISPLAY_NUMBER:-78}
root="${TMPDIR:-/tmp}/tools-slint-ui-$(id -u)/$number"
mkdir -p "$root/home/.config" "$root/home/Descargas" "$root/shots"
mkdir -pm700 "$root/run"
echo 'XDG_DOWNLOAD_DIR="$HOME/Descargas"' > "$root/home/.config/user-dirs.dirs"

unset WAYLAND_DISPLAY WAYLAND_SOCKET XDG_CURRENT_DESKTOP DBUS_SESSION_BUS_ADDRESS XAUTHORITY
export HOME="$root/home" DISPLAY=":$number" LANG=es_ES.UTF-8 PYTHONUNBUFFERED=1
export XDG_CONFIG_HOME="$HOME/.config" XDG_CACHE_HOME="$HOME/.cache" XDG_DATA_HOME="$HOME/.local/share"
# Private too: a second document portal would unmount the one of the user.
export XDG_RUNTIME_DIR="$root/run"
export PULSE_SERVER=unix:/nonexistent ALSA_CONFIG_PATH=/dev/null
export UI_ROOT="$root" UI_WIDTH="${size%x*}" UI_HEIGHT="${size#*x}" PYTHONPATH="$here"
export PROGRAM="${PROGRAM:-$here/../../../target/release/tools-slint}"

Xvfb "$DISPLAY" -screen 0 "${size}x24" -nolisten tcp >/dev/null 2>&1 &
server=$!
trap 'kill $server 2>/dev/null; wait $server' EXIT
sleep 0.7
kill -0 $server || { echo "display $DISPLAY is in use"; exit 1; }
dbus-run-session -- python3 "$@" 2> "$root/errors.txt"
result=$?
grep -A30 Traceback "$root/errors.txt"
exit $result
