export PATH="$REPO/ff:/usr/local/bin:/opt/homebrew/bin:$HOME/.cargo/bin:$PATH"
shot() { sleep ${2:-0.4}; screencapture -x "$OUT/$1.png" && sips -s format jpeg -s formatOptions 70 "$OUT/$1.png" --out "$OUT/$1.jpg" >/dev/null && rm "$OUT/$1.png"; }
ps aux | grep -i ffmpeg | grep -v grep | head; cat $RUNNER_TEMP/bld.log | tail -5; ls ~/Library/Application\ Support/camtux ~/.config/camtux 2>/dev/null
cliclick c:960,439
shot b1 2
cliclick c:917,570
shot b2 1.5
for m in 381 436 503 571; do cliclick c:$m,89; shot menu$m 0.7; cliclick kp:esc; done
