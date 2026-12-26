#!/bin/bash
# Starts an emulator without a window, or stops the one it started.
# Usage: android/emulator.sh start|stop   AVD (default tools_test) and PORT (default 5580) can be changed.
set -euo pipefail
. "$(dirname "$0")/../../android-env.sh"
port=${PORT:-5580}
pid="${TMPDIR:-/tmp}/tools-slint-emulator-$port.pid"
adb=("$ANDROID_HOME/platform-tools/adb" -s "emulator-$port")
if [ "${1:-}" = stop ]; then
  "${adb[@]}" emu kill || kill "$(cat "$pid")"
  rm -f "$pid"
  exit
fi
# It creates the key of adb if there is none: the emulator only trusts the one that exists when it starts.
"${adb[0]}" start-server
nohup "$ANDROID_HOME/emulator/emulator" -avd "${AVD:-tools_test}" -port "$port" -no-window -no-audio -no-boot-anim -no-snapshot \
  -gpu swiftshader_indirect > "${pid%.pid}.log" 2>&1 &
echo $! > "$pid"
"${adb[@]}" wait-for-device
until [ "$("${adb[@]}" shell getprop sys.boot_completed 2>/dev/null | tr -d '\r')" = 1 ]; do sleep 2; done
echo "emulator-$port is ready"
