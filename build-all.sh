#!/bin/sh
# Builds everything into dist/. On CachyOS/Arch:
#   sudo pacman -S --needed rustup base-devel mingw-w64-gcc    (nsis is in the AUR)
#   rustup default stable && rustup target add x86_64-pc-windows-gnu
# Linux only: ./build-all.sh linux
set -eu
cd "$(dirname "$0")"; mkdir -p dist
cargo build --release
D=dist/pagewright-linux; rm -rf "$D"; mkdir "$D"
cp target/release/pagewright vendor/linux/libpdfium.so packaging/pagewright.desktop packaging/install.sh THIRD-PARTY.txt "$D"; cp assets/icon-256.png "$D/pagewright.png"; chmod +x "$D/install.sh"
tar -C dist -czf dist/pagewright-linux-x64.tar.gz pagewright-linux; rm -rf "$D"
[ "${1:-}" = linux ] && exit 0
cargo build --release --target x86_64-pc-windows-gnu
(cd packaging && makensis -V2 -DEXE=../target/x86_64-pc-windows-gnu/release/pagewright.exe -DOUT=../dist/Pagewright-Setup.exe windows.nsi)
