export PATH="$REPO/ff:/usr/local/bin:/opt/homebrew/bin:$HOME/.cargo/bin:$PATH"
shot() { sleep ${2:-0.4}; screencapture -x "$OUT/$1.png" && sips -s format jpeg -s formatOptions 70 "$OUT/$1.png" --out "$OUT/$1.jpg" >/dev/null && rm "$OUT/$1.png"; }
T(){ perl -e 'alarm shift; exec @ARGV' "$@"; }
key(){ local u=""; [ -n "$2" ] && u=" using {$2}"; T 8 osascript -e "tell application \"System Events\" to keystroke \"$1\"$u"; }
code(){ local u=""; [ -n "$2" ] && u=" using {$2}"; T 8 osascript -e "tell application \"System Events\" to key code $1$u"; }
rec(){ (ffmpeg -v error -y -f avfoundation -i ":BlackHole 2ch" -t $2 $OUT/$1.wav </dev/null >/dev/null 2>&1 &) ; }
procs(){ ps -axo pid,ppid,etime,command | grep -iE 'camtux|ffmpeg|ffprobe' | grep -vE 'grep|desk-server|actions-runner|/camtux/camtux/|cat \"in|in/[0-9]+\.sh' | cut -c1-150; }
cap(){ rm -f /tmp/$1.done; (T $(($2+25)) ffmpeg -v info -y -copyts -thread_queue_size 512 -f avfoundation -framerate 30 -pixel_format nv12 -i "Capture screen 0:none" -thread_queue_size 4096 -f avfoundation -i ":BlackHole 2ch" -t $2 -map 0:v -map 1:a -vf "crop=${CROP:-1440:930:240:40},scale=${W:-960}:-2" -c:v libx264 -preset ultrafast -crf 28 -c:a pcm_s16le -start_at_zero /tmp/$1.mov </dev/null >/tmp/cap.log 2>&1; touch /tmp/$1.done) & sleep 3; }
capend(){ for i in $(seq 1 80); do [ -f /tmp/$1.done ] && break; sleep 0.5; done; ls -la /tmp/$1.mov; mv /tmp/$1.mov $OUT/; rm -f /tmp/$1.done; }
# me name secs [x y w h] : start measuring; mee name: wait
me(){ rm -f /tmp/meas.ready /tmp/$1.mdone; (T $(($2+15)) ~/tools/meas ${3:-800} ${4:-250} ${5:-200} ${6:-112} $2 $OUT/$1.wav $OUT/$1.csv >/tmp/$1.mlog 2>&1; touch /tmp/$1.mdone) & for i in $(seq 1 40); do [ -f /tmp/meas.ready ] && break; sleep 0.25; done; }
mee(){ for i in $(seq 1 200); do [ -f /tmp/$1.mdone ] && break; sleep 0.5; done; echo "$1: $(cat /tmp/$1.mlog)"; }
qn(){ T 6 osascript -e 'tell application "CamTux" to quit' >/dev/null 2>&1; sleep 1.2; cliclick c:906,555; for i in $(seq 1 20); do pgrep -x camtux >/dev/null || break; sleep 0.5; done; sleep 1; procs; }
# st [file…]: start CamTux with the stand-in for the file panels
st(){ open -n -a CamTux --env DYLD_INSERT_LIBRARIES=$HOME/tools/fake.dylib ${ENVS} "$@"; sleep 6; }
# ex FMTX FMTY PATH : export to a format
ex(){ echo "$3" > /tmp/panel.txt; key e "command down"; sleep 0.8; cliclick c:$1,$2 w:200; }
wt(){ for i in $(seq 1 ${2:-120}); do pgrep -x ffmpeg >/dev/null || { sleep 1; pgrep -x ffmpeg >/dev/null || break; }; sleep 0.5; done; }
cat > /tmp/gb.py <<'P'
import subprocess
subprocess.run(['screencapture','-x','-R','752,540,16,240','/tmp/gb.png'])
b=subprocess.run(['ffmpeg','-v','error','-i','/tmp/gb.png','-f','rawvideo','-pix_fmt','rgb24','-'],capture_output=True).stdout
h=240; w=len(b)//3//h; r=[y for y in range(h) if (lambda p:p[1]>150 and p[0]<110 and p[2]>120)(b[(y*w+6)*3:(y*w+6)*3+3])]
print(540+(r[0]+r[-1])//2 if r else 0)
P
gb(){ python3 /tmp/gb.py; }
wf(){ for i in $(seq 1 ${2:-200}); do [ -s "$1" ] && { a=$(stat -f %z "$1"); sleep 0.6; [ "$a" = "$(stat -f %z "$1")" ] && ! pgrep -f "$(basename "$1")" >/dev/null && break; }; sleep 0.4; done; }
cliclick c:904,568; shot play 8; T 5 osascript -e 'tell application "System Events" to get name of first process whose frontmost is true'; T 8 osascript -e 'tell application "QuickTime Player" to get name of every window'; T 5 osascript -e 'tell application "QuickTime Player" to quit'; pgrep -x "QuickTime Player" && pkill -x "QuickTime Player"
# AVFoundation playability of exports
cat > ~/tools/av.swift <<'X'
import AVFoundation
for p in CommandLine.arguments.dropFirst() { let a = AVURLAsset(url: URL(fileURLWithPath: p)); let s = DispatchSemaphore(value: 0)
 Task { let ok = (try? await a.load(.isPlayable)) ?? false; let d = (try? await a.load(.duration).seconds) ?? -1; print(p.split(separator: "/").last!, "playable", ok, d); s.signal() }; s.wait() }
X
cd ~/tools; T 90 swiftc av.swift -o av 2>&1 | grep error; T 30 ./av ~/ex/*.*
