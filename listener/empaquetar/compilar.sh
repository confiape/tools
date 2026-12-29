#!/usr/bin/env bash
# Deja el ejecutable en dist/traductor. Necesita Docker y Rust (rustup) en este equipo.
set -euo pipefail
cd "$(dirname "$0")/.."
docker build -q -t traductor-build empaquetar
mkdir -p dist target
toolchain=$(rustc --print sysroot)
# GGML_NATIVE=OFF: que no use instrucciones que solo tenga el procesador de este equipo.
docker run --rm --user "$(id -u):$(id -g)" \
    -v "$PWD":/app -w /app \
    -v "$toolchain":/rust:ro -v "${CARGO_HOME:-$HOME/.cargo}/registry":/cargo/registry \
    -e PATH=/rust/bin:/usr/bin:/bin -e CARGO_HOME=/cargo -e HOME=/tmp \
    -e CARGO_TARGET_DIR=/app/target/docker \
    -e LIBCLANG_PATH=/usr/lib/llvm-18/lib -e GGML_NATIVE=OFF \
    traductor-build cargo "${@:-build}" --release --locked
[ $# -eq 0 ] || exit 0
# Con otro nombre primero, por si la app está abierta.
cp target/docker/release/traductor dist/traductor.nuevo
mv dist/traductor.nuevo dist/traductor
ls -lh dist/traductor
