#!/bin/bash
# Runs a command with its own sound: PipeWire apart from the one of the user, with one output that nobody hears.
# Usage: sound.sh COMMAND…
set -euo pipefail
XDG_RUNTIME_DIR=$(mktemp -d)
export XDG_RUNTIME_DIR PIPEWIRE_RUNTIME_DIR=$XDG_RUNTIME_DIR PULSE_RUNTIME_PATH=$XDG_RUNTIME_DIR/pulse
export PULSE_SERVER=unix:$XDG_RUNTIME_DIR/pulse/native
trap 'kill $(jobs -p) 2>/dev/null; wait 2>/dev/null; rm -rf "$XDG_RUNTIME_DIR"' EXIT
pipewire >"$XDG_RUNTIME_DIR/pipewire.txt" 2>&1 &
for _ in $(seq 50); do [ -S "$XDG_RUNTIME_DIR/pipewire-0" ] && break; sleep 0.1; done
pipewire-pulse >"$XDG_RUNTIME_DIR/pulse.txt" 2>&1 &
for _ in $(seq 50); do pactl info >/dev/null 2>&1 && break; sleep 0.1; done
# Without the devices of the computer.
wireplumber -p main-embedded >"$XDG_RUNTIME_DIR/manager.txt" 2>&1 &
pactl load-module module-null-sink sink_name=test >/dev/null
sleep 1
pactl set-default-sink test
"$@"
