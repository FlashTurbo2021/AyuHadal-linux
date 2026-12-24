#!/usr/bin/env bash
# Rebuild the decoder-only Hadal adapter with statically linked upstream code.
set -euo pipefail
cd "$(dirname "$0")"; root="$(pwd)"; build="${1:-$root/build}"; out="${2:-$root/../../native}"
(cd "$root" && sha256sum -c SHA256SUMS)
mkdir -p "$build" "$out"; build="$(cd "$build" && pwd)"; out="$(cd "$out" && pwd)"
tar xzf "$root/libwebp-1.6.0.tar.gz" -C "$build"
cd "$build/libwebp-1.6.0"
./configure --host=x86_64-w64-mingw32 --disable-shared --enable-static --disable-libwebpmux --disable-libwebpextras --disable-gl --disable-png --disable-jpeg --disable-tiff --disable-gif CFLAGS='-O2 -ffunction-sections -fdata-sections'
make -j"${JOBS:-6}" -C sharpyuv
make -j"${JOBS:-6}" -C src
x86_64-w64-mingw32-gcc -shared -O2 -Wl,--gc-sections -static -static-libgcc -I. "$root/adapter.c" src/demux/.libs/libwebpdemux.a src/.libs/libwebp.a sharpyuv/.libs/libsharpyuv.a -lm -o "$out/hadal_webp.dll"
x86_64-w64-mingw32-strip --strip-unneeded "$out/hadal_webp.dll"
sha256sum "$out/hadal_webp.dll" | awk '{print $1}' > "$out/hadal_webp.sha256"
wc -c < "$out/hadal_webp.dll" | tr -d ' ' > "$out/hadal_webp.size"
