export PATH="$REPO/ff:/usr/local/bin:/opt/homebrew/bin:$HOME/.cargo/bin:$PATH"
shot() { sleep ${2:-0.4}; screencapture -x "$OUT/$1.png" && sips -s format jpeg -s formatOptions 70 "$OUT/$1.png" --out "$OUT/$1.jpg" >/dev/null && rm "$OUT/$1.png"; }
T(){ perl -e 'alarm shift; exec @ARGV' "$@"; }
key(){ T 8 osascript -e "tell application \"System Events\" to keystroke \"$1\"${2:+ using {$2}}"; }
code(){ T 8 osascript -e "tell application \"System Events\" to key code $1${2:+ using {$2}}"; }
rec(){ (ffmpeg -v error -y -f avfoundation -i ":BlackHole 2ch" -t $2 $OUT/$1.wav </dev/null >/dev/null 2>&1 &) ; }
procs(){ ps -axo pid,ppid,etime,command | grep -iE 'camtux|ffmpeg|ffprobe' | grep -vE 'grep|desk-server|actions-runner|/camtux/camtux/|cat \"in|in/[0-9]+\.sh' | cut -c1-150; }
T 40 ffmpeg -v warning -y -f avfoundation -framerate 30 -capture_cursor 1 -i "Capture screen 0:BlackHole 2ch" -t 17 -vf "crop=1440:930:240:40,scale=960:-2" -c:v libx264 -preset ultrafast -crf 28 -c:a aac $OUT/cap.mp4 </dev/null > $OUT/cap.log 2>&1 &
sleep 3; cliclick c:815,612; sleep 17; cat $OUT/cap.log | head; uptime
