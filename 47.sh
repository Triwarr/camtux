export PATH="$REPO/ff:/usr/local/bin:/opt/homebrew/bin:$HOME/.cargo/bin:$PATH"
shot() { sleep ${2:-0.4}; screencapture -x "$OUT/$1.png" && sips -s format jpeg -s formatOptions 70 "$OUT/$1.png" --out "$OUT/$1.jpg" >/dev/null && rm "$OUT/$1.png"; }
ps -axww -o pid,ppid,etime,time,command | grep -i "[f]fmpeg"
P=$(pgrep ffmpeg | head -1); sample $P 1 2>/dev/null | sed -n 1,60p | cut -c1-150
grep -B2 -A12 panicked $REPO/rt.log | head -60; grep -n "PLAY\|step\|lead" $REPO/rt.log | head -20
