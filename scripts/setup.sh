#!/bin/bash
# Checks what a computer needs to work on this project, or installs it. For Debian and Ubuntu, x86_64; on Windows, setup.ps1.
# Usage: scripts/setup.sh check|install [base] [ui] [windows] [android] [emulator] [vm]     (all of them by default)
#   base      compile, test and take tasks
#   ui        the tests of the interface on Linux, scripts/ui-tests/linux and transfer.sh
#   windows   the Windows packages, from Linux
#   android   the APK
#   emulator  the tests on Android: 4 GB more of disk, and KVM
#   vm        the tests in a virtual machine without a network: isolated-network.sh, and gnome.sh if there is a GNOME
# `check` changes nothing, and ends with 1 if something is missing. `install` only adds what is missing: it uses sudo
# for apt, shows the licenses of Android to accept them, and never signs in for you.
set -euo pipefail
cd "$(dirname "$0")/.."

# A terminal only finds what was installed before it opened.
found_cargo=$(command -v cargo || true)
action=${1:-} && shift || true
[[ $action = check || $action = install ]] || { sed -n '3,9s/^# //p' "$0" >&2; exit 1; }
groups=("$@")
[ $# -gt 0 ] || groups=(base ui windows android emulator vm)
for group in "${groups[@]}"; do
  [[ " base ui windows android emulator vm " = *" $group "* ]] || { echo "unknown group: $group" >&2; exit 1; }
done
wants() { [[ " ${groups[*]} " = *" $1 "* ]]; }
# The emulator runs what android compiles.
if wants emulator && ! wants android; then groups+=(android); fi
has() { command -v "$1" > /dev/null; }

export PATH="$PATH:$HOME/.cargo/bin:/usr/sbin"
XWIN=0.25.0
IMAGE="system-images;android-37.2;google_atd;x86_64" # The one of transfer.yml; docs/decisiones/pruebas-envio.md says why.
TOOLS=commandlinetools-linux-17093898_latest.zip TOOLS_SHA1=004febf4fc1c08a429c3a8bb9811ce5b48c69652
. scripts/android-env.sh
AVDS="${ANDROID_AVD_HOME:-$HOME/.android/avd}"
sdk="$ANDROID_HOME/cmdline-tools/latest/bin"

# Each one is PACKAGE, or PACKAGE:PROGRAM if having the program is enough, wherever it came from.
packages=()
wants base && packages+=(git:git gh:gh curl:curl python3:python3 build-essential:g++ pkg-config:pkg-config libfontconfig-dev)
wants ui && packages+=(xvfb:Xvfb dbus-daemon:dbus-run-session bubblewrap:bwrap at-spi2-core python3-gi python3-pil gir1.2-atspi-2.0 gir1.2-gtk-3.0
  libxtst6 libxkbcommon-x11-0 libxcursor1 libxi6 libx11-xcb1 fonts-dejavu-core)
wants windows && packages+=(nsis:makensis clang:clang lld:lld-link llvm:llvm-rc)
wants android && packages+=(curl:curl unzip:unzip)
wants vm && packages+=(qemu-system-x86:qemu-system-x86_64 busybox-static:busybox cpio:cpio iproute2:ip kmod:modinfo zstd:zstd)
if wants android && ! [ -x "$JAVA_HOME/bin/javac" ]; then packages+=(openjdk-21-jdk-headless); fi

missing_packages() {
  local each
  for each in "${packages[@]}"; do
    if [[ $each = *:* ]] && has "${each#*:}"; then continue; fi
    dpkg-query -W -f '${Status}' "${each%:*}" 2> /dev/null | grep -q ' installed$' || echo "${each%:*}"
  done | sort -u
}
sdk_packages() {
  echo "platforms;android-37.0"
  echo "build-tools;37.0.0"
  echo "ndk;30.0.16248370"
  echo platform-tools
  if wants emulator && ! has_avd; then echo emulator; echo "$IMAGE"; fi
}
missing_sdk() { sdk_packages | while read -r each; do [ -d "$ANDROID_HOME/${each//;//}" ] || echo "$each"; done; }
has_avd() { [ -e "$AVDS/tools_test.ini" ]; }
has_rust() { has rustup && rustup toolchain list | grep -q "^$(sed -n 's/^channel = "\(.*\)"/\1/p' rust-toolchain.toml)-"; }

check() {
  local bad=0 list
  report() { # NAME PROBLEM. Without a problem, it is right.
    if [ -z "$2" ]; then echo "ok       $1"; else echo "MISSING  $1: $2"; bad=1; fi
  }
  list=$(missing_packages)
  report "packages of the system" "${list//$'\n'/ }"
  if wants base || wants windows || wants android; then report "Rust of rust-toolchain.toml" "$(has_rust || echo "not installed")"; fi
  if wants windows; then report "cargo-xwin" "$(has cargo-xwin || echo "not installed")"; fi
  if wants android; then
    list=$(missing_sdk)
    report "Android SDK in $ANDROID_HOME" "${list//$'\n'/ }"
    report "debug key of Android" "$([ -f ~/.android/debug.keystore ] || echo "not created")"
  fi
  if wants emulator; then report "emulator tools_test" "$(has_avd || echo "not created")"; fi
  # These need a person.
  if wants emulator || wants vm; then
    report "KVM" "$([ -w /dev/kvm ] || echo "turn on virtualization in the BIOS, and run: sudo usermod -aG kvm \$USER   (then sign in again)")"
  fi
  if wants base; then
    report "GitHub: write in the repository" "$([ "$(gh api repos/confiape/tools --jq .permissions.push 2> /dev/null)" = true ] || echo "gh auth login with your account, and ask the owner for an invitation")"
    report "GitHub: the board" "$(gh project view 4 --owner confiape > /dev/null 2>&1 || echo "gh auth refresh -h github.com -s project, and ask the owner for access")"
    report "git: name and email" "$({ git config user.name && git config user.email; } > /dev/null || echo "git config --global user.name and user.email")"
  fi
  return $bad
}

install() {
  local list
  list=$(missing_packages)
  if [ -n "$list" ]; then
    has apt-get || { echo "without apt, install these yourself:" $list >&2; exit 1; }
    sudo apt-get update
    # shellcheck disable=SC2086 # One word for each package.
    sudo apt-get install --no-install-recommends $list
    # The Java that has just been installed.
    unset JAVA_HOME && . scripts/android-env.sh
  fi
  if wants base || wants windows || wants android; then
    has rustup || curl --proto '=https' -fsS https://sh.rustup.rs | sh -s -- -y --default-toolchain none
    has_rust || rustup toolchain install
  fi
  if wants windows; then has cargo-xwin || cargo install --locked "cargo-xwin@$XWIN"; fi
  if wants android; then
    if [ ! -x "$sdk/sdkmanager" ]; then
      local work
      work=$(mktemp -d)
      curl -fsS "https://dl.google.com/android/repository/$TOOLS" -o "$work/tools.zip"
      echo "$TOOLS_SHA1  $work/tools.zip" | sha1sum --check --quiet
      unzip -q "$work/tools.zip" -d "$work"
      mkdir -p "$ANDROID_HOME/cmdline-tools"
      mv "$work/cmdline-tools" "$ANDROID_HOME/cmdline-tools/latest"
      rm -r "$work"
    fi
    if [ -n "$(missing_sdk)" ]; then
      "$sdk/sdkmanager" --sdk_root="$ANDROID_HOME" --licenses
      mapfile -t list < <(missing_sdk)
      "$sdk/sdkmanager" --sdk_root="$ANDROID_HOME" "${list[@]}" > /dev/null
    fi
    if [ ! -f ~/.android/debug.keystore ]; then
      mkdir -p ~/.android
      "$JAVA_HOME/bin/keytool" -genkeypair -keystore ~/.android/debug.keystore -storepass android -keypass android -alias androiddebugkey \
        -keyalg RSA -keysize 2048 -validity 10000 -dname "CN=Android Debug,O=Android,C=US"
    fi
  fi
  if wants emulator && ! has_avd; then
    mkdir -p "$AVDS"
    ANDROID_AVD_HOME="$AVDS" "$sdk/avdmanager" create avd --name tools_test --package "$IMAGE" --device pixel_6 < /dev/null
    printf '%s\n' hw.ramSize=4096M hw.cpu.ncore=4 disk.dataPartition.size=6G >> "$AVDS/tools_test.avd/config.ini"
  fi
  echo
}

[ "$action" = check ] || install
if [ -z "$found_cargo" ] && has cargo; then echo "NOTE     open a new terminal, or run: . ~/.cargo/env"; fi
check || { [ "$action" = check ] && echo "Install it with: scripts/setup.sh install ${groups[*]}"; exit 1; }
