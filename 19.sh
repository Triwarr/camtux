export PATH="$REPO/ff:/usr/local/bin:/opt/homebrew/bin:$HOME/.cargo/bin:$PATH"
shot() { sleep ${2:-0.4}; screencapture -x "$OUT/$1.png" && sips -s format jpeg -s formatOptions 70 "$OUT/$1.png" --out "$OUT/$1.jpg" >/dev/null && rm "$OUT/$1.png"; }
uptime; sw_vers; whoami; pwd; ps ax | grep -iE 'camtux|ffmpeg' | grep -v grep; ls -la /Applications | head -40; ls -la $REPO/dist ~/Movies ~/Movies/CamTux ~/demo; SwitchAudioSource -a; SwitchAudioSource -c; SwitchAudioSource -c -t input
for d in "$HOME/Library/Application Support/com.apple.TCC/TCC.db" "/Library/Application Support/com.apple.TCC/TCC.db"; do echo "$d"; sudo sqlite3 "$d" "select service,client,auth_value,auth_reason from access"; done
shot start 1
