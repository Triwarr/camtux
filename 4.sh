export PATH="$REPO/ff:/usr/local/bin:/opt/homebrew/bin:$HOME/.cargo/bin:$PATH"
shot() { sleep ${2:-0.4}; screencapture -x "$OUT/$1.png" && sips -s format jpeg -s formatOptions 70 "$OUT/$1.png" --out "$OUT/$1.jpg" >/dev/null && rm "$OUT/$1.png"; }
mkdir -p ~/demo; cp $RUNNER_TEMP/in/demo/* ~/demo/; ls ~/demo; sed -i '' "s#/tmp/demo/#$HOME/demo/#g" ~/demo/demo.camtux
pkill -x camtux; sleep 1; open ~/demo/demo.camtux; shot p0 7; osascript -e 'tell application "System Events" to key code 49'; shot p1 2.5; sleep 1; shot p2 1
pgrep -P $(pgrep -x camtux) -l; osascript -e 'tell application "CamTux" to quit'; sleep 8; echo left:; pgrep -lx "ffmpeg|camtux|ffprobe"; pgrep -lf camtux-keeper
