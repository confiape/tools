#!/bin/bash
# Builds the Windows installer and the portable ZIP, on Windows or from Linux with cargo-xwin, which needs clang,
# lld and llvm-rc; the ones of the Android NDK are used if the system has none.
# The installer needs makensis.
set -euo pipefail
cd "$(dirname "$0")/.."
target=x86_64-pc-windows-msvc
if [ "${OS:-}" = Windows_NT ]; then
  build=build root=$(pwd -W) python=python
else
  build="xwin build" root=$PWD python=python3
fi
if [ "$python" = python3 ]; then
  links=$(mktemp -d)
  trap 'rm -rf "$links"' EXIT
  clang=$(command -v clang || true)
  if ! command -v lld-link >/dev/null; then
    ndk="${NDK_HOME:-$HOME/Android/Sdk/ndk/30.0.16248370}/toolchains/llvm/prebuilt/linux-x86_64/bin"
    clang="$ndk/clang"
    ln -s "$clang" "$links/clang"
    for tool in lld-link llvm-ar llvm-lib llvm-rc; do ln -s "$ndk/$tool" "$links/$tool"; done
  fi
  # libwebp has files for newer processors, which it only uses if they are there. The
  # compiler of Microsoft always takes them, but clang has to be told.
  cat > "$links/clang-cl" <<CLANG
#!/bin/bash
case " \$* " in *_sse41.c\ *) set -- -msse4.1 "\$@" ;; *_avx2.c\ *) set -- -mavx2 "\$@" ;; esac
exec -a clang-cl "$clang" --driver-mode=cl "\$@"
CLANG
  chmod +x "$links/clang-cl"
  export PATH="$links:$PATH"
fi
# Without the Visual C++ library, which not every computer has.
export CARGO_TARGET_X86_64_PC_WINDOWS_MSVC_RUSTFLAGS="-Ctarget-feature=+crt-static"
cargo $build --release --locked --target "$target" -p tools-slint -p tools-cli
version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
mkdir -p target/windows
"$python" scripts/licenses.py "$target"
setup="$root/target/windows/tools-slint_${version}_x64-setup.exe"
program="$root/target/$target/release/tools-slint.exe"
terminal="$root/target/$target/release/tools.exe"
# On Windows, makensis only finds files with its own kind of path.
if [ "$python" = python ]; then setup=$(cygpath -w "$setup") program=$(cygpath -w "$program") terminal=$(cygpath -w "$terminal"); fi
makensis -V2 "-DVERSION=$version" "-DPROGRAM=$program" "-DTERMINAL=$terminal" "-DOUTPUT=$setup" packaging/installer.nsi

portable="target/windows/tools-slint_${version}_x64-portable.zip"
"$python" - "$portable" "target/$target/release/tools-slint.exe" "target/$target/release/tools.exe" target/LICENCIAS.txt <<'PORTABLE'
import os, sys, zipfile
with zipfile.ZipFile(sys.argv[1], "w", zipfile.ZIP_DEFLATED, compresslevel=9) as portable:
    for file in sys.argv[2:]:
        portable.write(file, "Tools Slint/" + os.path.basename(file))
PORTABLE
ls -l "target/$target/release/tools-slint.exe" "target/$target/release/tools.exe" "$setup" "$portable"
