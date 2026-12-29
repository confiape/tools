#!/bin/bash
# Makes target/listener/tools-listener-VERSION-x86_64-SYSTEM.tar.gz, the program that translates the sound of the
# computer. Usage: scripts/listener.sh [test]. On Linux it needs Docker, and the Rust of this computer. On Windows,
# in Git Bash: the tools of Microsoft for C++, CMake, Ninja, LLVM and the SDK of Vulkan 1.4.313 (1.4.370 rejects the
# shaders of this whisper.cpp), and CARGO_TARGET_DIR with a short path, such as C:/t, because some names are very long.
set -euo pipefail
cd "$(dirname "$0")/.."
version=$(sed -n 's/^version = "\(.*\)"/\1/p' listener/Cargo.toml | head -1)
out=$PWD/target/listener
mkdir -p "$out/build" "${CARGO_HOME:-$HOME/.cargo}/registry"
case $(uname -s) in
MINGW* | MSYS*)
  system=windows target=x86_64-pc-windows-msvc program=tools-listener.exe
  build=${CARGO_TARGET_DIR:-$out/build}
  # With the C library inside, so that nothing else has to be installed.
  # Ninja: with the projects of Visual Studio, the library that calls CMake takes out the optimization, and each phrase
  # takes minutes.
  export CMAKE_GENERATOR=Ninja CMAKE_POLICY_DEFAULT_CMP0091=NEW CMAKE_MSVC_RUNTIME_LIBRARY=MultiThreaded
  (cd listener && CARGO_TARGET_DIR=$build RUSTFLAGS="-C target-feature=+crt-static" GGML_NATIVE=OFF cargo "${1:-build}" --release --locked)
  ;;
*)
  system=linux target=x86_64-unknown-linux-gnu program=tools-listener build=$out/build
  docker build -q -t tools-listener-build listener >/dev/null
  # GGML_NATIVE=OFF: without the instructions that only the processor of this computer has.
  docker run --rm --user "$(id -u):$(id -g)" \
    -v "$PWD/listener":/listener:ro -v "$out/build":/build -w /listener \
    -v "$(rustc --print sysroot)":/rust:ro -v "${CARGO_HOME:-$HOME/.cargo}/registry":/cargo/registry \
    -e PATH=/rust/bin:/usr/bin:/bin -e CARGO_HOME=/cargo -e HOME=/tmp -e CARGO_TARGET_DIR=/build \
    -e LIBCLANG_PATH=/usr/lib/llvm-18/lib -e GGML_NATIVE=OFF \
    tools-listener-build cargo "${1:-build}" --release --locked
  ;;
esac
[ "${1:-build}" = build ] || exit 0
"$(command -v python3 || command -v python)" scripts/licenses.py $target listener
name=tools-listener-$version-x86_64-$system
rm -rf "${out:?}/$name" && mkdir "$out/$name"
cp "$build/release/$program" "$out/$name/"
cp "$out/LICENCIAS.txt" "$out/$name/"
# The same files always give the same package.
tar -C "$out" --sort=name --owner=0 --group=0 --numeric-owner --mtime=@0 -c "$name" | gzip -9n > "$out/$name.tar.gz"
stat -c '%n: %s bytes' "$out/$name.tar.gz" "$out/$name/$program"
sha256sum "$out/$name.tar.gz"
