export PATH="$REPO/ff:/usr/local/bin:/opt/homebrew/bin:$HOME/.cargo/bin:$PATH"
shot() { sleep ${2:-0.4}; screencapture -x "$OUT/$1.png" && sips -s format jpeg -s formatOptions 70 "$OUT/$1.png" --out "$OUT/$1.jpg" >/dev/null && rm "$OUT/$1.png"; }
. ~/tx.sh
K s; sleep 1; K q; sleep 2; echo "after cmd+q: [$(pgrep -x camtux)]"
ps -axo pid,command | grep -E "camtux" | grep -v grep | cut -c1-120
tccutil reset Microphone com.triwarr.camtux
open ~/demo/demo.camtux; shot aa1 4
k 49; shot aa2 3
cliclick c:900,394; shot aa3 2
open -a CamTux; sleep 0.5; k 115; sleep 0.5; k 49; sleep 1; ffmpeg -v error -y -f avfoundation -i ":BlackHole 2ch" -t 3 $OUT/deny.wav; ffmpeg -hide_banner -i $OUT/deny.wav -af volumedetect -f null - 2>&1 | grep -E "mean|max"
shot aa4 0.3
