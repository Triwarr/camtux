export PATH="$REPO/ff:/usr/local/bin:/opt/homebrew/bin:$HOME/.cargo/bin:$PATH"
shot() { sleep ${2:-0.4}; screencapture -x "$OUT/$1.png" && sips -s format jpeg -s formatOptions 70 "$OUT/$1.png" --out "$OUT/$1.jpg" >/dev/null && rm "$OUT/$1.png"; }
. ~/tx.sh
K n; sleep 1; cliclick c:905,550; sleep 1
osascript -e 'tell application "System Events" to tell process "camtux" to set position of window 1 to {0,30}' -e 'tell application "System Events" to tell process "camtux" to set size of window 1 to {1200,928}'
osascript -e 'tell application "Finder"
open (POSIX file "/Users/runner/m" as alias)
delay 1
set bounds of front Finder window to {1220,60,1900,600}
set current view of front Finder window to list view
activate
end tell'
shot Q0 1.5
