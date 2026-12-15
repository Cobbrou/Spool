#!/usr/bin/env bash
# Builds the FFmpeg that Spool links and ships (ADR-0015): shared libraries
# with only what Spool uses (H.264, HEVC and AV1 through NVENC, AMF, QSV, plus
# x264 fallback, AAC, MP4), so that its complete corresponding source is the
# five archives below. In an MSYS2 UCRT64 shell:
#
#   pacman -S --needed make nasm diffutils zip mingw-w64-ucrt-x86_64-{gcc,cmake,ninja,pkgconf}
#   tools/build-ffmpeg.sh <output folder>
#
# writes to the output folder:
#   - ffmpeg-<version>-win64.zip: DLLs and import libraries (bin/, lib/),
#     headers (include/) and licenses (licenses/), the layout that
#     tools/fetch-ffmpeg.ps1 installs in .ffmpeg/;
#   - ffmpeg-<version>-source.tar: the source archives and this script,
#     attached to every Spool release (GPL).
#
# The ffmpeg.yml workflow runs it and publishes both as a GitHub release.
set -euo pipefail

# Bump BUILD when the build changes but the sources do not.
FFMPEG=8.1.4
BUILD=2
VERSION="$FFMPEG-spool$BUILD"
X264=b35605ace3ddf7c1a5d67a2eb553f034aef41d55 # stable branch
NVENC=12.1.14.1 # oldest that FFmpeg 8.1 accepts: NVIDIA drivers 531.61+
AMF=1.5.3
VPL=2.17.0

SOURCES=(
  "ffmpeg-$FFMPEG.tar.xz https://ffmpeg.org/releases/ffmpeg-$FFMPEG.tar.xz 8155bdaf6640bfcec206d543a152832d1737a225eb64edf7d9e4f912f0f04bac"
  "x264-$X264.tar.bz2 https://code.videolan.org/videolan/x264/-/archive/$X264/x264-$X264.tar.bz2 6eeb82934e69fd51e043bd8c5b0d152839638d1ce7aa4eea65a3fedcf83ff224"
  "nv-codec-headers-$NVENC.tar.gz https://github.com/FFmpeg/nv-codec-headers/releases/download/n$NVENC/nv-codec-headers-$NVENC.tar.gz 043e46265517855f13bcb98b3a225b2761b2a83983b1645fa1d05876f1c3a781"
  "AMF-headers-v$AMF.tar.gz https://github.com/GPUOpen-LibrariesAndSDKs/AMF/releases/download/v$AMF/AMF-headers-v$AMF.tar.gz 0f521ad98041f8001147cded4a660127f18b1c27a801a5cd691bda1fa48381be"
  "libvpl-$VPL.tar.gz https://github.com/intel/libvpl/archive/refs/tags/v$VPL.tar.gz 4de3e2faf1e8307fb282e4a43f443191810f6a6b0a484fffa7995ba1c814c6ec"
)

script=$(realpath "${BASH_SOURCE[0]}")
out=$(mkdir -p "${1:?usage: tools/build-ffmpeg.sh <output folder>}" && cd "$1" && pwd)
work=$(mktemp -d)
prefix="$work/prefix"
export PKG_CONFIG_PATH="$prefix/lib/pkgconfig"
jobs=$(nproc)

mkdir -p "$work/sources" "$prefix/include"
cd "$work"
for source in "${SOURCES[@]}"; do
  read -r name url sha <<<"$source"
  curl -fsSL --retry 3 -o "sources/$name" "$url"
  echo "$sha  sources/$name" | sha256sum -c --quiet
  tar xf "sources/$name"
done

make -C "nv-codec-headers-$NVENC" install PREFIX="$prefix"
cp -r "amf-headers-v$AMF/AMF" "$prefix/include/"

# libvpl redefines wcscpy_s for old MSVC versions, and for GCC by mistake,
# which then clashes with MinGW's own.
sed -i 's/^#if _MSC_VER < 1400$/#if defined(_MSC_VER) \&\& _MSC_VER < 1400/' \
  "libvpl-$VPL/libvpl/src/windows/mfx_dispatcher_defs.h"
cmake -S "libvpl-$VPL" -B vpl -G Ninja -DCMAKE_BUILD_TYPE=Release \
  -DCMAKE_INSTALL_PREFIX="$prefix" -DBUILD_SHARED_LIBS=OFF \
  -DBUILD_EXAMPLES=OFF -DBUILD_TESTS=OFF -DINSTALL_EXAMPLES=OFF
cmake --build vpl
cmake --install vpl
# The static dispatcher is C++, which its pkg-config file forgets.
sed -i 's/^Libs.private:.*/Libs.private: -lstdc++/' "$prefix/lib/pkgconfig/vpl.pc"

(cd "x264-$X264" &&
  ./configure --prefix="$prefix" --enable-static --disable-cli --enable-pic &&
  make -j"$jobs" && make install)

# Everything off but what Spool calls, and the MP4 demuxer its tests read
# clips back with: a smaller attack surface, smaller DLLs and no other
# library to give the source of.
(cd "ffmpeg-$FFMPEG" &&
  ./configure --prefix="$prefix" --enable-gpl --enable-shared --disable-static \
    --disable-programs --disable-doc --disable-network \
    --disable-autodetect --disable-everything \
    --enable-w32threads --enable-d3d11va \
    --enable-ffnvcodec --enable-nvenc --enable-amf --enable-libvpl --enable-libx264 \
    --enable-encoder=aac,libx264,h264_nvenc,h264_amf,h264_qsv,hevc_nvenc,hevc_amf,hevc_qsv,av1_nvenc,av1_amf,av1_qsv \
    --enable-muxer=mp4 --enable-protocol=file \
    --enable-demuxer=mov --enable-parser=h264,hevc,av1,aac \
    --pkg-config-flags=--static --extra-ldflags=-static &&
  make -j"$jobs" && make install)

package="$work/ffmpeg-$VERSION-win64"
mkdir -p "$package/bin" "$package/lib" "$package/include" "$package/licenses"
cp "$prefix"/bin/av*.dll "$prefix"/bin/sw*.dll "$package/bin/"
cp "$prefix"/lib/av*.lib "$prefix"/lib/sw*.lib "$package/lib/" 2>/dev/null ||
  cp "$prefix"/bin/av*.lib "$prefix"/bin/sw*.lib "$package/lib/"
cp -r "$prefix"/include/lib{av,sw}* "$package/include/"

licenses="$package/licenses"
cp "ffmpeg-$FFMPEG/LICENSE.md" "$licenses/FFmpeg.md"
cp "ffmpeg-$FFMPEG/COPYING.GPLv2" "$licenses/GPL-2.0.txt"
cp "x264-$X264/COPYING" "$licenses/x264.txt"
cp "libvpl-$VPL/LICENSE" "$licenses/libvpl.txt"
# The NVENC and AMF headers carry their MIT license in their first comment.
sed -n '1,/\*\//p' "$prefix/include/ffnvcodec/nvEncodeAPI.h" >"$licenses/nv-codec-headers.txt"
sed -n '1,/\*\//p' "$prefix/include/AMF/core/Factory.h" >"$licenses/AMF.txt"
cat >"$licenses/README.txt" <<EOF
FFmpeg $FFMPEG, built for Spool by tools/build-ffmpeg.sh ($VERSION).

FFmpeg is licensed under the GNU General Public License, version 2 or
later (GPL-2.0.txt, FFmpeg.md): it is built with --enable-gpl and contains
x264 (GPL-2.0-or-later, x264.txt), the libvpl dispatcher (MIT, libvpl.txt)
and the NVENC and AMF headers (MIT, nv-codec-headers.txt, AMF.txt).

Their complete corresponding source code is the file
ffmpeg-$VERSION-source.tar attached to every Spool release:
https://github.com/Cobbrou/Spool/releases
EOF

cp "$script" sources/
tar cf "$out/ffmpeg-$VERSION-source.tar" -C sources .
rm -f "$out/ffmpeg-$VERSION-win64.zip"
(cd "$package" && zip -qr "$out/ffmpeg-$VERSION-win64.zip" .)
rm -rf "$work"
echo "$out/ffmpeg-$VERSION-win64.zip"
echo "$out/ffmpeg-$VERSION-source.tar"
