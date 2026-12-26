#!/bin/bash
# Builds the .deb package. Usage: scripts/linux.sh
# With cargo-zigbuild (pip install cargo-zigbuild ziglang) it runs on Ubuntu 22.04 and
# Debian 12 or later. Without it, on systems that are not older than this one.
set -euo pipefail
cd "$(dirname "$0")/.."
version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
out=target/linux
if command -v cargo-zigbuild >/dev/null; then
  target=$(uname -m)-unknown-linux-gnu
  release=target/$target/release
  cargo zigbuild --release --locked -p tools-slint -p tools-cli --target "$target.2.35"
else
  release=target/release
  cargo build --release --locked -p tools-slint -p tools-cli
fi
program=$release/tools-slint terminal=$release/tools

python3 scripts/licenses.py x86_64-unknown-linux-gnu
root=$(mktemp -d)
trap 'rm -rf "$root"' EXIT
install -Dm755 "$program" "$root/usr/bin/tools-slint"
install -Dm755 "$terminal" "$root/usr/bin/tools"
install -Dm644 packaging/tools-slint.desktop "$root/usr/share/applications/tools-slint.desktop"
install -Dm644 app/assets/32x32.png "$root/usr/share/icons/hicolor/32x32/apps/tools-slint.png"
install -Dm644 "app/assets/128x128@2x.png" "$root/usr/share/icons/hicolor/256x256/apps/tools-slint.png"
install -Dm644 app/assets/icon.png "$root/usr/share/icons/hicolor/512x512/apps/tools-slint.png"
install -Dm644 target/LICENCIAS.txt "$root/usr/share/doc/tools-slint/copyright"

glibc=$(objdump -T "$program" "$terminal" | grep -o 'GLIBC_2\.[0-9.]*' | sort -uV | tail -1 | cut -d_ -f2)
# The panic code is inside the program with cargo-zigbuild.
gcc=$(objdump -p "$program" "$terminal" | grep libgcc_s.so.1 >/dev/null && echo " libgcc-s1," || true)
mkdir -p "$root/DEBIAN" "$out"
cat > "$root/DEBIAN/control" <<CONTROL
Package: tools-slint
Version: $version
Architecture: $(dpkg --print-architecture)
Section: devel
Priority: optional
Installed-Size: $(du -sk --exclude=DEBIAN "$root" | cut -f1)
Maintainer: Tools Slint <tools-slint@localhost>
Depends: libc6 (>= $glibc),$gcc libfontconfig1, libfreetype6, libxkbcommon0, libxkbcommon-x11-0, libx11-6, libx11-xcb1, libxcb1, libxcursor1, libxi6
Recommends: libwayland-client0, xdg-desktop-portal, xdg-utils, fonts-dejavu-core
Suggests: gstreamer1.0-plugins-base, gstreamer1.0-plugins-good, gstreamer1.0-libav
Description: Caja de herramientas para programador
 JSON, YAML, CSV, Markdown, Base64, URL, chmod, conversores, reloj
 mundial, PDF, archivos comprimidos e imágenes sin conexión. También descarga
 de videos, GIF y audio de un video, texto de una imagen, cliente HTTP, DNS, ping, dispositivos de la red y envío de
 archivos entre el PC y el teléfono. Las de texto, datos y codificación
 también se usan desde la terminal, con «tools».
CONTROL
deb="$out/tools-slint_${version}_$(dpkg --print-architecture).deb"
dpkg-deb --root-owner-group -Zxz -z9 --build "$root" "$deb" >/dev/null
ls -l "$deb"
