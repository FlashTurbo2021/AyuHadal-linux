# Upstream provenance and local modifications

Samsung rlottie, exact source revision
[ea06d2f29ba01b8d06c00a838d107f5e484ae59b](https://github.com/Samsung/rlottie/tree/ea06d2f29ba01b8d06c00a838d107f5e484ae59b).
Source archived from official GitHub codeload. Upstream COPYING describes MIT
and individual dependency licenses; all files in upstream licenses/ retained.
Only decoder source, public headers and build files are included; upstream
examples/demo artwork aren't shipped.

Local changes:
- CMake uses MinGW-compatible shlwapi name and omits the examples subdirectory.
- Dedicated exported raw DEFLATE function hadal_tgs_inflate, using upstream
  miniz, enforces input/output bounds, exact consumed bytes and gzip CRC.
- VImageLoader::load always returns no image (TGS is vector-only); no local or
  embedded raster resource loads, no dynamic image-loader plugin.
- Linux version script exports the new function for the native host fixture.

Built with GNU MinGW-w64 G++ 14.0, using CMake MinSizeRel, SHARED decoder,
LOTTIE_MODULE/THREAD/CACHE/TEST all OFF. Runtimes statically linked; only
Windows KERNEL32.dll, msvcrt.dll, SHLWAPI.dll imported. Run
tools/build-rlottie.sh from the Hadal project root to rebuild and update
the compiled-in pin. The exact shipped binary hash and size are in native/.
Source release archive includes this vendor directory for reproducibility.

The GNU GCC runtime is distributed under the GCC Runtime Library Exception
to GPLv3; source and license information:
https://gcc.gnu.org/onlinedocs/libstdc++/manual/license.html
https://www.gnu.org/licenses/gcc-exception-3.1.html
