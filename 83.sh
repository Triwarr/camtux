export PATH="$REPO/ff:/usr/local/bin:/opt/homebrew/bin:$HOME/.cargo/bin:$PATH"
shot() { sleep ${2:-0.4}; screencapture -x "$OUT/$1.png" && sips -s format jpeg -s formatOptions 70 "$OUT/$1.png" --out "$OUT/$1.jpg" >/dev/null && rm "$OUT/$1.png"; }
. ~/h.sh
cat > ~/tx.sh <<'E'
. ~/h.sh
cp(){ pbcopy </dev/null; osascript -e 'tell application "System Events" to keystroke "a" using command down' -e 'delay 0.2' -e 'tell application "System Events" to keystroke "c" using command down' -e 'delay 0.4'; echo "$1 field=[$(LC_ALL=en_US.UTF-8 pbpaste)]"; }
E
. ~/tx.sh
export LANG=en_US.UTF-8
cliclick c:1530,240 w:300; K a; k 51; sleep 0.2
osascript -e 'tell application "System Events" to keystroke "abc"'; k 20 "$O"; cp "abc+opt3"; shot z1 0.4
k 124; k 14 "$O"; shot z2 0.3; k 14; cp "opt-e e"; shot z3 0.4
k 124; k 32 "$O"; k 0; cp "opt-u a"
k 124; k 45 "$O"; k 45; cp "opt-n n"
k 124; k 37 "$O"; k 19 "$O"; k 22 "$O"; k 28 "$O"; cp "opt l 2 6 8"
k 124; osascript -e 'tell application "System Events" to keystroke " hello world foo"'; k 123 "$C"; osascript -e 'tell application "System Events" to keystroke "X"'; cp "cmd-left X"
k 124 ; k 123 "$C"; k 124 "$C"; osascript -e 'tell application "System Events" to keystroke "Y"'; cp "cmd-right Y"
k 124; k 123 "$O"; osascript -e 'tell application "System Events" to keystroke "Z"'; cp "opt-left Z"
k 124; k 51 "$O"; cp "opt-del"
k 124; k 51 "$C"; cp "cmd-del"
shot z4 0.4
