#!/bin/bash
# Builds the ffmpeg and ffprobe that go into CamTux.app, for both kinds of
# Mac, from source: only what CamTux uses, everything inside, nothing to
# install.
#
#   packaging/macos/ffmpeg.sh sources SRC_DIR     (on any system)
#   packaging/macos/ffmpeg.sh build SRC_DIR OUT_DIR
#
# The first needs git, curl, autoconf, automake and libtool; the second
# Xcode's command line tools, nasm, cmake, meson, ninja and pkg-config.
set -euo pipefail

if [ "$1" = sources ]; then
  mkdir -p "$2"; cd "$2"
  : > SOURCES.txt
  get() { # name, address, tag
    git clone -q --depth 1 --branch "$3" "$2" "$1"
    echo "$1 $3 $(git -C "$1" rev-parse HEAD) $2" >> SOURCES.txt
  }
  get ffmpeg https://github.com/FFmpeg/FFmpeg.git n8.1.4
  get x264 https://github.com/mirror/x264.git stable
  get libvpx https://github.com/webmproject/libvpx.git v1.15.2
  get opus https://github.com/xiph/opus.git v1.5.2
  get ogg https://github.com/xiph/ogg.git v1.3.6
  get vorbis https://github.com/xiph/vorbis.git v1.3.7
  get zimg https://github.com/sekrit-twc/zimg.git release-3.0.6
  get dav1d https://github.com/videolan/dav1d.git 1.5.3
  curl -fsSL --retry 3 -o lame.tgz https://downloads.sourceforge.net/project/lame/lame/3.100/lame-3.100.tar.gz
  echo "ddfe36cab873794038ae2c1210557ad34857a4b6bdc515785d1da9e175b1da1e  lame.tgz" | (sha256sum -c 2>/dev/null || shasum -a 256 -c)
  mkdir lame && tar xzf lame.tgz -C lame --strip-components 1 && rm lame.tgz
  echo "lame 3.100 https://sourceforge.net/projects/lame/files/lame/3.100/" >> SOURCES.txt
  (cd zimg && git submodule -q update --init --depth 1 && touch install-sh ltmain.sh && ./autogen.sh)
  # (lame's own are too old to know Apple's chips)
  cp "$(find zimg -name config.sub | head -1)" "$(find zimg -name config.guess | head -1)" lame/
  cat SOURCES.txt
  exit 0
fi

SRC=$(cd "$2" && pwd)
OUT=$(mkdir -p "$3" && cd "$3" && pwd)
WORK=${WORK:-$(dirname "$SRC")/ffmpeg-work}
export MACOSX_DEPLOYMENT_TARGET=14.0
JOBS=$(sysctl -n hw.ncpu)
mkdir -p "$WORK"
cd "$SRC"

build() {
  local ARCH=$1 P=$WORK/$1
  local HOST=x86_64-apple-darwin CPU=x86_64
  [ "$ARCH" = arm64 ] && HOST=aarch64-apple-darwin CPU=aarch64
  local B=$WORK/build-$ARCH
  rm -rf "$B"; mkdir -p "$P" "$B"
  local FL="-arch $ARCH -mmacosx-version-min=$MACOSX_DEPLOYMENT_TARGET"
  export PKG_CONFIG_PATH=$P/lib/pkgconfig PKG_CONFIG_LIBDIR=$P/lib/pkgconfig
  local CM=(-G Ninja -DCMAKE_BUILD_TYPE=Release -DCMAKE_INSTALL_PREFIX="$P" -DCMAKE_INSTALL_LIBDIR=lib -DBUILD_SHARED_LIBS=OFF -DCMAKE_SYSTEM_NAME=Darwin -DCMAKE_SYSTEM_PROCESSOR="$ARCH" -DCMAKE_OSX_ARCHITECTURES="$ARCH" -DCMAKE_POLICY_VERSION_MINIMUM=3.5 -DCMAKE_PREFIX_PATH="$P" -DCMAKE_FIND_FRAMEWORK=NEVER)

  echo "== $ARCH: x264"
  # (on Intel the assembler is nasm, which doesn't know clang's options)
  local AS=(); [ "$ARCH" = arm64 ] && AS=(--extra-asflags="$FL")
  (mkdir "$B/x264" && cd "$B/x264" && CC="clang" "$SRC/x264/configure" --prefix="$P" --host=$HOST --enable-static --enable-pic --disable-cli --disable-opencl --extra-cflags="$FL" "${AS[@]+"${AS[@]}"}" --extra-ldflags="$FL" && make -s -j"$JOBS" && make -s install) > "$B/x264.log" 2>&1 || { tail -40 "$B/x264.log"; exit 1; }
  echo "== $ARCH: libvpx"
  local VT=x86_64-darwin23-gcc; [ "$ARCH" = arm64 ] && VT=arm64-darwin23-gcc
  (mkdir "$B/vpx" && cd "$B/vpx" && CC="clang" CXX="clang++" "$SRC/libvpx/configure" --target=$VT --prefix="$P" --enable-static --disable-shared --enable-pic --disable-examples --disable-tools --disable-docs --disable-unit-tests --enable-vp9-highbitdepth --extra-cflags="$FL" --extra-cxxflags="$FL" && make -s -j"$JOBS" && make -s install) > "$B/vpx.log" 2>&1 || { tail -40 "$B/vpx.log"; exit 1; }
  for l in ogg opus vorbis; do
    echo "== $ARCH: $l"
    local X=(-DBUILD_TESTING=OFF); [ $l = opus ] && X=(-DOPUS_BUILD_PROGRAMS=OFF -DOPUS_BUILD_TESTING=OFF)
    (cmake -S "$l" -B "$B/$l" "${CM[@]}" "${X[@]}" && cmake --build "$B/$l" && cmake --install "$B/$l") > "$B/$l.log" 2>&1 || { tail -40 "$B/$l.log"; exit 1; }
  done
  echo "== $ARCH: lame"
  (mkdir "$B/lame" && cd "$B/lame" && CC="clang $FL" CFLAGS="-O3" "$SRC/lame/configure" --host=$HOST --prefix="$P" --enable-static --disable-shared --disable-frontend --disable-decoder --disable-gtktest && make -s -j"$JOBS" && make -s install) > "$B/lame.log" 2>&1 || { tail -40 "$B/lame.log"; exit 1; }
  echo "== $ARCH: zimg"
  (mkdir "$B/zimg" && cd "$B/zimg" && CC="clang $FL" CXX="clang++ $FL" CFLAGS=-O2 CXXFLAGS=-O2 "$SRC/zimg/configure" --host=$HOST --prefix="$P" --enable-static --disable-shared && make -s -j"$JOBS" && make -s install) > "$B/zimg.log" 2>&1 || { tail -40 "$B/zimg.log"; exit 1; }
  echo "== $ARCH: dav1d"
  cat > "$B/cross.txt" <<E
[binaries]
c = 'clang'
cpp = 'clang++'
objc = 'clang'
ar = 'ar'
strip = 'strip'
pkg-config = 'pkg-config'
nasm = 'nasm'
[host_machine]
system = 'darwin'
cpu_family = '$CPU'
cpu = '$CPU'
endian = 'little'
[built-in options]
c_args = ['-arch', '$ARCH', '-mmacosx-version-min=$MACOSX_DEPLOYMENT_TARGET']
c_link_args = ['-arch', '$ARCH', '-mmacosx-version-min=$MACOSX_DEPLOYMENT_TARGET']
E
  (meson setup "$B/dav1d" dav1d --cross-file "$B/cross.txt" --prefix="$P" --libdir=lib --buildtype=release --default-library=static -Denable_tools=false -Denable_tests=false && ninja -C "$B/dav1d" install) > "$B/dav1d.log" 2>&1 || { tail -40 "$B/dav1d.log"; exit 1; }

  echo "== $ARCH: ffmpeg"
  local CROSS=(); [ "$(uname -m)" != "$ARCH" ] && CROSS=(--enable-cross-compile)
  (mkdir "$B/ffmpeg" && cd "$B/ffmpeg" && "$SRC/ffmpeg/configure" --prefix="$P" --arch="$CPU" --target-os=darwin "${CROSS[@]+"${CROSS[@]}"}" \
    --cc=clang --cxx=clang++ --extra-cflags="$FL -I$P/include" --extra-ldflags="$FL -L$P/lib" --extra-libs="-lc++ -liconv" --pkg-config=pkg-config --pkg-config-flags=--static \
    --enable-gpl --enable-version3 --disable-autodetect --disable-network --disable-doc --disable-debug --disable-ffplay --enable-pic \
    --enable-avfoundation --enable-coreimage --enable-videotoolbox --enable-audiotoolbox --enable-zlib --enable-bzlib --enable-iconv \
    --enable-libx264 --enable-libvpx --enable-libopus --enable-libvorbis --enable-libmp3lame --enable-libzimg --enable-libdav1d \
    && make -s -j"$JOBS" ffmpeg ffprobe) > "$B/ffmpeg.log" 2>&1 || { tail -60 "$B/ffmpeg.log"; tail -30 "$B/ffmpeg/ffbuild/config.log" || true; exit 1; }
  strip "$B/ffmpeg/ffmpeg" "$B/ffmpeg/ffprobe"
}

build arm64
build x86_64
for t in ffmpeg ffprobe; do
  lipo -create "$WORK/build-arm64/ffmpeg/$t" "$WORK/build-x86_64/ffmpeg/$t" -output "$OUT/$t"
  codesign --force --sign - "$OUT/$t"
done
cp "$SRC/ffmpeg/COPYING.GPLv3" "$OUT/FFMPEG-LICENSE.txt"
cp "$SRC/SOURCES.txt" "$OUT/"
# nothing from Homebrew may have slipped in
if otool -L "$OUT/ffmpeg" "$OUT/ffprobe" | grep -E "/opt/homebrew|/usr/local"; then echo "not self-contained"; exit 1; fi
ls -la "$OUT"
