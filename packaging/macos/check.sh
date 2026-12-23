#!/bin/bash
# Checks the disk image the way a person uses it: install, start, start
# again, update, quit.   packaging/macos/check.sh DIST_DIR SHOTS_DIR
set -euo pipefail
cd "$(dirname "$0")/../.."
DIST=$1 SHOTS=$2
V=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
DMG=$DIST/CamTux-$V-macos.dmg APP=/Applications/CamTux.app
mkdir -p "$SHOTS"
shot() { screencapture -x "$SHOTS/$1.png" || true; }
running() { pgrep -f "$APP/Contents/MacOS/camtux" | wc -l | tr -d ' '; }
die() { echo "FAILED: $*"; shot failed; exit 1; }

M=$(mktemp -d)
hdiutil attach -nobrowse -readonly -mountpoint "$M" "$DMG" >/dev/null
ls -la "$M"
[ -L "$M/Applications" ] && [ -f "$M/First start.txt" ] || die "the disk image isn't complete"
rm -rf "$APP"; ditto "$M/CamTux.app" "$APP"
hdiutil detach "$M" >/dev/null

codesign --verify --deep --strict "$APP" || die signature
C=$APP/Contents/MacOS
for b in camtux ffmpeg ffprobe; do
  a=$(lipo -archs "$C/$b"); echo "$b: $a"
  [[ $a == *arm64* && $a == *x86_64* ]] || die "$b isn't for both kinds of Mac"
  for k in arm64 x86_64; do
    # nothing from this machine: only what every macOS has
    if otool -arch $k -L "$C/$b" | tail -n +2 | grep -vE '^[[:space:]]*(/System/Library/|/usr/lib/)'; then die "$b ($k) needs a library that isn't in the app"; fi
    v=$(otool -arch $k -l "$C/$b" | awk '/minos/ {print $2; exit}'); echo "  $k: macOS $v"
    [ "$(printf '%s\n14.2\n' "$v" | sort -V | tail -1)" = 14.2 ] || die "$b ($k) needs macOS $v"
  done
done
"$C/camtux" --version | grep "CamTux $V" || die version
"$C/ffmpeg" -hide_banner -v error -f lavfi -i testsrc=d=1 -f lavfi -i sine=d=1 -c:v libx264 -c:a aac -y /tmp/check.mp4 || die ffmpeg
"$C/ffprobe" -v error -show_entries format=duration -of csv=p=0 /tmp/check.mp4

open "$APP"; sleep 10; shot started
[ "$(running)" = 1 ] || die "CamTux doesn't keep running ($(running))"
"$C/camtux" & sleep 5
[ "$(running)" = 1 ] || die "a second CamTux opened"
osascript -e 'tell application id "com.triwarr.camtux" to quit' || true
sleep 3
[ "$(running)" = 0 ] || die "CamTux doesn't quit"
sleep 4; if pgrep -lx 'ffmpeg|ffprobe' || pgrep -lf camtux-keeper; then die "CamTux left something running"; fi

# it updates itself, and only with the right checksum
python3 packaging/test-feed.py "$DIST" 8765 & F1=$!
python3 packaging/test-feed.py "$DIST" 8766 bad & F2=$!
trap 'kill $F1 $F2 2>/dev/null || true' EXIT
for p in 8765 8766; do curl -s --retry 60 --retry-delay 1 --retry-connrefused -o /dev/null "http://127.0.0.1:$p/latest" || die "the test feed doesn't answer"; done
export CAMTUX_REC_TEST=1
T=$APP/Contents/Resources/LICENSE.txt
rm "$T"
if CAMTUX_UPDATE_URL=http://127.0.0.1:8766/latest "$C/camtux" --update; then die "accepted a wrong checksum"; fi
[ ! -e "$T" ] || die "installed a bad download"
CAMTUX_UPDATE_URL=http://127.0.0.1:8765/latest "$C/camtux" --update || die update
[ -e "$T" ] || die "the update did nothing"
codesign --verify --deep --strict "$APP" || die "signature after the update"
[ -z "$(ls -A /Applications | grep -E '^\.CamTux')" ] || die "the update left files behind"
open "$APP"; sleep 6; shot updated
[ "$(running)" = 1 ] || die "the updated CamTux doesn't run"
osascript -e 'tell application id "com.triwarr.camtux" to quit' || true
echo "All good."
