#!/bin/bash
# Sends files and text between the Linux app and the one in the emulator, both ways.
# The Linux app has no network of its own, so it cannot announce itself in the real one:
# relays join it to the emulator through files. Needs bwrap, the emulator with an
# INSPECT=1 build installed, and PROGRAM as in linux/session.sh.
#   CUT=BYTES transfer.sh   cuts what goes to the emulator after so many bytes
#   CLOSE=sender|receiver transfer.sh   closes the Linux app in the middle, as one or the other
set -euo pipefail
here="$(cd "$(dirname "$0")" && pwd)"
adb="${ANDROID_HOME:-$HOME/Android/Sdk}/platform-tools/adb"
export RELAYS="$(mktemp -d)" SERIAL="${SERIAL:-emulator-5580}"
pids=()
trap 'kill "${pids[@]}" 2>/dev/null; rm -rf "$RELAYS"' EXIT
relay() { python3 "$here/relay.py" "$@" & pids+=($!); }
"$adb" -s "$SERIAL" forward tcp:50011 tcp:48650 > /dev/null
relay connect 5037 "$RELAYS/adb"
relay connect 48999 "$RELAYS/inspect"
relay connect 50011 "$RELAYS/to-android" ${CUT:-}
relay listen 50002 "$RELAYS/to-linux"
ADB_SERVER_SOCKET="localfilesystem:$RELAYS/adb" bwrap --unshare-net --dev-bind / / "$here/linux/session.sh" "$here/transfer.py"
