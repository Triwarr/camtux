export PATH="$REPO/ff:/usr/local/bin:/opt/homebrew/bin:$HOME/.cargo/bin:$PATH"
shot() { sleep ${2:-0.4}; screencapture -x "$OUT/$1.png" && sips -s format jpeg -s formatOptions 70 "$OUT/$1.png" --out "$OUT/$1.jpg" >/dev/null && rm "$OUT/$1.png"; }
cliclick c:452,341 w:800
(nohup open "x-apple.systempreferences:com.apple.preference.security?Security" >/dev/null 2>&1 &) ; sleep 6; shot set1 0; cliclick c:789,522; shot set2 4
