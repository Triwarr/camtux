export PATH="$REPO/ff:/usr/local/bin:/opt/homebrew/bin:$HOME/.cargo/bin:$PATH"
shot() { sleep ${2:-0.4}; screencapture -x "$OUT/$1.png" && sips -s format jpeg -s formatOptions 70 "$OUT/$1.png" --out "$OUT/$1.jpg" >/dev/null && rm "$OUT/$1.png"; }
. ~/h.sh
w(){ osascript -e 'tell application "System Events" to tell process "camtux" to get {position of windows, size of windows}'; }
cliclick dd:700,49 w:100 dm:600,120 w:100 dm:560,150 w:100 du:560,150; sleep 0.5; echo "moved: $(w)"
cliclick dd:700,150 w:100 dm:800,80 w:100 du:840,49; sleep 0.5; echo "moved back: $(w)"
cliclick dd:1679,963 w:100 dm:1500,900 w:100 dm:600,300 w:100 du:500,200; sleep 1; echo "tiny: $(w)"; shot t1 0.5
cliclick c:381,89 ; shot t2 0.7; k 53
osascript -e 'tell application "System Events" to tell process "camtux" to set size of window 1 to {1440,928}'; sleep 1; echo "$(w)"
osascript -e 'tell application "System Events" to tell process "camtux" to set size of window 1 to {1440,500}'; sleep 1; echo "low: $(w)"; shot t3 0.5
osascript -e 'tell application "System Events" to tell process "camtux" to set size of window 1 to {1440,928}'
cliclick c:254,49; shot t4 1; k 53; shot t5 0.6
osascript -e 'tell application "System Events" to keystroke "q" using command down'; shot t6 1; k 53; shot t7 0.6
