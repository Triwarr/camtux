export PATH="$REPO/ff:/usr/local/bin:/opt/homebrew/bin:$HOME/.cargo/bin:$PATH"
shot() { sleep ${2:-0.4}; screencapture -x "$OUT/$1.png" && sips -s format jpeg -s formatOptions 70 "$OUT/$1.png" --out "$OUT/$1.jpg" >/dev/null && rm "$OUT/$1.png"; }
. ~/h.sh
cliclick c:640,907 w:300
k 51 "$SH"; shot l1 0.8       # shift+backspace = the key on a Mac
K z
cliclick c:640,907 w:300
k 117 "$SH"; shot l2 0.8      # shift+fwd delete
K z
cliclick c:640,907 w:300
k 51; shot l3 0.8
K z
cliclick c:560,778 w:300
K d; shot l4 0.8
K z
cliclick c:560,778 w:300; K c; cliclick c:1200,686 w:300; K v; shot l5 0.8
K z
cliclick c:560,778 w:300; K x; shot l6 0.8
K z
cliclick c:640,907 w:300; osascript -e 'tell application "System Events" to keystroke "f"'; shot l7 1
K z
osascript -e 'tell application "System Events" to keystroke "m"'; shot l8 0.8
