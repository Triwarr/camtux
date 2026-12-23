export PATH="$REPO/ff:/usr/local/bin:/opt/homebrew/bin:$HOME/.cargo/bin:$PATH"
shot() { sleep ${2:-0.4}; screencapture -x "$OUT/$1.png" && sips -s format jpeg -s formatOptions 70 "$OUT/$1.png" --out "$OUT/$1.jpg" >/dev/null && rm "$OUT/$1.png"; }
pkill -x camtux; sleep 1; open -a CamTux ~/t/photo.heic; sleep 10
osascript -e 'tell application "System Events" to get name of first process whose frontmost is true'
for i in 1 2 3; do osascript -e 'tell application "System Events" to keystroke "d" using command down'; shot d$i 2; done
