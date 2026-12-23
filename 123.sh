export PATH="$REPO/ff:/usr/local/bin:/opt/homebrew/bin:$HOME/.cargo/bin:$PATH"
shot() { sleep ${2:-0.4}; screencapture -x "$OUT/$1.png" && sips -s format jpeg -s formatOptions 70 "$OUT/$1.png" --out "$OUT/$1.jpg" >/dev/null && rm "$OUT/$1.png"; }
pkill -x camtux; sleep 1; open -a CamTux ~/t/photo.heic; sleep 8
k() { osascript -e "tell application \"System Events\" to keystroke \"$1\" using $2"; }
cliclick c:560,890; sleep 1; k d "command down"; shot d0 1; k z "command down"; shot d1 0.6; shot d2 2; k z "{command down, shift down}"; shot d3 0.6; shot d4 2;  k z "command down"; shot d5 0.6;
