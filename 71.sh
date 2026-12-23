export PATH="$REPO/ff:/usr/local/bin:/opt/homebrew/bin:$HOME/.cargo/bin:$PATH"
shot() { sleep ${2:-0.4}; screencapture -x "$OUT/$1.png" && sips -s format jpeg -s formatOptions 70 "$OUT/$1.png" --out "$OUT/$1.jpg" >/dev/null && rm "$OUT/$1.png"; }
. ~/h.sh
log show --last 5m --predicate 'subsystem == "com.apple.TCC"' 2>/dev/null | grep -i "camtux\|Microphone" | cut -c1-260 | tail -15
SwitchAudioSource -a; SwitchAudioSource -c
cliclick c:1018,394
shot p1 1.5
k 115; osascript -e 'tell application "System Events" to keystroke "l"'
shot p2 1; shot p3 1; shot p4 1
osascript -e 'tell application "System Events" to keystroke "k"'
shot p5 0.5; shot p6 1; shot p7 1
k 49; shot p8 1; shot p9 1; k 49; shot p10 0.4; shot p11 1
