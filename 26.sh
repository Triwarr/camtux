export PATH="$REPO/ff:/usr/local/bin:/opt/homebrew/bin:$HOME/.cargo/bin:$PATH"
shot() { sleep ${2:-0.4}; screencapture -x "$OUT/$1.png" && sips -s format jpeg -s formatOptions 70 "$OUT/$1.png" --out "$OUT/$1.jpg" >/dev/null && rm "$OUT/$1.png"; }
T(){ perl -e 'alarm shift; exec @ARGV' "$@"; }
key(){ T 8 osascript -e "tell application \"System Events\" to keystroke \"$1\"${2:+ using {$2}}"; }
code(){ T 8 osascript -e "tell application \"System Events\" to key code $1${2:+ using {$2}}"; }
rec(){ (ffmpeg -v error -y -f avfoundation -i ":BlackHole 2ch" -t $2 $OUT/$1.wav </dev/null >/dev/null 2>&1 &) ; }
procs(){ ps -axo pid,ppid,etime,command | grep -iE 'camtux|ffmpeg|ffprobe' | grep -vE 'grep|desk-server|actions-runner|/camtux/camtux/|cat \"in|in/[0-9]+\.sh' | cut -c1-150; }
ps aux | grep "MacOS/Dock" | head -2
procs
rec p1 16; sleep 2; cliclick c:815,612 c:815,612; sleep 0.5; 
shot play1 0.3; shot play2 0.8; shot play3 2; shot play4 4; shot play5 3
sleep 4; uptime
