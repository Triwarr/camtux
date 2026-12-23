export PATH="$REPO/ff:/usr/local/bin:/opt/homebrew/bin:$HOME/.cargo/bin:$PATH"
shot() { sleep ${2:-0.4}; screencapture -x "$OUT/$1.png" && sips -s format jpeg -s formatOptions 70 "$OUT/$1.png" --out "$OUT/$1.jpg" >/dev/null && rm "$OUT/$1.png"; }
osascript -e 'tell application "Dock" to activate' 2>&1; osascript -e 'tell application "System Events" to get name of every UI element of list 1 of process "Dock"' 2>&1
osascript -e 'tell application "System Events" to get {name, background only, frontmost} of process "camtux"' 2>&1
osascript -e 'tell application "System Events" to get name of every menu bar item of menu bar 1 of process "camtux"' 2>&1
cliclick c:80,15; shot menu 1; cliclick kp:esc
(ffmpeg -v error -y -f avfoundation -i ":BlackHole 2ch" -t 15 $OUT/p1.wav </dev/null) &
sleep 1.5; cliclick c:815,612
shot play1 0.3; shot play2 0.8; shot play3 2; shot play4 4; shot play5 5
sleep 1; uptime
