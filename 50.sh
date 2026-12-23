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
fresh; screenok; open -a CamTux; sleep 4; discard; cliclick c:343,78 w:1500 c:438,220 w:400 c:560,359 w:500 c:530,427 w:500; shot t0 0.5; cliclick c:400,594; shot t1 2; cliclick c:452,323; shot t2 4.5; shot t3 2; beep; sleep 1; shot t4 1; tcc; left
