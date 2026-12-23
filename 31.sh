export PATH="$REPO/ff:/usr/local/bin:/opt/homebrew/bin:$HOME/.cargo/bin:$PATH"
shot() { sleep ${2:-0.4}; screencapture -x "$OUT/$1.png" && sips -s format jpeg -s formatOptions 70 "$OUT/$1.png" --out "$OUT/$1.jpg" >/dev/null && rm "$OUT/$1.png"; }
cliclick c:452,323; shot a1 1; shot a2 1.5; shot a3 2; shot a4 5
ls ~/Movies/CamTux; ps ax | grep -iE 'camtux|ffmpeg' | grep -v grep
