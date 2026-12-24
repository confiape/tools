#!/bin/bash
# Builds the APK. Usage: scripts/android.sh [arm64|x86_64|both] [debug|release]
# With INSPECT=1, one for scripts/ui-tests that must not be given to anyone.
set -euo pipefail
cd "$(dirname "$0")/.."
. scripts/android-env.sh
arch="${1:-arm64}" mode="${2:-release}"
bin="$NDK_HOME/toolchains/llvm/prebuilt/linux-x86_64/bin"
out=target/android
version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
rm -rf "$out/jni"

build() { # TRIPLE ABI
  local name="${1//-/_}"
  export "CC_$name=$bin/$1${3:-24}-clang" "CXX_$name=$bin/$1${3:-24}-clang++" "AR_$name=$bin/llvm-ar"
  export "CARGO_TARGET_$(tr a-z A-Z <<<"$name")_LINKER=$bin/$1${3:-24}-clang"
  # Google Play asks for 16 KB pages.
  export "CARGO_TARGET_$(tr a-z A-Z <<<"$name")_RUSTFLAGS=-Clink-arg=-Wl,-z,max-page-size=16384"
  cargo rustc --locked -p tools-slint ${INSPECT:+--features inspect} --lib --crate-type cdylib --profile "$([ "$mode" = release ] && echo release || echo dev)" --target "$1"
  install -Dm755 "target/$1/$mode/libtools_slint.so" "$out/jni/$2/libtools_slint.so"
  "$bin/llvm-strip" "$out/jni/$2/libtools_slint.so"
  # A program, but Android only unpacks what is named as a library.
  "$bin/$1${3:-24}-clang" -Os -Wall -Werror -fPIE -pie -s -Wl,-z,max-page-size=16384 android/launcher.c -o "$out/jni/$2/libtools_worker.so"
}
[ "$arch" = x86_64 ] || build aarch64-linux-android arm64-v8a
[ "$arch" = arm64 ] || build x86_64-linux-android x86_64

python3 scripts/licenses.py aarch64-linux-android
install -Dm644 target/LICENCIAS.txt android/app/src/main/assets/LICENCIAS.txt
(cd android && ./gradlew --quiet assembleRelease "-PtoolsVersion=$version")

# Signed with the debug key: for tests, not for a store.
tools=$(ls -d "$ANDROID_HOME"/build-tools/* | tail -1)
apk="$out/tools-slint_${version}_$arch${INSPECT:+-inspect}.apk"
rm -f "$apk"
"$tools/zipalign" -P 16 -f 4 android/app/build/outputs/apk/release/app-release-unsigned.apk "$apk"
export PATH="$JAVA_HOME/bin:$PATH"
"$tools/apksigner" sign --ks "$HOME/.android/debug.keystore" --ks-pass pass:android --key-pass pass:android \
  --ks-key-alias androiddebugkey --v4-signing-enabled false "$apk"
"$tools/apksigner" verify "$apk"
ls -l "$apk"
