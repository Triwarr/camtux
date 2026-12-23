export PATH="$REPO/ff:/usr/local/bin:/opt/homebrew/bin:$HOME/.cargo/bin:$PATH"
shot() { sleep ${2:-0.4}; screencapture -x "$OUT/$1.png" && sips -s format jpeg -s formatOptions 70 "$OUT/$1.png" --out "$OUT/$1.jpg" >/dev/null && rm "$OUT/$1.png"; }
fresh() { # a user who has never answered anything
  pkill -x camtux; sleep 0.5
  sudo sqlite3 "/Library/Application Support/com.apple.TCC/TCC.db" "delete from access where client like '%camtux%'"
  sqlite3 "$HOME/Library/Application Support/com.apple.TCC/TCC.db" "delete from access where client like '%camtux%'"
  for s in ScreenCapture Microphone AudioCapture Camera; do tccutil reset $s com.triwarr.camtux >/dev/null; done
  sudo killall tccd; killall tccd; sleep 2
}
tcc() { sudo sqlite3 "/Library/Application Support/com.apple.TCC/TCC.db" "select 'sys',service,auth_value,auth_reason from access where client like '%camtux%'"; sqlite3 "$HOME/Library/Application Support/com.apple.TCC/TCC.db" "select 'usr',service,auth_value,auth_reason from access where client like '%camtux%'"; }
left() { ps ax | grep -iE 'camtux|ffmpeg' | grep -v grep; echo "--left"; }
SYS="/Library/Application Support/com.apple.TCC/TCC.db"
screenok() { sudo sqlite3 "$SYS" "INSERT OR REPLACE INTO access (service,client,client_type,auth_value,auth_reason,auth_version,indirect_object_identifier_type,indirect_object_identifier,flags) VALUES ('kTCCServiceScreenCapture','com.triwarr.camtux',0,2,4,1,0,'UNUSED',0);"; sudo killall tccd; killall tccd; sleep 1; }
latest() { ls -d ~/Movies/CamTux/*/ | tail -1; }
info() { local d=${1:-$(latest)}; echo "== $d"; ls -la "$d"; for f in "$d"/*.mp4 "$d"/*.wav; do [ -f "$f" ] && echo "$(basename $f): $(ffprobe -v error -show_entries stream=codec_name,width,height,avg_frame_rate,nb_frames,sample_rate,channels,duration -of csv=p=0 "$f" | tr '\n' ' ')"; done; for f in "$d"/*.wav; do [ -f "$f" ] && echo "$(basename $f) $(ffmpeg -hide_banner -i "$f" -af volumedetect -f null - 2>&1 | grep -E 'max_volume' | sed 's/.*max/max/')"; done; for f in "$d"/*.json; do case $f in *cursor*) ;; *) echo "$f"; head -c 600 "$f"; echo;; esac; done; }
hot() { osascript -e 'tell application "System Events" to key code 19 using {command down, shift down}'; }
quitc() { osascript -e 'tell application "CamTux" to activate' -e 'delay 0.5' -e 'tell application "System Events" to keystroke "q" using command down'; }
discard() { cliclick c:470,438 w:800 c:500,450 w:500; }
beep() { ( afplay ~/beep.wav >/dev/null 2>&1 & ); }
mkclap() { [ -f ~/clap.mp4 ] || ffmpeg -v error -y -f lavfi -i "color=black:s=640x360:r=60:d=${1:-600}" -f lavfi -i "aevalsrc='if(lt(mod(t,2),0.2),0.5*sin(2*PI*880*t),0)':s=48000:d=${1:-600}" -vf "drawbox=c=white:t=fill:enable='lt(mod(t,2),0.2)'" -c:v libx264 -preset ultrafast -pix_fmt yuv420p -c:a aac -shortest ~/clap.mp4; }
# onsets in seconds: of white (crop w:h:x:y) in a video, and of sound in a wav
von() { ffmpeg -hide_banner -i "$1" -vf "crop=$2,blackdetect=d=0.05:pix_th=0.3:pic_th=0.9" -an -f null - 2>&1 | grep -o 'black_end:[0-9.]*' | cut -d: -f2 | tr '\n' ' '; echo; }
aon() { ffmpeg -hide_banner -i "$1" -af "silencedetect=n=-30dB:d=0.3" -f null - 2>&1 | grep -o 'silence_end: [0-9.]*' | cut -d' ' -f2 | tr '\n' ' '; echo; }
starts() { python3 - "$HOME/Library/Application Support/camtux/autosave" <<'P'
import sys,os,json,glob
fs=sorted((f for f in glob.glob(sys.argv[1]+'/**/*',recursive=True) if os.path.isfile(f)),key=os.path.getmtime)
for f in fs[-1:]:
    try: d=json.load(open(f))
    except Exception as e: print(f,e); continue
    p=d.get('project',d); print(os.path.basename(f))
    m={x.get('id'):x.get('path') or x.get('name') for x in p.get('media',[])} if isinstance(p.get('media'),list) else {}
    for t in p.get('tracks',[]):
        for c in t.get('clips',[]): print(t.get('name'),{k:c[k] for k in c if k in('start','duration','in_point','offset','source_in','trim_in','media','media_id','src_in','speed')})
P
}
area() { cliclick c:343,78 w:1500 c:560,275 w:700 c:480,342 w:700; }
# conf '{"countdown":0}' : change record settings, only while CamTux is closed
conf() { python3 - "$1" <<'P'
import json,sys,os
f=os.path.expanduser('~/Library/Application Support/camtux/settings.json'); d=json.load(open(f)); d['record'].update(json.loads(sys.argv[1])); json.dump(d,open(f,'w'))
P
}
begin() { pkill -x camtux; sleep 1; rm -rf ~/Library/Application\ Support/camtux/autosave; conf "$1"; open -a CamTux; sleep 4; }
brief() { local d; for d in $(ls -d ~/Movies/CamTux/*/ | tail -${1:-1}); do echo "== $(basename $d): $(ls $d | tr '\n' ' ')"; for f in $d/*.mp4 $d/*.wav; do [ -f $f ] && echo "   $(basename $f) $(ffprobe -v error -show_entries format=duration -of csv=p=0 $f) $(ffprobe -v error -select_streams v -show_entries stream=width,height,nb_frames,avg_frame_rate -of csv=p=0 $f)"; done; done; }
key() { osascript -e "tell application \"System Events\" to key code $1"; }
savep() { osascript -e 'tell application "System Events" to keystroke "s" using command down'; sleep 2.5; osascript -e 'tell application "System Events" to keystroke "g" using {command down, shift down}'; sleep 1.5; osascript -e "tell application \"System Events\" to keystroke \"$HOME/$1\""; sleep 1; cliclick kp:return; sleep 1; cliclick c:670,314; sleep 2; }
syncrep() { python3 - "$1" "$2" <<'P'
import json,sys,subprocess,re,os
d=json.load(open(sys.argv[1])); crop=sys.argv[2]; med={m['id']:m for m in d['media']}
def run(a): return subprocess.run(a,capture_output=True,text=True).stderr
scr=[]; snd={}
for t in d['tracks']:
  for c in t['clips']:
    k=c['content'].get('Media'); 
    if not k: continue
    m=med[k['media_id']]; p=m['path']; sp=c.get('speed',1) or 1
    if p.endswith('.mp4'): on=[float(x) for x in re.findall(r'black_end:([\d.]+)',run(['ffmpeg','-hide_banner','-i',p,'-vf',f'crop={crop},blackdetect=d=0.05:pix_th=0.3:pic_th=0.9','-an','-f','null','-']))][:-1]
    else:
      o=run(['ffmpeg','-hide_banner','-i',p,'-af','silencedetect=n=-30dB:d=0.3','-f','null','-']); dur=c['src_in']+c['duration']*sp
      on=[float(x) for x in re.findall(r'silence_end: ([\d.]+)',o)]
    tl=[c['start']+(x-c['src_in'])/sp for x in on if c['src_in']<=x<c['src_in']+c['duration']*sp-0.05]
    if p.endswith('.mp4'): scr+=tl
    else: snd.setdefault(os.path.basename(p),[]).extend(tl)
print('picture',[round(x,2) for x in scr])
for n,l in ((n,l) for n,l in snd.items() if l):
  print(n,'later than picture by ms:',[round(1000*(min(l,key=lambda x:abs(x-v))-v)) for v in scr])
P
}
echo "--- Apple Virtual (tap)"; syncrep ~/sy1.camtux 100:60:60:180; syncrep ~/sy3.camtux 100:60:60:180
pkill -x camtux; sleep 1; rm -rf ~/Library/Application\ Support/camtux/autosave
echo "--- BlackHole, control"
begin '{"countdown":0,"minimize":true}'; sleep 1; hot; sleep 13; hot; sleep 5; savep sy4; sleep 1; ls ~/sy4.camtux && syncrep ~/sy4.camtux 100:60:60:180
echo "--- the player itself, from its own movie: which latency do the devices report"
cat > ~/lat.swift <<'W'
import CoreAudio
var a=AudioObjectPropertyAddress(mSelector:kAudioHardwarePropertyDevices,mScope:kAudioObjectPropertyScopeGlobal,mElement:0); var n:UInt32=0
AudioObjectGetPropertyDataSize(1,&a,0,nil,&n); var ids=[AudioDeviceID](repeating:0,count:Int(n)/4); AudioObjectGetPropertyData(1,&a,0,nil,&n,&ids)
for d in ids { func g(_ s:AudioObjectPropertySelector)->UInt32{var p=AudioObjectPropertyAddress(mSelector:s,mScope:kAudioObjectPropertyScopeOutput,mElement:0);var v:UInt32=0;var z:UInt32=4;AudioObjectGetPropertyData(d,&p,0,nil,&z,&v);return v}
 var p=AudioObjectPropertyAddress(mSelector:kAudioObjectPropertyName,mScope:kAudioObjectPropertyScopeGlobal,mElement:0);var s:Unmanaged<CFString>?;var z:UInt32=8;AudioObjectGetPropertyData(d,&p,0,nil,&z,&s)
 print(s!.takeRetainedValue(),"latency",g(kAudioDevicePropertyLatency),"safety",g(kAudioDevicePropertySafetyOffset),"buffer",g(kAudioDevicePropertyBufferFrameSize)) }
W
swift ~/lat.swift 2>&1 | tail -8
