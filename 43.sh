export PATH="$REPO/ff:/usr/local/bin:/opt/homebrew/bin:$HOME/.cargo/bin:$PATH"
shot() { sleep ${2:-0.4}; screencapture -x "$OUT/$1.png" && sips -s format jpeg -s formatOptions 70 "$OUT/$1.png" --out "$OUT/$1.jpg" >/dev/null && rm "$OUT/$1.png"; }
cd $REPO; tail -3 test-build.log; pgrep rustc | wc -l; shot now
osascript -e 'tell application "System Events" to get name of first process whose frontmost is true'
tail -2 $RUNNER_TEMP/../nothing 2>/dev/null; true
