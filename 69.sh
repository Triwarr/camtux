export PATH="$REPO/ff:/usr/local/bin:/opt/homebrew/bin:$HOME/.cargo/bin:$PATH"
shot() { sleep ${2:-0.4}; screencapture -x "$OUT/$1.png" && sips -s format jpeg -s formatOptions 70 "$OUT/$1.png" --out "$OUT/$1.jpg" >/dev/null && rm "$OUT/$1.png"; }
. ~/h.sh
t(){ osascript -e "tell application \"System Events\" to keystroke \"$1\""; }
uptime
shot n0 0.2
k 115; shot n1 1
t l; shot n2 1; shot n3 1; shot n4 1
t k; shot n5 0.3; shot n6 1; shot n7 1
k 49; shot n8 2; k 49; shot n9 0.3; shot n10 1
uptime
