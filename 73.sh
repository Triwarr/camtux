export PATH="$REPO/ff:/usr/local/bin:/opt/homebrew/bin:$HOME/.cargo/bin:$PATH"
shot() { sleep ${2:-0.4}; screencapture -x "$OUT/$1.png" && sips -s format jpeg -s formatOptions 70 "$OUT/$1.png" --out "$OUT/$1.jpg" >/dev/null && rm "$OUT/$1.png"; }
. ~/h.sh
t(){ osascript -e "tell application \"System Events\" to keystroke \"$1\""; }
k 115; sleep 1
t l; shot p2 1; shot p3 1; shot p4 1
t k; shot p5 0.5; shot p6 1; 
k 49; shot p8 1; shot p9 1; k 49; shot p10 0.4; shot p11 1
t "]"; cliclick kd:shift dd:700,686 m:760,686 w:100 du:900,686 ku:shift; shot p12 0.7
osascript -e 'tell application "System Events" to key code 49 using shift down'; shot p13 1; shot p14 5
k 53; shot p15 0.7
