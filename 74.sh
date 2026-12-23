export PATH="$REPO/ff:/usr/local/bin:/opt/homebrew/bin:$HOME/.cargo/bin:$PATH"
shot() { sleep ${2:-0.4}; screencapture -x "$OUT/$1.png" && sips -s format jpeg -s formatOptions 70 "$OUT/$1.png" --out "$OUT/$1.jpg" >/dev/null && rm "$OUT/$1.png"; }
. ~/h.sh
w(){ osascript -e 'tell application "System Events" to tell process "camtux" to get {visible, position of windows, size of windows, value of attribute "AXMinimized" of windows, value of attribute "AXFullScreen" of windows}'; }
K m; sleep 1.5; echo "cmd+m: $(w)"
open -a CamTux; sleep 1.5; echo "open: $(w)"
osascript -e 'tell application "System Events" to tell process "camtux" to set value of attribute "AXMinimized" of window 1 to false' ; sleep 1
K h; sleep 1.5; echo "cmd+h: $(w)"; open -a CamTux; sleep 1.5; echo "open: $(w)"
K ","; shot r1 1.2
k 53
K w; shot r2 1.2; echo "cmd+w: $(w)"; k 53; shot r2b 0.5
K f "$C, control down"; sleep 3; echo "ctrl-cmd-f: $(w)"
K a; shot r3 1; k 53
K n; shot r4 1; k 53
K r; shot r5 2; k 53; shot r5b 0.6
K e; shot r6 1; k 53; shot r6b 0.6
pgrep -x camtux
