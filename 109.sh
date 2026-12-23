export PATH="$REPO/ff:/usr/local/bin:/opt/homebrew/bin:$HOME/.cargo/bin:$PATH"
shot() { sleep ${2:-0.4}; screencapture -x "$OUT/$1.png" && sips -s format jpeg -s formatOptions 70 "$OUT/$1.png" --out "$OUT/$1.jpg" >/dev/null && rm "$OUT/$1.png"; }
. ~/tx.sh
k 115; sleep 0.7; k 49; sleep 0.3; ffmpeg -v error -y -f avfoundation -i ":BlackHole 2ch" -t 4 $OUT/deny.wav 2>/dev/null; ffmpeg -hide_banner -i $OUT/deny.wav -af volumedetect -f null - 2>&1 | grep -E "mean|max"; shot bb0 0.1; sleep 6
cliclick c:275,248 w:500 c:445,289; shot bb1 1
# time of the first use of an unusual font, and of the first emoji
cliclick c:1530,240 w:200; K a; printf '你好 😀' | pbcopy; K v; for i in 1 2 3 4 5 6; do shot bc$i 0.1; date +%S.%N | cut -c1-6; done
