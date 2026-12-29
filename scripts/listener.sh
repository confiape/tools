#!/bin/bash
# Makes target/listener/tools-listener-VERSION-x86_64-linux.tar.gz, the program that translates the sound of the
# computer. Usage: scripts/listener.sh [test]. Needs Docker, and the Rust of this computer.
set -euo pipefail
cd "$(dirname "$0")/.."
version=$(sed -n 's/^version = "\(.*\)"/\1/p' listener/Cargo.toml | head -1)
out=$PWD/target/listener
mkdir -p "$out/build" "${CARGO_HOME:-$HOME/.cargo}/registry"
docker build -q -t tools-listener-build listener >/dev/null
# GGML_NATIVE=OFF: without the instructions that only the processor of this computer has.
docker run --rm --user "$(id -u):$(id -g)" \
  -v "$PWD/listener":/listener:ro -v "$out/build":/build -w /listener \
  -v "$(rustc --print sysroot)":/rust:ro -v "${CARGO_HOME:-$HOME/.cargo}/registry":/cargo/registry \
  -e PATH=/rust/bin:/usr/bin:/bin -e CARGO_HOME=/cargo -e HOME=/tmp -e CARGO_TARGET_DIR=/build \
  -e LIBCLANG_PATH=/usr/lib/llvm-18/lib -e GGML_NATIVE=OFF \
  tools-listener-build cargo "${1:-build}" --release --locked
[ "${1:-build}" = build ] || exit 0
python3 scripts/licenses.py x86_64-unknown-linux-gnu listener
name=tools-listener-$version-x86_64-linux
rm -rf "${out:?}/$name" && mkdir "$out/$name"
cp "$out/build/release/tools-listener" "$out/$name/"
cp "$out/LICENCIAS.txt" "$out/$name/"
# The same files always give the same package.
tar -C "$out" --sort=name --owner=0 --group=0 --numeric-owner --mtime=@0 -c "$name" | gzip -9n > "$out/$name.tar.gz"
stat -c '%n: %s bytes' "$out/$name.tar.gz" "$out/$name/tools-listener"
sha256sum "$out/$name.tar.gz"
