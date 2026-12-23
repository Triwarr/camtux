export PATH="$REPO/ff:/usr/local/bin:/opt/homebrew/bin:$HOME/.cargo/bin:$PATH"
shot() { sleep ${2:-0.4}; screencapture -x "$OUT/$1.png" && sips -s format jpeg -s formatOptions 70 "$OUT/$1.png" --out "$OUT/$1.jpg" >/dev/null && rm "$OUT/$1.png"; }
T(){ perl -e 'alarm shift; exec @ARGV' "$@"; echo "[$?]"; }
open -a TextEdit; shot te 5; ps aux | grep -i "Dock.app" | head -3; T 5 osascript -e 'tell application "TextEdit" to quit'
T 5 killall Dock; shot te2 6
