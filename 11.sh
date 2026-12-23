export PATH="$REPO/ff:/usr/local/bin:/opt/homebrew/bin:$HOME/.cargo/bin:$PATH"
shot() { sleep ${2:-0.4}; screencapture -x "$OUT/$1.png" && sips -s format jpeg -s formatOptions 70 "$OUT/$1.png" --out "$OUT/$1.jpg" >/dev/null && rm "$OUT/$1.png"; }
cliclick c:571,323; shot q1 6
for db in "$HOME/Library/Application Support/com.apple.TCC/TCC.db" "/Library/Application Support/com.apple.TCC/TCC.db"; do echo "$db"; sudo sqlite3 "$db" "select service,client,auth_value,auth_reason from access where client like '%camtux%'"; done
pgrep -lf "capture-audio"; pgrep -lx ffmpeg
