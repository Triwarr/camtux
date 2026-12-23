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
osascript -e 'tell application "System Settings" to quit' &
sleep 1; fresh; tcc; echo cleared; rm -f ~/Library/Application\ Support/camtux/screen-permission
open -a /Applications/CamTux.app; sleep 4
cliclick c:343,78 w:1500 c:400,594; shot c1 2; cliclick c:571,323; shot c2 1; shot c3 1.6; shot c4 0.3; shot c5 0.3; shot c6 1; shot c7 3
tcc; left
