#!/usr/bin/env bash
# Build the pinned, vector-only Windows x64 decoder with a MinGW-w64 cross SDK.
# This intentionally does NOT build Hadal.exe. The emitted digest/size is read
# at compile time when Hadal is subsequently built.
set -euo pipefail
root="$(cd "$(dirname "$0")/.." && pwd)"
out="${1:-$root/target/rlottie-win}"
cmake -S "$root/vendor/rlottie" -B "$out" -G "Unix Makefiles" \
    -DCMAKE_SYSTEM_NAME=Windows -DCMAKE_C_COMPILER=x86_64-w64-mingw32-gcc \
    -DCMAKE_CXX_COMPILER=x86_64-w64-mingw32-g++ -DCMAKE_BUILD_TYPE=MinSizeRel \
    -DBUILD_SHARED_LIBS=ON -DLOTTIE_MODULE=OFF -DLOTTIE_THREAD=OFF \
    -DLOTTIE_CACHE=OFF -DLOTTIE_TEST=OFF -DCMAKE_EXPORT_NO_PACKAGE_REGISTRY=ON \
    -DCMAKE_SHARED_LINKER_FLAGS="-static -static-libgcc -static-libstdc++ -Wl,--no-insert-timestamp"
cmake --build "$out" --target rlottie -j"${JOBS:-4}"
x86_64-w64-mingw32-strip --strip-unneeded "$out/librlottie.dll"
mkdir -p "$root/native"
cp "$out/librlottie.dll" "$root/native/rlottie.dll"
x86_64-w64-mingw32-objdump -p "$root/native/rlottie.dll" | grep 'DLL Name'
# Refuse an unexpected search-path dependency. The child loads with SYSTEM32 only.
if x86_64-w64-mingw32-objdump -p "$root/native/rlottie.dll" | awk '/DLL Name:/ {print tolower($3)}' | grep -Ev '^(kernel32|msvcrt|shlwapi)\.dll$'; then
    echo "Unexpected dependency, do not distribute" >&2; exit 1
fi
sha256sum "$root/native/rlottie.dll" | awk '{print $1}' > "$root/native/rlottie.sha256"
stat -c%s "$root/native/rlottie.dll" > "$root/native/rlottie.size"
cat "$root/native/rlottie.sha256"
