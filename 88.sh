export PATH="$REPO/ff:/usr/local/bin:/opt/homebrew/bin:$HOME/.cargo/bin:$PATH"
shot() { sleep ${2:-0.4}; screencapture -x "$OUT/$1.png" && sips -s format jpeg -s formatOptions 70 "$OUT/$1.png" --out "$OUT/$1.jpg" >/dev/null && rm "$OUT/$1.png"; }
export LANG=en_US.UTF-8
. ~/tx.sh
i=0
for f in "Times New Roman" "Georgia:italic" "Menlo" "Comic Sans MS" "Helvetica Neue" "Hoefler Text" "Nonsense Font"; do
cliclick c:1570,271 w:300; K a; osascript -e "tell application \"System Events\" to keystroke \"$f\""; shot F$i 1; i=$((i+1)); done
k 53
~/scr wheel 1530 400 60 0 30 none pad; cliclick c:1530,240 w:200; K a; osascript -e 'tell application "System Events" to keystroke "Speech bubble"'; k 53
cliclick c:380,560; shot F7 1
cliclick c:520,560; shot F8 1
