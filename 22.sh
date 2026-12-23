export PATH="$REPO/ff:/usr/local/bin:/opt/homebrew/bin:$HOME/.cargo/bin:$PATH"
shot() { sleep ${2:-0.4}; screencapture -x "$OUT/$1.png" && sips -s format jpeg -s formatOptions 70 "$OUT/$1.png" --out "$OUT/$1.jpg" >/dev/null && rm "$OUT/$1.png"; }
shot now 0
(ffmpeg -v error -y -f avfoundation -i ":BlackHole 2ch" -t 3 $OUT/p1.wav </dev/null; echo rec $?) &
shot now2 3
sleep 2; ls -la $OUT; pkill -f avfoundation
