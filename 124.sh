export PATH="$REPO/ff:/usr/local/bin:/opt/homebrew/bin:$HOME/.cargo/bin:$PATH"
shot() { sleep ${2:-0.4}; screencapture -x "$OUT/$1.png" && sips -s format jpeg -s formatOptions 70 "$OUT/$1.png" --out "$OUT/$1.jpg" >/dev/null && rm "$OUT/$1.png"; }
k() { osascript -e "tell application \"System Events\" to keystroke \"$1\" using $2"; }
k z "{command down, shift down}"; sleep 1; cliclick c:400,890; shot d0 1; k d "command down"; shot d1 2; k d "command down"; shot d2 2; k y "command down"; osascript -e 'tell application "System Events" to keystroke "s"'; shot d3 2; 
cliclick m:600,890 rc:.; shot d4 1
