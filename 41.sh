export PATH="$REPO/ff:/usr/local/bin:/opt/homebrew/bin:$HOME/.cargo/bin:$PATH"
shot() { sleep ${2:-0.4}; screencapture -x "$OUT/$1.png" && sips -s format jpeg -s formatOptions 70 "$OUT/$1.png" --out "$OUT/$1.jpg" >/dev/null && rm "$OUT/$1.png"; }
cd $REPO; rm packaging/macos/ffmpeg2.sh
(cargo test --release --no-run > test-build.log 2>&1 &) 
open /Applications/CamTux.app; sleep 5
cliclick c:663,89; shot rec 3
cliclick kd:cmd t:, ku:cmd
osascript -e 'tell application "System Events" to get name of every process whose background only is false'
