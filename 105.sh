export PATH="$REPO/ff:/usr/local/bin:/opt/homebrew/bin:$HOME/.cargo/bin:$PATH"
shot() { sleep ${2:-0.4}; screencapture -x "$OUT/$1.png" && sips -s format jpeg -s formatOptions 70 "$OUT/$1.png" --out "$OUT/$1.jpg" >/dev/null && rm "$OUT/$1.png"; }
. ~/tx.sh
ps1(){ ps -axo pid,ppid,etime,%cpu,command | grep -E "ffmpeg|ffprobe|camtux" | grep -v grep | cut -c1-130; }
cliclick c:75,11; shot X1 0.8
osascript -e 'tell application "System Events" to tell process "camtux" to get name of every menu item of menu 1 of menu bar item 2 of menu bar 1'
k 53
osascript -e 'tell application "System Events" to tell process "camtux" to click menu item 1 of menu 1 of menu bar item 2 of menu bar 1'; shot X2 1.2; k 53; K w; shot X2b 0.6
cliclick c:571,89 w:300; cliclick c:650,350; shot X3 1; k 53
echo "--- playing"; k 115; k 49; sleep 2; ps1
kill -9 $(pgrep -x camtux); sleep 1; echo "--- 1 s after kill -9"; ps1; sleep 7; echo "--- 8 s"; ps1
