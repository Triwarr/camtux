export PATH="$REPO/ff:/usr/local/bin:/opt/homebrew/bin:$HOME/.cargo/bin:$PATH"
shot() { sleep ${2:-0.4}; screencapture -x "$OUT/$1.png" && sips -s format jpeg -s formatOptions 70 "$OUT/$1.png" --out "$OUT/$1.jpg" >/dev/null && rm "$OUT/$1.png"; }
. ~/h.sh
osascript -e 'tell application "System Events" to get name of first process whose frontmost is true'
osascript -e 'tell application "System Events" to tell process "camtux" to get {name, value of attribute "AXMain", value of attribute "AXFocused"} of every window'
osascript -e 'tell application "System Events" to tell process "camtux" to get value of attribute "AXFocusedWindow"'
ps -o pid,%cpu,stat,time -p $(pgrep -x camtux)
sample camtux 1 -mayDie 2>/dev/null | grep -A25 "Call graph" | cut -c1-150
k 115; shot o1 1.5
cliclick c:640,970 w:100 c:1200,740; shot o2 1
k 115; shot o3 1.5
