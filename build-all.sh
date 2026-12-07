#!/bin/sh
# Builds into dist/, from Linux.
#   ./build-all.sh windows   dist/Pagewright.exe only: one file, nothing to install
#   ./build-all.sh linux     the Linux package only
#   ./build-all.sh           both, plus a Windows installer if makensis is present (AUR: nsis)
#
# On CachyOS/Arch, once:
#   sudo pacman -S --needed rustup base-devel mingw-w64-gcc
#   rustup default stable
set -eu
OUT="${CARGO_TARGET_DIR:-target}"
cd "$(dirname "$0")"; mkdir -p dist
WHAT="${1:-all}"
case "$WHAT" in all|linux|windows) ;; *) echo "usage: $0 [linux|windows]" >&2; exit 2;; esac

if [ "$WHAT" != windows ]; then
cargo build --release
D=dist/pagewright-linux; rm -rf "$D"; mkdir "$D"
cp "$OUT/release/pagewright" vendor/linux/libpdfium.so packaging/pagewright.desktop packaging/install.sh THIRD-PARTY.txt "$D"; cp assets/icon-256.png "$D/pagewright.png"; chmod +x "$D/install.sh"
tar -C dist -czf dist/pagewright-linux-x64.tar.gz pagewright-linux; rm -rf "$D"
fi

if [ "$WHAT" != linux ]; then
  T=x86_64-pc-windows-gnu
  command -v x86_64-w64-mingw32-gcc >/dev/null || { echo "Missing the Windows compiler: sudo pacman -S mingw-w64-gcc" >&2; exit 1; }
  [ -d "$(rustc --print sysroot)/lib/rustlib/$T/lib" ] || rustup target add "$T" || { echo "Install rustup, then run: rustup target add $T" >&2; exit 1; }
  cargo build --release --target "$T"
  cp "$OUT/$T/release/pagewright.exe" dist/Pagewright.exe
  if [ "$WHAT" = all ]; then
    if command -v makensis >/dev/null; then
      (cd packaging && makensis -V2 -DEXE=../dist/Pagewright.exe -DOUT=../dist/Pagewright-Setup.exe windows.nsi)
    else
      echo "makensis not found, so no installer was made. Pagewright.exe works without one."
    fi
  fi
fi
echo "Done. Your files are in $(pwd)/dist"
