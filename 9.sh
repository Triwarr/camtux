export PATH="$REPO/ff:/usr/local/bin:/opt/homebrew/bin:$HOME/.cargo/bin:$PATH"
shot() { sleep ${2:-0.4}; screencapture -x "$OUT/$1.png" && sips -s format jpeg -s formatOptions 70 "$OUT/$1.png" --out "$OUT/$1.jpg" >/dev/null && rm "$OUT/$1.png"; }
open -a CamTux; sleep 5; cliclick c:343,78; shot r1 3; cliclick c:300,500 ; shot r2 2
osascript -e 'tell application "System Events" to get name of first process whose frontmost is true'
