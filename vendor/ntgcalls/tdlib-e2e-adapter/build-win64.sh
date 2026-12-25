#!/usr/bin/env bash
# SPDX-License-Identifier: LGPL-3.0-only
# Linux x86_64 host; writes only into the explicit build directory. Third-party
# SDKs get downloaded from official releases. Microsoft SDK components remain
# local; xwin requests license on fresh setup (or XWIN_ACCEPT_LICENSE=true after review).
set -euo pipefail
if [[ $# != 1 ]]; then echo "Usage: $0 /absolute/build-directory" >&2; exit 2; fi
here=$(cd "$(dirname "$0")" && pwd)
mkdir -p "$1"; build=$(cd "$1" && pwd); cd "$build"
fetch() {
  local name=$1 hash=$2 url=$3
  if [[ ! -f $name ]]; then curl --fail --location --retry 2 --max-time 900 "$url" -o "$name.part"; mv "$name.part" "$name"; fi
  echo "$hash  $name" | sha256sum -c -
}
fetch ntg-static.zip f2367a3ab9cbe845608fb701cd854b17255edeadbedafb9cb59353d8721d502e https://github.com/pytgcalls/ntgcalls/releases/download/v3.0.7/ntgcalls.windows-x86_64-static_libs.zip
fetch webrtc.zip c28d72b3a526fe425fdac1ed6bc2e17d1851e7b2a6eec4422d56c22e53933229 https://github.com/pytgcalls/webrtc-build/releases/download/m157.8103.4.1/webrtc.windows_x86_64.zip
fetch clang.tar.xz a1f881d528ffd8f67a752cdcbad35595dafcf89c177b33931ec2c802280392e1 https://commondatastorage.googleapis.com/chromium-browser-clang/Linux_x64/clang-llvmorg-23-init-19482-g53d18800-22.tar.xz
fetch boost.zip ef03a50e34925c0635e11590dc83b0ca8635f53d22b86b026ba31faf66848797 https://github.com/pytgcalls/boost/releases/download/v1.92.1/boost.windows-x86_64.zip
fetch ffmpeg.zip 734dc3947386ce173b0150d8cc9b20277e2ae352bc0e4f107739a512a7e12044 https://github.com/pytgcalls/ffmpeg/releases/download/v9.0.2/ffmpeg.windows-x86_64.zip
fetch xwin.tar.gz d870eb4b2f390878af6da1ccd3cf321d22fcb72720984853b4be732ae597fc88 https://github.com/Jake-Shadle/xwin/releases/download/0.10.0/xwin-0.10.0-x86_64-unknown-linux-musl.tar.gz
# Gitiles generates tar archives with retrieval-time mtimes. Authenticate
# the exact complete Git tree at the pinned commit, not mutable tar metadata.
if [[ ! -f libcxx-include.tar.gz ]]; then
  curl --fail --location --retry 2 --max-time 180 https://chromium.googlesource.com/external/github.com/llvm/llvm-project/libcxx.git/+archive/97b436da4c33663581d394f4ee0a5977fc38c2f4/include.tar.gz -o libcxx-include.tar.gz.part
  mv libcxx-include.tar.gz.part libcxx-include.tar.gz
fi
python3 - "$build/libcxx-include.tar.gz" <<'PYVERIFY'
import hashlib, pathlib, sys, tarfile
expected = "f1dcb74c194cf37c2cf61f334c53919809c871ff" # include tree at 97b436da...
entries = {}
def blob(body):
    return hashlib.sha1(b"blob " + str(len(body)).encode() + b"\0" + body).digest()
with tarfile.open(sys.argv[1], "r:gz") as archive:
    for member in archive:
        path = pathlib.PurePosixPath(member.name)
        if path.is_absolute() or ".." in path.parts or not path.parts:
            raise SystemExit("Unsafe libc++ archive path")
        key = tuple(path.parts)
        if key in entries:
            raise SystemExit("Duplicate libc++ archive member")
        if member.isdir():
            entries[key] = ("40000", None)
        elif member.issym():
            target = pathlib.PurePosixPath(member.linkname)
            if target.is_absolute() or ".." in target.parts:
                raise SystemExit("Unsafe libc++ archive symlink")
            entries[key] = ("120000", blob(member.linkname.encode()))
        elif member.isfile():
            entries[key] = ("100755" if member.mode & 0o111 else "100644", blob(archive.extractfile(member).read()))
        else:
            raise SystemExit("Unsupported libc++ archive member")
if any(key[:-1] and entries.get(key[:-1], ("missing", None))[0] != "40000" for key in entries):
    raise SystemExit("Unreachable or non-directory libc++ archive parent")
def tree(prefix):
    children = [(p[-1], mode, digest, p) for p, (mode, digest) in entries.items() if p[:-1] == prefix]
    data = b""
    for name, mode, digest, path in sorted(children, key=lambda x: (x[0] + ("/" if x[1] == "40000" else "")).encode()):
        if mode == "40000":
            digest = tree(path)
        data += mode.encode() + b" " + name.encode() + b"\0" + digest
    return hashlib.sha1(b"tree " + str(len(data)).encode() + b"\0" + data).digest()
actual = tree(()).hex()
if actual != expected:
    raise SystemExit(f"libc++ include Git tree mismatch: {actual}")
print(f"libc++ include Git tree verified: {actual} ({len(entries)} entries)")
PYVERIFY
if [[ ! -e lib/ntgcalls.lib ]]; then unzip -oq ntg-static.zip 'lib/*'; fi
if [[ ! -e webrtc/VERSIONS ]]; then unzip -oq webrtc.zip 'webrtc/include/*' 'webrtc/VERSIONS'; fi
if [[ ! -x clang/bin/clang-cl ]]; then mkdir -p clang; tar -xJf clang.tar.xz -C clang; fi
if [[ ! -e artifacts/include/boost/json.hpp ]]; then unzip -oq boost.zip 'artifacts/include/*'; fi
if [[ ! -e artifacts/include/libavcodec/avcodec.h ]]; then unzip -oq ffmpeg.zip '*include/*'; fi
if [[ ! -x xwin-0.10.0-x86_64-unknown-linux-musl/xwin ]]; then tar -xzf xwin.tar.gz; fi
if [[ ! -e libcxx/include/__config ]]; then mkdir -p libcxx/include; tar -xzf libcxx-include.tar.gz -C libcxx/include; fi
for spec in '__config_site fcac9dc8ea709997ab8b43af6c4e4e2a3674531c6f6303ca42eaf1e3fe189064' '__assertion_handler 6f9934bea04c9e23f264a82725925354274af6ca2651a1056a737f96a73d0193'; do
  read -r name digest <<<"$spec"
  if [[ ! -e libcxx/include/$name ]]; then curl --fail --location --retry 2 --max-time 180 "https://chromium.googlesource.com/chromium/src/buildtools.git/+/61df5d8b18e317ea9fbf5e55d86e865388200fca/third_party/libc++/$name?format=TEXT" | base64 -d >"libcxx/include/$name.part"; mv "libcxx/include/$name.part" "libcxx/include/$name"; fi
  echo "$digest  libcxx/include/$name" | sha256sum -c -
done
if [[ ! -e msvc/crt/include/crtversion.h ]]; then ./xwin-0.10.0-x86_64-unknown-linux-musl/xwin --cache-dir ./xwin-cache --crt-version 14.44.17.14 --sdk-version 10.0.26100 -t 90s --http-retry 1 splat --output ./msvc; fi
grep -q '_VC_CRT_MINOR_VERSION 44' msvc/crt/include/crtversion.h
[[ -d msvc/sdk/include/10.0.26100 ]]
echo "f13a203a89f72ee455c356f49275fef4de5b73b06dd93ed09196e581e992d8ea  $here/../ntgcalls-3.0.7-source.tar.gz" | sha256sum -c -
if [[ ! -d ntgcalls-3.0.7 ]]; then tar -xzf "$here/../ntgcalls-3.0.7-source.tar.gz"; fi
R=$build/ntgcalls-3.0.7; W=$build/webrtc/include
FLAGS=(/std:c++latest /O2 /MT /EHsc /GR /utf-8 /bigobj /DWIN32 /D_WINDOWS /D_WIN32_WINNT=0x0A00 /DNOMINMAX /DWIN32_LEAN_AND_MEAN /DUNICODE /D_UNICODE /DWEBRTC_WIN /D_LIBCPP_DISABLE_AVAILABILITY /D_LIBCPP_DISABLE_VISIBILITY_ANNOTATIONS /D_LIBCPP_HARDENING_MODE=_LIBCPP_HARDENING_MODE_EXTENSIVE /DBOOST_NO_CXX98_FUNCTION_BASE /DBOOST_ENABLED /DBOOST_ALL_NO_LIB /DBOOST_ASIO_NO_DEPRECATED /DRTC_ENABLE_H265 /DNDEBUG /DNTGCALLS_STATIC /I "$build/libcxx/include" /I "$R/ntgcalls/include" /I "$R/wrtc/include" /I "$W" /I "$W/third_party/abseil-cpp" /I "$W/third_party/boringssl/src/include" /I "$W/third_party/libyuv/include" /I "$W/third_party/zlib" /I "$build/artifacts/include" /imsvc "$build/msvc/crt/include" /imsvc "$build/msvc/sdk/include/ucrt" /imsvc "$build/msvc/sdk/include/shared" /imsvc "$build/msvc/sdk/include/um" /imsvc "$build/msvc/sdk/include/winrt")
./clang/bin/clang-cl "${FLAGS[@]}" /c "$(realpath --relative-to="$build" "$here/adapter.cpp")" /Foadapter.obj
./clang/bin/lld-link /DLL /MACHINE:X64 /OPT:REF /OPT:ICF /INCREMENTAL:NO /OUT:hadal_e2e.dll /LIBPATH:"$build/msvc/crt/lib/x86_64" /LIBPATH:"$build/msvc/sdk/lib/ucrt/x86_64" /LIBPATH:"$build/msvc/sdk/lib/um/x86_64" adapter.obj lib/ntgcalls.lib libcmt.lib libvcruntime.lib libucrt.lib kernel32.lib user32.lib gdi32.lib advapi32.lib ole32.lib oleaut32.lib winmm.lib ws2_32.lib strmiids.lib dmoguids.lib iphlpapi.lib msdmo.lib secur32.lib wmcodecdspuuid.lib d3d11.lib dxgi.lib dwmapi.lib shcore.lib bcrypt.lib ntdll.lib userenv.lib crypt32.lib version.lib shell32.lib comdlg32.lib mf.lib mfplat.lib mfuuid.lib mfreadwrite.lib uuid.lib propsys.lib avrt.lib dxguid.lib cfgmgr32.lib setupapi.lib psapi.lib
sha256sum hadal_e2e.dll | awk '{print $1}' > hadal_e2e.sha256
stat -c '%s' hadal_e2e.dll > hadal_e2e.size
printf 'Built %s/hadal_e2e.dll. For a replacement, copy it with .sha256 and .size into Hadal-Source/native and rebuild Hadal.\n' "$build"
