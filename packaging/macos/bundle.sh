#!/bin/bash
# Puts CamTux.app and its disk image together.
#
#   packaging/macos/bundle.sh CAMTUX_BINARY FFMPEG_DIR DIST_DIR
set -euo pipefail
cd "$(dirname "$0")/../.."
BIN=$1 FF=$2 DIST=$3
V=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
mkdir -p "$DIST"
S=$(mktemp -d)
A=$S/CamTux.app
mkdir -p "$A/Contents/MacOS" "$A/Contents/Resources"
sed "s/@VERSION@/$V/g" packaging/macos/Info.plist > "$A/Contents/Info.plist"
plutil -lint "$A/Contents/Info.plist"
printf 'APPL????' > "$A/Contents/PkgInfo"
cp "$BIN" "$A/Contents/MacOS/camtux"
cp "$FF/ffmpeg" "$FF/ffprobe" "$A/Contents/MacOS/"
chmod 755 "$A/Contents/MacOS/"*
cp LICENSE "$A/Contents/Resources/LICENSE.txt"
cp "$FF/FFMPEG-LICENSE.txt" "$A/Contents/Resources/"
cp "$FF/SOURCES.txt" "$A/Contents/Resources/FFMPEG-SOURCES.txt"
# the icon, in every size (Mac icons leave some air around them)
I=$S/CamTux.iconset
mkdir "$I"
for s in 16 32 128 256 512; do
  sips -z $s $s assets/icons/camtux-1024.png --out "$I/icon_${s}x$s.png" >/dev/null
  sips -z $((s * 2)) $((s * 2)) assets/icons/camtux-1024.png --out "$I/icon_${s}x$s@2x.png" >/dev/null
done
iconutil -c icns "$I" -o "$A/Contents/Resources/CamTux.icns"
rm -r "$I"
# (signed by nobody in particular: enough for macOS to run it. With a
# certificate of our own, see tools/mac-signing-key.sh, macOS also knows the
# next version as the same program)
SIGN=(--sign -)
if [ -n "${MAC_SIGN_P12:-}" ]; then
  K=$(mktemp -d)
  CHAIN=$K/sign.keychain-db
  WAS=$(security list-keychains -d user | tr -d '"' | xargs)
  trap 'security list-keychains -d user -s $WAS; security delete-keychain "$CHAIN" 2>/dev/null || true; rm -rf "$K"' EXIT
  security create-keychain -p "$MAC_SIGN_PASSWORD" "$CHAIN"
  security unlock-keychain -p "$MAC_SIGN_PASSWORD" "$CHAIN"
  printf %s "$MAC_SIGN_P12" | base64 -D > "$K/sign.p12"
  security import "$K/sign.p12" -k "$CHAIN" -P "$MAC_SIGN_PASSWORD" -T /usr/bin/codesign >/dev/null
  security set-key-partition-list -S apple-tool:,apple:,codesign: -s -k "$MAC_SIGN_PASSWORD" "$CHAIN" >/dev/null
  security list-keychains -d user -s "$CHAIN" $WAS
  WHO=$(security find-identity -p codesigning "$CHAIN" | sed -n 's/^ *1) \([0-9A-F]*\).*/\1/p' | head -1)
  [ -n "$WHO" ] || { echo "the certificate can't be used"; exit 1; }
  SIGN=(--sign "$WHO" --keychain "$CHAIN" --timestamp=none)
fi
for t in ffmpeg ffprobe; do codesign --force "${SIGN[@]}" "$A/Contents/MacOS/$t"; done
codesign --force "${SIGN[@]}" --identifier com.triwarr.camtux "$A"
codesign -d -r- "$A" 2>&1 | grep designated
codesign --verify --deep --strict "$A"
ln -s /Applications "$S/Applications"
cp "packaging/macos/First start.txt" "$S/"
# (only how its window looks: an image without it works as well)
python3 -m venv "$S.venv" && "$S.venv/bin/pip" -q install ds_store && "$S.venv/bin/python" packaging/macos/layout.py "$S" || echo "no layout"
rm -rf "$S.venv"
D="$DIST/CamTux-$V-macos.dmg"
rm -f "$D"
for i in 1 2 3 4 5; do hdiutil create -volname "CamTux $V" -srcfolder "$S" -format UDZO -imagekey zlib-level=9 -ov "$D" && break; sleep 5; done
rm -rf "$S"
ls -la "$D"
