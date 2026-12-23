export PATH="$REPO/ff:/usr/local/bin:/opt/homebrew/bin:$HOME/.cargo/bin:$PATH"
shot() { sleep ${2:-0.4}; screencapture -x "$OUT/$1.png" && sips -s format jpeg -s formatOptions 70 "$OUT/$1.png" --out "$OUT/$1.jpg" >/dev/null && rm "$OUT/$1.png"; }
. ~/tx.sh
k 53; shot J3 1.2
k 53; sleep 0.4; K z; sleep 0.4
shot J4 0.3; K i; sleep 1.5; K q; shot J5 3
ls ~/Library/Logs/DiagnosticReports | grep -c camtux; pgrep -x camtux
