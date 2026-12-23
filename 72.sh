export PATH="$REPO/ff:/usr/local/bin:/opt/homebrew/bin:$HOME/.cargo/bin:$PATH"
shot() { sleep ${2:-0.4}; screencapture -x "$OUT/$1.png" && sips -s format jpeg -s formatOptions 70 "$OUT/$1.png" --out "$OUT/$1.jpg" >/dev/null && rm "$OUT/$1.png"; }
. ~/h.sh
osascript -e 'tell application "System Events" to get name of first process whose frontmost is true'
lsappinfo front; lsappinfo info -only name $(lsappinfo front)
osascript -e 'tell application "System Events" to get name of every process whose background only is false'
k 115; shot q1 1
open -a CamTux; shot q2 1.5; k 115; shot q3 1
cliclick c:1300,770; shot q4 1; k 115; shot q5 1
