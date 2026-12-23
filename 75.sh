export PATH="$REPO/ff:/usr/local/bin:/opt/homebrew/bin:$HOME/.cargo/bin:$PATH"
shot() { sleep ${2:-0.4}; screencapture -x "$OUT/$1.png" && sips -s format jpeg -s formatOptions 70 "$OUT/$1.png" --out "$OUT/$1.jpg" >/dev/null && rm "$OUT/$1.png"; }
. ~/h.sh
w(){ osascript -e 'tell application "System Events" to tell process "camtux" to get {position of windows, size of windows, value of attribute "AXMinimized" of windows, value of attribute "AXFullScreen" of windows}'; }
cliclick c:294,49; sleep 3; echo "green: $(w)"; shot s1 0.5
k 49; shot s1b 2; k 49
cliclick m:960,540 w:200 m:900,0 w:1200; shot s2 0.5
osascript -e 'tell application "System Events" to tell process "camtux" to set value of attribute "AXFullScreen" of window 1 to false'; sleep 3; echo "back: $(w)"
cliclick c:274,49; sleep 2; echo "yellow: $(w)"; shot s3 0.2
cliclick c:1469,1033; sleep 2; echo "dock: $(w)"; shot s4 0.2
cliclick dc:960,49; sleep 1.5; echo "dbl title: $(w)"; shot s5 0.2
cliclick dc:960,37; sleep 1.5; echo "dbl title again: $(w)"
