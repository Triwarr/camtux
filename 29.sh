export PATH="$REPO/ff:/usr/local/bin:/opt/homebrew/bin:$HOME/.cargo/bin:$PATH"
shot() { sleep ${2:-0.4}; screencapture -x "$OUT/$1.png" && sips -s format jpeg -s formatOptions 70 "$OUT/$1.png" --out "$OUT/$1.jpg" >/dev/null && rm "$OUT/$1.png"; }
T(){ perl -e 'alarm shift; exec @ARGV' "$@"; }
key(){ T 8 osascript -e "tell application \"System Events\" to keystroke \"$1\"${2:+ using {$2}}"; }
code(){ T 8 osascript -e "tell application \"System Events\" to key code $1${2:+ using {$2}}"; }
rec(){ (ffmpeg -v error -y -f avfoundation -i ":BlackHole 2ch" -t $2 $OUT/$1.wav </dev/null >/dev/null 2>&1 &) ; }
procs(){ ps -axo pid,ppid,etime,command | grep -iE 'camtux|ffmpeg|ffprobe' | grep -vE 'grep|desk-server|actions-runner|/camtux/camtux/|cat \"in|in/[0-9]+\.sh' | cut -c1-150; }
cap(){ (T $(($2+25)) ffmpeg -v error -y -f avfoundation -framerate 30 -pixel_format nv12 -i "Capture screen 0:BlackHole 2ch" -t $2 -vf "crop=1440:930:240:40,scale=960:-2" -c:v libx264 -preset ultrafast -crf 28 -c:a aac /tmp/$1.mp4 </dev/null >/tmp/cap.log 2>&1; touch /tmp/$1.done) & sleep 3; }
capend(){ for i in $(seq 1 60); do [ -f /tmp/$1.done ] && break; sleep 0.5; done; mv /tmp/$1.mp4 $OUT/; rm -f /tmp/$1.done; }
key q "command down"; sleep 3; echo after quit; procs
open -a CamTux ~/clips/sync.mp4; shot s1 6
cliclick c:960,300; cap sync 12; cliclick c:815,612; capend sync; shot s2 0
