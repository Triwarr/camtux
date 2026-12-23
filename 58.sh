export PATH="$REPO/ff:/usr/local/bin:/opt/homebrew/bin:$HOME/.cargo/bin:$PATH"
shot() { sleep ${2:-0.4}; screencapture -x "$OUT/$1.png" && sips -s format jpeg -s formatOptions 70 "$OUT/$1.png" --out "$OUT/$1.jpg" >/dev/null && rm "$OUT/$1.png"; }
mkdir -p ~/demo; cp $RUNNER_TEMP/in/demo/* ~/demo/; sed -i '' "s#/tmp/demo/#$HOME/demo/#g" ~/demo/demo.camtux; ls ~/demo
time open -a CamTux
shot a1 3
shot a2 6
osascript -e 'tell application "System Events" to get {position, size} of every window of process "camtux"'
osascript -e 'tell application "System Events" to get name of every menu bar item of menu bar 1 of process "camtux"'
osascript -e 'tell application "System Events" to get name of every menu item of menu 1 of every menu bar item of menu bar 1 of process "camtux"'
