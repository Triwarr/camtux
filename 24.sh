export PATH="$REPO/ff:/usr/local/bin:/opt/homebrew/bin:$HOME/.cargo/bin:$PATH"
shot() { sleep ${2:-0.4}; screencapture -x "$OUT/$1.png" && sips -s format jpeg -s formatOptions 70 "$OUT/$1.png" --out "$OUT/$1.jpg" >/dev/null && rm "$OUT/$1.png"; }
T(){ perl -e 'alarm shift; exec @ARGV' "$@"; echo "[$? $(date +%S)]"; }
T 8 osascript -e 'tell application "System Events" to get {name, background only, frontmost} of process "camtux"' 2>&1
T 8 osascript -e 'tell application "System Events" to get name of every menu bar item of menu bar 1 of process "camtux"' 2>&1
T 8 osascript -e 'tell application "System Events" to get name of every UI element of list 1 of process "Dock"' 2>&1
T 8 cliclick c:80,15; shot menu 1; T 5 cliclick kp:esc
date
pgrep -lf osascript
