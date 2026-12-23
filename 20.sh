export PATH="$REPO/ff:/usr/local/bin:/opt/homebrew/bin:$HOME/.cargo/bin:$PATH"
shot() { sleep ${2:-0.4}; screencapture -x "$OUT/$1.png" && sips -s format jpeg -s formatOptions 70 "$OUT/$1.png" --out "$OUT/$1.jpg" >/dev/null && rm "$OUT/$1.png"; }
spctl --status; csrutil status
xattr -l $REPO/dist/*.dmg
mkdir -p ~/Downloads; cp $REPO/dist/CamTux-0.11.0-macos.dmg ~/Downloads/
xattr -w com.apple.quarantine "0083;$(printf %x $(date +%s));Safari;$(uuidgen)" ~/Downloads/CamTux-0.11.0-macos.dmg
for s in ScreenCapture Microphone AudioCapture Camera Accessibility SystemPolicyAllFiles; do tccutil reset $s com.triwarr.camtux; done
ls -la ~/Library/Application\ Support/ | grep -i camtux; ls -la ~/.config 2>/dev/null; defaults read com.triwarr.camtux 2>&1 | head
open ~/Downloads/CamTux-0.11.0-macos.dmg
shot dmg1 5
ls -la /Volumes /Volumes/CamTux*
