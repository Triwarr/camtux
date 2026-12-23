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
W(){ for i in 1 2 3 4 5 6 7 8; do sleep 0.5; [ -z "$(procs)" ] && { echo "$1: all gone after $i/2 s"; return; }; done; echo "$1: LEFT"; procs; }
open -a CamTux; shot w0 6; cliclick c:917,576 ; sleep 0.5; cliclick c:917,576; sleep 1; shot w1 0
open ~/demo/demo.camtux; sleep 3; key l; sleep 3; key q "command down"; W "cmdQ playing clean"
open ~/demo/demo.camtux; sleep 5; key l; sleep 3; cliclick c:256,54; W "red button playing clean"
open ~/demo/demo.camtux; sleep 5; key l; sleep 3; T 9 osascript -e 'tell application "CamTux" to quit'; W "osascript playing clean"
open ~/demo/demo.camtux; sleep 5; cliclick c:960,900; key l; sleep 2; key s; sleep 1;  key q "command down"; shot w2 1.5; shot w3 1.5; cliclick c:906,555; W "cmdQ playing dirty, dont save"
open ~/demo/demo.camtux; sleep 5; shot w4 0; key w "command down"; shot w5 1.5; procs; key m "command down"; shot w6 2; key h "command down"; shot w7 1.5; T 5 open -a CamTux; shot w8 2
