export PATH="$REPO/ff:/usr/local/bin:/opt/homebrew/bin:$HOME/.cargo/bin:$PATH"
shot() { sleep ${2:-0.4}; screencapture -x "$OUT/$1.png" && sips -s format jpeg -s formatOptions 70 "$OUT/$1.png" --out "$OUT/$1.jpg" >/dev/null && rm "$OUT/$1.png"; }
pkill -x camtux; rm -rf ~/Movies/CamTux/rec*; open -a CamTux; sleep 5
cliclick c:343,78; sleep 2.5; shot a0; cliclick c:400,593; sleep 6; shot a1
osascript -e 'tell application "System Events" to tell process "Dock" to click (first UI element of list 1 whose name is "CamTux")'; shot a2 2; shot a3 2
cliclick c:343,78; shot a4 3; ls ~/Movies/CamTux/
