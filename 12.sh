export PATH="$REPO/ff:/usr/local/bin:/opt/homebrew/bin:$HOME/.cargo/bin:$PATH"
shot() { sleep ${2:-0.4}; screencapture -x "$OUT/$1.png" && sips -s format jpeg -s formatOptions 70 "$OUT/$1.png" --out "$OUT/$1.jpg" >/dev/null && rm "$OUT/$1.png"; }
tccutil reset AudioCapture com.triwarr.camtux; sudo sqlite3 "/Library/Application Support/com.apple.TCC/TCC.db" "delete from access where service='kTCCServiceAudioCapture' and client='com.triwarr.camtux'"; sudo killall tccd; killall tccd; sleep 1
cliclick c:343,78; sleep 2; cliclick c:400,593; sleep 5
afplay /System/Library/Sounds/Submarine.aiff; shot s1; afplay /System/Library/Sounds/Glass.aiff; sleep 1
osascript -e 'tell application "System Events" to key code 19 using {command down, shift down}'
shot s2 5
F=$(ls -t ~/Movies/CamTux/*/system-audio.wav | head -1); ffmpeg -hide_banner -i $F -af volumedetect -f null - 2>&1 | grep -E "max_vol|Duration"
sqlite3 "$HOME/Library/Application Support/com.apple.TCC/TCC.db" "select service,client,auth_value,auth_reason from access where client like '%camtux%' and service like '%Audio%'"
