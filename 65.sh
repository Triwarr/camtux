export PATH="$REPO/ff:/usr/local/bin:/opt/homebrew/bin:$HOME/.cargo/bin:$PATH"
shot() { sleep ${2:-0.4}; screencapture -x "$OUT/$1.png" && sips -s format jpeg -s formatOptions 70 "$OUT/$1.png" --out "$OUT/$1.jpg" >/dev/null && rm "$OUT/$1.png"; }
k(){ osascript -e "tell application \"System Events\" to key code $1 ${2:+using {$2}}"; }
k 122
shot f1a 1.5
k 53
shot f1b 1
cliclick kp:f1
shot f1c 1
k 53
