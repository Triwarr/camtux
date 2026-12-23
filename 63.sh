export PATH="$REPO/ff:/usr/local/bin:/opt/homebrew/bin:$HOME/.cargo/bin:$PATH"
shot() { sleep ${2:-0.4}; screencapture -x "$OUT/$1.png" && sips -s format jpeg -s formatOptions 70 "$OUT/$1.png" --out "$OUT/$1.jpg" >/dev/null && rm "$OUT/$1.png"; }
mkdir -p ~/t
cliclick c:830,550
shot d1 3
osascript -e 'tell application "System Events" to keystroke "g" using {command down, shift down}'
shot d2 1.5
cliclick t:"$HOME/t/" w:500 kp:return
shot d3 1.5
