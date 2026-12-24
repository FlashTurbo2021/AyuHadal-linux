#!/usr/bin/env bash
# GPL corresponding-source rebuild. All three original archives included.
# Run with MinGW-w64 GCC/GNU binutils, NASM, make, pkg-config in PATH.
set -euo pipefail
cd "$(dirname "$0")"
base="$(pwd)"; build="${1:-$base/build}"; jobs="${JOBS:-6}"
mkdir -p "$build"; build="$(cd "$build" && pwd)"; cd "$build"
(cd "$base" && sha256sum -c SHA256SUMS)
for src in ffmpeg-7.1.2.tar.xz libvpx-1.15.2.tar.gz x264-stable.tar.gz; do tar xf "$base/$src"; done
prefix="$build/install"; mkdir -p "$prefix"
cd "$build/x264-stable"
./configure --host=x86_64-w64-mingw32 --cross-prefix=x86_64-w64-mingw32- --prefix="$prefix" --enable-static --disable-cli --disable-opencl --bit-depth=8
make -j"$jobs"; make install
cd "$build/libvpx-1.15.2"
CROSS=x86_64-w64-mingw32- ./configure --target=x86_64-win64-gcc --prefix="$prefix" --as=nasm --disable-examples --disable-tools --disable-docs --disable-unit-tests --disable-codecs --enable-vp9-decoder --enable-vp9-highbitdepth --disable-webm-io --disable-libyuv
make -j"$jobs"; make install
cd "$build/ffmpeg-7.1.2"
export PKG_CONFIG_LIBDIR="$prefix/lib/pkgconfig" PKG_CONFIG_PATH="$prefix/lib/pkgconfig"
./configure --target-os=mingw32 --arch=x86_64 --cross-prefix=x86_64-w64-mingw32- --enable-cross-compile --disable-autodetect --enable-gpl --enable-static --disable-shared --disable-debug --disable-doc --disable-programs --enable-ffmpeg --disable-network --disable-everything --enable-small --enable-libx264 --enable-libvpx --enable-decoder=libvpx_vp9,h264,hevc,vp8,vp9,av1,mpeg4,mpeg2video,mjpeg,wmv1,wmv2,wmv3,vc1,aac,aac_latm,mp3,opus,vorbis,flac,ac3,eac3,pcm_s16le,pcm_s24le,pcm_s32le,pcm_s16be,pcm_s24be,pcm_s32be,pcm_u8,pcm_f32le,pcm_f32be,pcm_f64le,pcm_f64be,wmav1,wmav2,alac,ape,wavpack,amrnb,amrwb,msmpeg4v1,msmpeg4v2,msmpeg4v3,theora,rv10,rv20,rv30,rv40 --enable-demuxer=mov,matroska,avi,asf,mpegts,ogg,wav,mp3,aac,flac,ac3,eac3,amr,aiff,ape,wv --enable-muxer=mp4,mov,rawvideo,null,wav --enable-parser=h264,hevc,vp8,vp9,av1,mpeg4video,mpegvideo,mjpeg,aac,aac_latm,mpegaudio,opus,vorbis,flac,ac3,vc1 --enable-encoder=libx264,aac,rawvideo,wrapped_avframe,pcm_s16le --enable-filter=fps,scale,pad,format,setsar,aformat,aresample,anull,null,trim,atrim,setpts,asetpts,transpose,hflip,vflip,rotate,crop --enable-protocol=file,pipe --enable-swscale --enable-swresample --pkg-config=pkg-config --pkg-config-flags=--static --extra-cflags="-I$prefix/include" --extra-ldflags="-static -static-libgcc -L$prefix/lib"
make -j"$jobs" ffmpeg.exe
x86_64-w64-mingw32-strip ffmpeg.exe
sha256sum ffmpeg.exe
