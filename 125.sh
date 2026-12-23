export PATH="$REPO/ff:/usr/local/bin:/opt/homebrew/bin:$HOME/.cargo/bin:$PATH"
shot() { sleep ${2:-0.4}; screencapture -x "$OUT/$1.png" && sips -s format jpeg -s formatOptions 70 "$OUT/$1.png" --out "$OUT/$1.jpg" >/dev/null && rm "$OUT/$1.png"; }
cliclick kp:esc; sleep 1; cliclick c:600,890; shot d0 1
osascript -e 'tell application "System Events" to keystroke "d" using command down'; shot d1 2
osascript -e 'tell application "System Events" to key code 2 using command down'; shot d2 2
osascript -e 'tell application "System Events" to key code 51 using shift down'; shot d3 2
